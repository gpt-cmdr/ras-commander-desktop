//! The window: a project's plans on the left, the map, the selected plan and the map's layers on the
//! right, and runs and results below the map.

mod agent;
mod before;
pub mod make;
mod map;
mod offer;
mod overlay;
mod plans;
pub mod settings;

use eframe::egui::{self, Color32, RichText, Ui};
use eframe::egui_wgpu::RenderState;
use map::{Map, Prepared};
use ras_gui_core::engine::{
    self, Assessment, Choice, Description, Engine, Event, OptIn, Record, Request, Solver, Status,
    Version,
};
use ras_gui_core::layers;
use ras_gui_core::mapper::{self, Style};
use ras_gui_core::project::{Input, InputKind, PlanRow, Project};
use ras_gui_core::results::{self, Difference, Summary};
use ras_gui_core::stage::Stage;
use settings::Settings;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

// Keep status text legible on both the panel and striped table rows.
fn good(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(111, 222, 171)
    } else {
        Color32::from_rgb(14, 105, 71)
    }
}
fn warn(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 201, 107)
    } else {
        Color32::from_rgb(139, 76, 0)
    }
}
fn bad(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 142, 136)
    } else {
        Color32::from_rgb(175, 40, 44)
    }
}

fn primary(label: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
        .fill(Color32::from_rgb(22, 93, 151))
        .min_size(egui::vec2(96.0, 28.0))
}

/// Engine log lines kept in the window; the whole log is in the run's folder.
const LOG_LINES: usize = 2000;

/// Work on its own thread, whose answer is taken by the frame after it is ready.
enum Job<T> {
    Working(Receiver<T>),
    Ready(T),
}

impl<T: Send + 'static> Job<T> {
    fn start(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
        Self::Working(rx)
    }

    fn poll(&mut self) {
        if let Self::Working(rx) = self
            && let Ok(v) = rx.try_recv()
        {
            *self = Self::Ready(v);
        }
    }

    fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(v) => Some(v),
            Self::Working(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Runs,
    Results,
}

/// A project and its earlier runs.
type Opened = Result<(Project, Vec<Record>), String>;

/// What the engine is asked about.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    input: PathBuf,
    /// The unqualified features allowed for it.
    allowed: OptIn,
    /// The HEC-RAS version to run it as.
    version: Option<Version>,
}
/// Each solver's answer about an input.
type Answers = Vec<(Solver, Result<Assessment, String>)>;

/// A results file being looked at, and its comparison with another of the same plan.
struct Viewed {
    path: PathBuf,
    summary: Job<Result<Summary, String>>,
    /// What it is compared with: a name and the file.
    reference: Option<(String, PathBuf)>,
    comparison: Option<Job<Result<Vec<Difference>, String>>>,
}

pub struct App {
    settings: Settings,
    engine: Option<Engine>,
    /// What the engine build can do.
    about: Option<Job<Result<Description, String>>>,
    engine_files: bool,
    project: Option<Project>,
    opening: Option<(PathBuf, Job<Opened>)>,
    selected: usize,
    /// The panels around the map. `below` is the one under it.
    plan_panel: bool,
    layer_panel: bool,
    below: Option<Tab>,
    checks: HashMap<Key, Job<Answers>>,
    /// Unqualified features the user has allowed, by input file, until the project is reopened.
    allowed: HashMap<PathBuf, OptIn>,
    solver: Solver,
    /// Whether HEC-RAS itself runs plans, in place of the engine.
    hec_ras: bool,
    /// Runs that wait for the engine to look at their plans.
    before: Option<before::Before>,
    /// The HEC-RAS version to run plans as. `None` is each plan's own, or the nearest to it.
    version: Option<Version>,
    threads: usize,
    /// How many plans may run at the same time.
    at_once: usize,
    /// The plans to run together, by number.
    ticked: HashSet<String>,
    running: Vec<plans::Active>,
    /// Runs to start when others end.
    queue: VecDeque<Request>,
    /// Runs that ended since the first of those now going was started.
    finished: usize,
    /// Each run's results against those of HEC-RAS, by the run's file.
    compared: HashMap<PathBuf, Job<Result<Vec<Difference>, String>>>,
    to_compare: VecDeque<plans::Pair>,
    agent: agent::Agent,
    make: make::Make,
    runs: Vec<Record>,
    viewed: Option<Viewed>,
    map: Map,
    map_job: Option<(PathBuf, Job<Result<Prepared, String>>)>,
    crs: String,
    error: Option<String>,
    /// The part of `error` that a map which loads clears.
    map_error: Option<String>,
    confirm_close: bool,
    offer: Option<offer::Offer>,
}

impl App {
    pub fn new(settings: Settings) -> Self {
        let log = settings.file.as_ref();
        let agent = agent::Agent::new(log.map(|f| f.with_file_name("agent-log.jsonl")));
        Self {
            engine: find_engine(&settings),
            settings,
            about: None,
            engine_files: false,
            project: None,
            opening: None,
            selected: 0,
            plan_panel: true,
            layer_panel: true,
            below: None,
            checks: HashMap::new(),
            allowed: HashMap::new(),
            solver: Solver::default(),
            hec_ras: false,
            before: None,
            version: None,
            threads: 1,
            at_once: plans::default_at_once(),
            ticked: HashSet::new(),
            running: Vec::new(),
            queue: VecDeque::new(),
            finished: 0,
            compared: HashMap::new(),
            to_compare: VecDeque::new(),
            agent,
            make: make::Make::default(),
            runs: Vec::new(),
            viewed: None,
            map: Map::default(),
            map_job: None,
            crs: String::new(),
            error: None,
            map_error: None,
            confirm_close: false,
            offer: None,
        }
    }

    /// Reads a project in the background: on a network folder that can take seconds.
    pub fn open_project(&mut self, path: &Path, ctx: &egui::Context) {
        let file = path.to_path_buf();
        let job = Job::start(ctx, move || {
            let project = Project::open(&file)?;
            let runs = engine::history(&project.runs_dir());
            Ok((project, runs))
        });
        self.opening = Some((path.to_path_buf(), job));
    }

    fn opened(&mut self, path: &Path, result: Opened, ctx: &egui::Context) {
        match result {
            Ok((p, mut runs)) => {
                // Sibling projects share fast-unsteady-runs and can both have a p01.
                // Match the input name, not the parent directory (projects can move).
                runs.retain(|r| belongs_to(&p, r));
                self.crs.clear();
                // One that cannot be read has nothing to show.
                let readable = |r: &PlanRow| r.error.is_none();
                let first = || p.plans.iter().position(readable);
                let current = p.plans.iter().position(|r| r.current && readable(r));
                self.selected = current.or_else(first).unwrap_or(0);
                let same = self.project.as_ref().is_some_and(|old| old.path == p.path);
                let ready = |r: &&PlanRow| matches!(r.input, Input::Ready { .. });
                let runnable = p.plans.iter().filter(ready);
                self.ticked = if same {
                    // Reloading keeps what was ticked.
                    runnable
                        .filter(|r| self.ticked.contains(&r.number))
                        .map(|r| r.number.clone())
                        .collect()
                } else {
                    runnable
                        .filter(|r| r.current)
                        .map(|r| r.number.clone())
                        .collect()
                };
                self.compared.clear();
                self.to_compare.clear();
                self.runs = runs;
                if !same {
                    // Another project's plans have the same numbers.
                    self.make.failed.clear();
                    self.make.release = None;
                }
                self.settings.last_project = Some(p.path.clone());
                self.project = Some(p);
                self.fit_solver();
                self.checks.clear();
                self.allowed.clear();
                self.agent.ask = None;
                self.before = None;
                self.viewed = None;
                self.map_job = None;
                self.map = Map::default();
                self.error = None;
                self.map_error = None;
                self.save_settings();
                self.compare_latest();
                self.check_selected(ctx);
                self.map_selected(ctx);
            }
            Err(e) => self.error = Some(format!("Could not open {}: {e}", path.display())),
        }
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.error = Some(e);
        }
    }

    fn plan(&self) -> Option<&PlanRow> {
        self.project.as_ref()?.plans.get(self.selected)
    }

    fn select(&mut self, i: usize, ctx: &egui::Context) {
        if i != self.selected {
            self.selected = i;
            self.viewed = None;
            self.fit_solver();
            self.map_selected(ctx);
        }
        self.check_selected(ctx);
    }

    /// The selected plan's input file.
    fn input(&self) -> Option<PathBuf> {
        match &self.plan()?.input {
            Input::Ready { path, .. } => Some(path.clone()),
            Input::Missing { .. } => None,
        }
    }

    /// The file whose layers the map shows for the selected plan. A plan the engine cannot run can
    /// still have results or a geometry to look at.
    fn map_source(&self) -> Option<PathBuf> {
        let plan = self.plan()?;
        let drawable = match &plan.input {
            Input::Ready { path, .. } => Some(path.clone()),
            Input::Missing { hdf, .. } => hdf.clone(),
        };
        drawable
            .or_else(|| plan.native_results.clone())
            .or_else(|| plan.geometry_hdf.clone())
    }

    fn description(&self) -> Option<&Description> {
        self.about.as_ref()?.ready()?.as_ref().ok()
    }

    /// The selected plan's input with what is allowed for it.
    fn key(&self) -> Option<Key> {
        self.key_of(self.plan()?)
    }

    fn key_of(&self, plan: &PlanRow) -> Option<Key> {
        let Input::Ready { path, .. } = &plan.input else {
            return None;
        };
        Some(Key {
            input: path.clone(),
            allowed: self.allowed.get(path).cloned().unwrap_or_default(),
            version: self.version_for(plan),
        })
    }

    /// The HEC-RAS version a plan is run as: the chosen one, or the nearest the engine has rules for.
    /// `None` when there is none to tell the engine.
    fn version_for(&self, plan: &PlanRow) -> Option<Version> {
        let known = &self.description()?.versions;
        if let Some(chosen) = self.version {
            return known.contains(&chosen).then_some(chosen);
        }
        let mut nearest_first = std::iter::once(plan.nearest()).chain(Version::ALL);
        nearest_first.find(|v| known.contains(v) && self.not_as(*v, [plan]).is_none())
    }

    /// Why these plans cannot all be run as a HEC-RAS version.
    fn not_as<'a>(
        &self,
        version: Version,
        plans: impl IntoIterator<Item = &'a PlanRow>,
    ) -> Option<&'static str> {
        let mut plans = plans.into_iter();
        (version == Version::V66)
            .then(|| plans.find_map(|p| p.not_as_66))
            .flatten()
    }

    /// Asks the engine what it can do, then about the selected plan. Each is asked once.
    fn check_selected(&mut self, ctx: &egui::Context) {
        if let Some(key) = self.key() {
            self.check(key, ctx);
        }
    }

    fn check(&mut self, key: Key, ctx: &egui::Context) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        if self.about.is_none() {
            self.about = Some(Job::start(ctx, move || engine.describe()));
        }
        if self.checks.contains_key(&key) {
            return;
        }
        // Without the description there is no job yet, and `poll` comes back here when it is in.
        let (version, allowed) = (key.version, key.allowed.clone());
        let job = self.look(&key, ctx, move |engine, stage, about| match stage {
            Ok(stage) => engine.assess_all(stage.input(), about, version, &allowed),
            Err(e) => Solver::ALL.map(|s| (s, Err(e.clone()))).into(),
        });
        if let Some(job) = job {
            self.checks.insert(key, job);
        }
    }

    /// Asks the engine something about a plan, away from the window. A plan that needs files of its
    /// own for that has them only until the answer is in.
    fn look<T: Send + 'static>(
        &self,
        key: &Key,
        ctx: &egui::Context,
        ask: impl FnOnce(&Engine, Result<&Stage, String>, &Description) -> T + Send + 'static,
    ) -> Option<Job<T>> {
        let engine = self.engine.clone()?;
        let description = self.description()?.clone();
        let project = self.project.as_ref()?;
        let companions = project.plans.iter().find_map(|p| match &p.input {
            Input::Ready {
                path, companions, ..
            } if *path == key.input => Some(companions.clone()),
            _ => None,
        });
        let runs = project.runs_dir();
        let input = key.input.clone();
        Some(Job::start(ctx, move || {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let new = !runs.exists();
            let dir = runs.join(format!(".check-{}-{n}", std::process::id()));
            let stage = Stage::new(&input, &companions.unwrap_or_default(), &dir);
            let answer = ask(&engine, stage.as_ref().map_err(Clone::clone), &description);
            drop(stage);
            if new {
                // Only looking at a plan leaves nothing behind. One with runs in it stays.
                let _ = std::fs::remove_dir(&runs);
            }
            answer
        }))
    }

    fn answers(&self, key: &Key) -> Option<&Answers> {
        self.checks.get(key)?.ready()
    }

    fn answer(&self, key: &Key, solver: Solver) -> Option<&Result<Assessment, String>> {
        let mut answers = self.answers(key)?.iter();
        answers.find(|(s, _)| *s == solver).map(|(_, a)| a)
    }

    /// The solvers that can run the selected plan as things are.
    fn able(&self) -> Vec<Solver> {
        // A run belongs to the open project, which is about to be replaced.
        if self.opening.is_some() {
            return Vec::new();
        }
        let answers = self.key().and_then(|k| self.answers(&k));
        let able = answers.into_iter().flatten();
        able.filter(|(s, _)| self.unfit(*s, self.plan()).is_none())
            .filter(|(_, a)| a.as_ref().is_ok_and(|a| a.supported))
            .map(|(s, _)| *s)
            .collect()
    }

    /// Why a solver cannot be used for these plans, known without asking the engine about them.
    fn unfit<'a>(
        &self,
        solver: Solver,
        plans: impl IntoIterator<Item = &'a PlanRow>,
    ) -> Option<String> {
        let about = self.description()?;
        let info = about.solver(solver);
        if info.in_build == Some(false) {
            return Some("Not in this engine build".into());
        }
        if info.two_d_only {
            let (mut all, mut without) = (0, 0);
            for p in plans {
                all += 1;
                without += usize::from(p.two_d == Some(false));
            }
            if without > 0 {
                return Some(if without == all {
                    "Only for 2D flow areas".into()
                } else {
                    format!("Only for 2D flow areas, which {without} of these {all} plans lack")
                });
            }
        }
        let problem = about.gpu_plugin_problem.as_ref();
        let problem = problem.filter(|_| info.needs_gpu_plugin)?;
        Some(format!("The CUDA plugin does not load: {problem}"))
    }

    /// Goes back to the engine's default when the chosen solver cannot run the selected plan.
    fn fit_solver(&mut self) {
        if self.unfit(self.solver, self.plan()).is_some()
            && let Some(solver) = self.description().and_then(Description::default_solver)
        {
            self.solver = solver;
        }
        if self
            .version
            .is_some_and(|v| self.not_as(v, self.plan()).is_some())
        {
            self.version = None;
        }
    }

    fn one_solver_only(&self) -> bool {
        let answers = self.key().and_then(|k| self.answers(&k));
        let mut answers = answers.into_iter().flatten();
        answers.any(|(_, a)| a.as_ref().is_ok_and(Assessment::one_solver_only))
    }

    /// A run with the version and permissions of `key`, which are the ones that were looked at.
    fn request(&self, plan: usize, solver: Solver, threads: usize, key: &Key) -> Option<Request> {
        let project = self.project.as_ref()?;
        let row = project.plans.get(plan)?;
        let Input::Ready {
            path, companions, ..
        } = &row.input
        else {
            return None;
        };
        let about = self.description()?;
        Some(Request {
            engine: self.engine.clone()?,
            input: path.clone(),
            companions: companions.clone(),
            runs_dir: project.runs_dir(),
            plan: row.number.clone(),
            choice: Choice {
                solver,
                version: key.version,
                opt_in: about.grants(solver, &key.allowed),
            },
            threads,
            progress: about.progress,
        })
    }

    fn view_results(&mut self, path: PathBuf, ctx: &egui::Context) {
        let native = self.references(&path).into_iter().next();
        let native = native.filter(|(name, _)| name == NATIVE);
        self.view_against(path, native, ctx);
    }

    /// Results of the selected plan that `path` can be compared with, HEC-RAS's first.
    fn references(&self, path: &Path) -> Vec<(String, PathBuf)> {
        let Some(plan) = self.plan() else {
            return Vec::new();
        };
        let native = plan.native_results.iter();
        let native = native.map(|p| (NATIVE.to_owned(), p.clone()));
        let runs = self.runs.iter().filter(|r| r.plan == plan.number);
        let runs = runs.filter_map(|r| Some((run_name(r), r.output.clone()?)));
        native.chain(runs).filter(|(_, p)| p != path).collect()
    }

    fn view_against(
        &mut self,
        path: PathBuf,
        reference: Option<(String, PathBuf)>,
        ctx: &egui::Context,
    ) {
        let file = path.clone();
        let summary = Job::start(ctx, move || results::summary(&file));
        let comparison = reference.clone().map(|(_, other)| {
            let file = path.clone();
            Job::start(ctx, move || results::compare(&file, &other))
        });
        self.viewed = Some(Viewed {
            path,
            summary,
            reference,
            comparison,
        });
        self.below = Some(Tab::Results);
    }

    fn load_map(&mut self, path: PathBuf, ctx: &egui::Context) {
        let file = path.clone();
        let project = self.project.as_ref().map(|p| p.path.clone());
        let unit = self.project.as_ref().map_or("", |p| p.length_unit());
        let wish = self.map.wish(&self.crs, unit);
        let read = move || {
            let mapper = project.map(|p| mapper::read(&p)).unwrap_or_default();
            map::make(layers::read(&file)?, mapper, wish)
        };
        self.map_job = Some((path, Job::start(ctx, read)));
    }

    /// Shows the selected plan on the map.
    fn map_selected(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.map_source() {
            self.load_map(path, ctx);
            return;
        }
        self.map_job = None;
        if let Err(e) = self.map.clear() {
            self.error = Some(e);
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some((_, job)) = &mut self.opening {
            job.poll();
        }
        if let Some((path, Job::Ready(result))) =
            self.opening.take_if(|(_, j)| matches!(j, Job::Ready(_)))
        {
            self.opened(&path, result, ctx);
        }
        if let Some(job) = &mut self.about {
            let waited = job.ready().is_none();
            job.poll();
            if waited && job.ready().is_some() {
                if let Some(solver) = self.description().and_then(Description::default_solver) {
                    self.solver = solver;
                }
                self.fit_solver();
                self.check_selected(ctx);
                // The versions the engine knows were not known when the run was asked for.
                let plans = self.project.as_ref().map(|p| &p.plans);
                let row = self.agent.ask.as_ref().zip(plans);
                let row = row.and_then(|(ask, plans)| plans.get(ask.plan));
                let version = row.and_then(|p| self.version_for(p));
                if let Some(ask) = &mut self.agent.ask {
                    ask.key.version = version;
                }
                if let Some(key) = self.agent.ask.as_ref().map(|a| a.key.clone()) {
                    self.check(key, ctx);
                }
            }
        }
        for job in self.checks.values_mut() {
            job.poll();
        }
        if let Some(v) = &mut self.viewed {
            v.summary.poll();
            if let Some(j) = &mut v.comparison {
                j.poll();
            }
        }
        if let Some((_, job)) = &mut self.map_job {
            job.poll();
        }
        if let Some((path, Job::Ready(result))) =
            self.map_job.take_if(|(_, j)| matches!(j, Job::Ready(_)))
        {
            let shown = result.and_then(|made| self.map.show(path, made));
            // An error about an earlier map no longer holds.
            let old = self.map_error.take();
            if old.is_some() && self.error == old {
                self.error = None;
            }
            if let Err(e) = &shown {
                self.error = Some(e.clone());
                self.map_error = Some(e.clone());
            }
            self.map.restore(ctx);
            self.map_changed(shown);
        }
        self.answer_agent(ctx);
        self.answer_map();
        self.poll_before(ctx);
        self.poll_runs(ctx);
        self.poll_make(ctx);
    }

    pub fn logic(&mut self, ctx: &egui::Context, render: Option<RenderState>) {
        self.dropped(ctx);
        self.map.logic(ctx, render);
        self.poll(ctx);
        if !self.running.is_empty() || self.make.working() {
            // The elapsed time.
            ctx.request_repaint_after(Duration::from_millis(250));
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm_close = true;
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.spacing_mut().button_padding = egui::vec2(9.0, 4.0);
        ui.spacing_mut().item_spacing = egui::vec2(9.0, 5.0);
        egui::Panel::top("top").show(ui, |ui| self.top(ui, &ctx));
        self.agent_window(&ctx);
        self.engine_window(&ctx);
        egui::Panel::bottom("notice").show(ui, |ui| {
            ui.label(
                "Experimental. The fast-unsteady engine is not HEC-RAS and its results are not \
                 for regulatory use. Validate each model against HEC-RAS.",
            );
        });
        if self.project.is_none() {
            egui::CentralPanel::default().show(ui, |ui| self.welcome(ui, &ctx));
            self.offer_question(&ctx);
            offer::hint(&ctx);
            return;
        }
        self.shortcuts(&ctx);
        // Every panel can be resized. The limits leave some of the map in view.
        let (width, height) = (ui.available_width(), ui.available_height());
        egui::Panel::left("project")
            .resizable(true)
            .default_size((width * 0.26).clamp(240.0, 350.0))
            .min_size(200.0)
            .max_size((width * 0.5).max(200.0))
            .show(ui, |ui| self.plan_list(ui, &ctx));
        if self.plan_panel || self.layer_panel {
            egui::Panel::right("plan")
                .resizable(true)
                .default_size((width * 0.23).clamp(230.0, 320.0))
                .min_size(200.0)
                .max_size((width * 0.45).max(200.0))
                .show(ui, |ui| self.right_side(ui, height, &ctx));
        }
        if let Some(tab) = self.below {
            egui::Panel::bottom("below")
                .resizable(true)
                .default_size(height * 0.28)
                .min_size(110.0)
                .max_size((height * 0.7).max(110.0))
                .show(ui, |ui| match tab {
                    Tab::Runs => self.run_list(ui, &ctx),
                    Tab::Results => self.results(ui, &ctx),
                });
        }
        egui::CentralPanel::default().show(ui, |ui| self.map_view(ui, &ctx));
        if self.confirm_close {
            self.close_question(&ctx);
        } else if self.agent.ask.is_some() {
            self.approval(&ctx);
        } else if self.before.is_some() {
            self.before_question(&ctx);
        } else {
            self.offer_question(&ctx);
        }
        offer::hint(&ctx);
    }

    /// The selected plan, and the map's layers below it.
    fn right_side(&mut self, ui: &mut Ui, height: f32, ctx: &egui::Context) {
        if !self.plan_panel {
            self.layer_list(ui, ctx);
            return;
        }
        if self.layer_panel {
            egui::Panel::bottom("layers")
                .resizable(true)
                .default_size(height * 0.45)
                .min_size(90.0)
                .max_size((height - 150.0).max(90.0))
                .show(ui, |ui| self.layer_list(ui, ctx));
        }
        self.plan_details(ui, ctx);
    }

    /// The buttons that open and close the panels around the map.
    fn panel_buttons(&mut self, ui: &mut Ui) {
        let key = |ui: &Ui, key| {
            ui.ctx()
                .format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key))
        };
        let hint = key(ui, egui::Key::Num1);
        ui.toggle_value(&mut self.plan_panel, "Plan")
            .on_hover_text(hint);
        for (tab, name, k) in [
            (Tab::Runs, "Runs", egui::Key::Num2),
            (Tab::Results, "Results", egui::Key::Num3),
        ] {
            let hint = key(ui, k);
            let on = self.below == Some(tab);
            if ui.selectable_label(on, name).on_hover_text(hint).clicked() {
                self.below = (!on).then_some(tab);
            }
        }
        let hint = key(ui, egui::Key::Num4);
        ui.toggle_value(&mut self.layer_panel, "Layers")
            .on_hover_text(hint);
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.agent.ask.is_some() || self.confirm_close || self.offer_is_shown() {
            return;
        }
        let pressed = |key| {
            let shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key);
            ctx.input_mut(|i| i.consume_shortcut(&shortcut))
        };
        if pressed(egui::Key::Num1) {
            self.plan_panel = !self.plan_panel;
        }
        for (key, tab) in [
            (egui::Key::Num2, Tab::Runs),
            (egui::Key::Num3, Tab::Results),
        ] {
            if pressed(key) {
                self.below = (self.below != Some(tab)).then_some(tab);
            }
        }
        if pressed(egui::Key::Num4) {
            self.layer_panel = !self.layer_panel;
        }
    }

    /// Whether a file the engine needs is missing or does not load. They come with the program,
    /// so otherwise there is nothing to set.
    fn engine_problem(&self) -> bool {
        let answers = self.key().and_then(|k| self.answers(&k));
        // A build without GPU solvers needs no plugin.
        let plugin = self.description().is_some_and(|d| {
            d.gpu_plugin_problem.is_some() && d.solver(Solver::GpuAmg).in_build == Some(true)
        });
        self.engine.is_none()
            || plugin
            || matches!(self.about.as_ref().and_then(Job::ready), Some(Err(_)))
            || answers.is_some_and(|a| {
                a.iter()
                    .any(|(_, r)| r.as_ref().is_err_and(|e| e.contains("mkl_rt")))
            })
    }

    fn close_question(&mut self, ctx: &egui::Context) {
        egui::Modal::new(egui::Id::unique("close")).show(ctx, |ui| {
            ui.label(if self.make.working() {
                "HEC-RAS is still working on a plan. Closing the window stops it, and plans that run."
            } else {
                "Plans are still running. Closing the window stops them."
            });
            ui.horizontal(|ui| {
                if ui.button("Keep running").clicked() {
                    self.confirm_close = false;
                }
                if ui.button("Stop them and close").clicked() {
                    self.stop_all();
                    self.running.clear();
                    self.make = make::Make::default();
                    self.confirm_close = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }

    fn pick_project(&mut self, ctx: &egui::Context) {
        let mut dialog = rfd::FileDialog::new().add_filter("HEC-RAS project", &["prj"]);
        if let Some(dir) = self.settings.last_project.as_ref().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.open_project(&path, ctx);
        }
    }

    fn top(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.horizontal_wrapped(|ui| {
            // A run belongs to the open project.
            let idle = !self.busy() && !self.make.working() && self.opening.is_none();
            if ui
                .add_enabled(idle, egui::Button::new("Open project…"))
                .clicked()
            {
                self.pick_project(ctx);
            }
            let open = self.project.as_ref().map(|p| p.path.clone());
            if let Some(path) = open
                && ui.add_enabled(idle, egui::Button::new("Reload")).clicked()
            {
                self.open_project(&path, ctx);
            }
            ui.separator();
            match &self.engine {
                Some(e) => {
                    let version = self.description().map(|d| d.version.as_str());
                    let version = version.filter(|v| !v.is_empty());
                    let name = e.exe.file_name().unwrap_or_default().to_string_lossy();
                    ui.label(format!("Engine: {}", version.unwrap_or(&name)))
                        .on_hover_text(e.exe.display().to_string());
                    if let Some(Err(e)) = self.about.as_ref().and_then(Job::ready) {
                        ui.colored_label(bad(ui), "does not start").on_hover_text(e);
                    }
                }
                None => {
                    ui.colored_label(bad(ui), "fast-unsteady engine not found");
                }
            }
            if self.engine_problem() && ui.button("Engine files…").clicked() {
                self.engine_files = !self.engine_files;
            }
            ui.separator();
            let (color, word) = if self.agent.server.is_some() {
                (good(ui), "Agent access: on")
            } else {
                (ui.visuals().text_color(), "Agent access: off")
            };
            if ui
                .button(RichText::new(word).color(color))
                .on_hover_text("Let an AI agent on this computer use this window")
                .clicked()
            {
                self.agent.shown = !self.agent.shown;
            }
            if self.project.is_some() {
                ui.separator();
                self.panel_buttons(ui);
            }
        });
        if let Some((path, _)) = &self.opening {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Opening");
                path_label(ui, path);
            });
        }
        let mut dismissed = false;
        if let Some(e) = &self.error {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(bad(ui), e);
                dismissed = ui.small_button("Dismiss").clicked();
            });
        }
        if dismissed {
            self.error = None;
        }
    }

    fn engine_window(&mut self, ctx: &egui::Context) {
        let mut open = self.engine_files;
        let mut changed = false;
        egui::Window::new("Engine files")
            .open(&mut open)
            .default_width(640.0)
            .show(ctx, |ui| {
                // A run in progress keeps the files it started with.
                let idle = !self.busy() && self.opening.is_none();
                let found = self.engine.as_ref().map(|e| e.exe.clone());
                let set = &mut self.settings;
                changed |= file_row(
                    ui,
                    idle,
                    "Engine",
                    &mut set.engine,
                    found.as_deref(),
                    || rfd::FileDialog::new().pick_file(),
                );
                ui.small("The fast-unsteady program.");
                changed |= file_row(ui, idle, "oneMKL folder", &mut set.mkl_dir, None, || {
                    rfd::FileDialog::new().pick_folder()
                });
                ui.small("Holds mkl_rt.3.dll. Needed by a oneMKL build unless PATH has it.");
                changed |= file_row(ui, idle, "CUDA plugin", &mut set.gpu_plugin, None, || {
                    rfd::FileDialog::new().pick_file()
                });
                ui.small(
                    "fast_unsteady_gpu_agmg, for the GPU solvers. Needed unless it is beside the \
                     engine.",
                );
                ui.separator();
                match self.about.as_ref().and_then(Job::ready) {
                    None => {}
                    Some(Err(e)) => {
                        ui.colored_label(bad(ui), e);
                    }
                    Some(Ok(d)) => {
                        if d.version.is_empty() {
                            ui.colored_label(
                                warn(ui),
                                "This engine is too old to say which solvers it has. Each is tried \
                                 instead.",
                            );
                        }
                        match &d.gpu_plugin_problem {
                            Some(e) => ui.colored_label(warn(ui), format!("GPU solvers: {e}")),
                            None if !d.version.is_empty() => {
                                ui.colored_label(good(ui), "The CUDA plugin loads.")
                            }
                            None => ui.label(""),
                        };
                    }
                }
            });
        self.engine_files = open;
        if changed {
            self.engine = find_engine(&self.settings);
            self.save_settings();
            self.about = None;
            self.before = None;
            self.checks.clear();
            self.check_selected(ctx);
        }
    }

    fn welcome(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.add_space(ui.available_height() * 0.22);
        ui.vertical_centered(|ui| {
            ui.heading(RichText::new("Open a HEC-RAS project").size(24.0));
            ui.label("Inspect its plans and run them with the fast-unsteady engine.");
            ui.add_space(12.0);
            if ui.add(primary("Choose a .prj file…")).clicked() {
                self.pick_project(ctx);
            }
            ui.label("or drop its folder or .prj file here");
            let last = self.settings.last_project.clone();
            if let Some(last) = last {
                ui.add_space(6.0);
                if ui.button(format!("Reopen {}", last.display())).clicked() {
                    self.open_project(&last, ctx);
                }
            }
        });
    }

    /// What the engine says about this plan: for the chosen solver, then for each of them.
    fn solvers(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if self.engine.is_none() {
            ui.label("The fast-unsteady engine was not found. Use Engine files… at the top to see what can run this plan.");
            return;
        }
        if let Some(Err(e)) = self.about.as_ref().and_then(Job::ready) {
            ui.colored_label(bad(ui), e);
            return;
        }
        let Some(key) = self.key() else { return };
        let about = self.description().cloned();
        let answer = self.answer(&key, self.solver).cloned();
        self.answer_detail(ui, &key, answer.as_ref(), ctx);
        let mut solver = self.solver;
        let compact = ui.available_width() < 780.0;
        ui.collapsing("Solvers", |ui| {
            egui::Grid::new("solvers")
                .num_columns(3)
                .striped(true)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.strong("Solver");
                    ui.strong("Notes");
                    ui.strong("Availability");
                    ui.end_row();
                    for s in Solver::ALL {
                        let info = about.as_ref().map(|d| d.solver(s)).unwrap_or_default();
                        let name = format!("{} ({})", s.label(), s.flag());
                        let label = if compact { s.flag() } else { name.as_str() };
                        let unfit = self.unfit(s, self.plan());
                        ui.add_enabled_ui(unfit.is_none(), |ui| {
                            ui.radio_value(&mut solver, s, label)
                                .on_hover_text(&name)
                                .on_disabled_hover_text(unfit.as_deref().unwrap_or_default());
                        });
                        let mut notes = Vec::new();
                        if info.default {
                            notes.push("engine default");
                        }
                        if info.two_d_only {
                            notes.push("2D only");
                        }
                        if info.experimental {
                            notes.push("experimental");
                        }
                        ui.label(notes.join(", "));
                        if let Some(why) = unfit {
                            ui.weak(why);
                        } else {
                            match self.answer(&key, s) {
                                None => {
                                    ui.spinner();
                                }
                                Some(Err(_)) => {
                                    ui.colored_label(bad(ui), "Could not be checked");
                                }
                                Some(Ok(a)) if a.supported => {
                                    ui.colored_label(good(ui), "Can run this plan");
                                }
                                Some(Ok(a)) => match &a.opt_in {
                                    Some(o) => {
                                        let text = format!("Needs {}", o.names().join(", "));
                                        ui.colored_label(warn(ui), text);
                                    }
                                    None => {
                                        ui.colored_label(bad(ui), "Cannot run this plan");
                                    }
                                },
                            }
                        }
                        ui.end_row();
                    }
                });
        });
        self.solver = solver;
    }

    /// Why the chosen solver can or cannot run the plan, and the permission that would admit it.
    fn answer_detail(
        &mut self,
        ui: &mut Ui,
        key: &Key,
        answer: Option<&Result<Assessment, String>>,
        ctx: &egui::Context,
    ) {
        let Key { input, allowed, .. } = key;
        let mut set = None;
        if !allowed.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    warn(ui),
                    format!(
                        "Allowed for this plan, for testing only: {}.",
                        allowed.names().join(", ")
                    ),
                );
                if ui.button("Withdraw").clicked() {
                    set = Some(OptIn::default());
                }
            });
        }
        match answer {
            None => {}
            Some(Err(e)) => {
                ui.colored_label(bad(ui), e);
            }
            Some(Ok(a)) => {
                if !a.supported {
                    ui.colored_label(
                        bad(ui),
                        if a.opt_in.is_some() {
                            "This solver needs your permission to run this plan, because of:"
                        } else {
                            "This solver cannot run this plan, because of:"
                        },
                    );
                    for f in &a.blocking {
                        ui.label(format!("• {} ({})", f.detail, f.key));
                    }
                    for known in &a.differs {
                        ui.colored_label(warn(ui), format!("Compared with HEC-RAS: {known}"));
                    }
                    if !a.cleared_too.is_empty() {
                        let keys: Vec<_> = a.cleared_too.iter().map(|f| f.key.as_str()).collect();
                        ui.small(format!(
                            "The same permission also clears: {}.",
                            keys.join(", ")
                        ));
                    }
                }
                if let Some(need) = &a.opt_in {
                    ui.label(
                        "It would run with features that are not qualified against HEC-RAS. Use such \
                         results for testing only.",
                    );
                    let text = format!("Allow {}", need.names().join(", "));
                    if ui.button(text).clicked() {
                        let mut more = allowed.clone();
                        more.add(need);
                        set = Some(more);
                    }
                }
                for f in &a.not_compared {
                    ui.colored_label(warn(ui), format!("{}: {}", f.key, f.detail));
                }
                for o in &a.omitted {
                    ui.colored_label(warn(ui), format!("Will be left out: {o}"));
                }
                ui.collapsing(format!("All {} features checked", a.features.len()), |ui| {
                    egui::Grid::new("features")
                        .num_columns(3)
                        .striped(true)
                        .show(ui, |ui| {
                            for f in &a.features {
                                let color = if f.support == "refused" {
                                    bad(ui)
                                } else {
                                    good(ui)
                                };
                                ui.colored_label(color, &f.support);
                                ui.label(RichText::new(&f.key).monospace());
                                ui.label(&f.detail);
                                ui.end_row();
                            }
                        });
                });
            }
        }
        if let Some(set) = set {
            self.allowed.insert(input.clone(), set);
            self.check_selected(ctx);
        }
    }

    fn run_list(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if self.runs.is_empty() && self.running.is_empty() {
            ui.heading("No runs yet");
            ui.label("Tick plans in the list and run them.");
            return;
        }
        for a in &self.running {
            ui.horizontal(|ui| {
                ui.strong(format!("{} with {}", a.run.plan, a.run.solver.flag()));
                if ui.button("Cancel").clicked() {
                    a.run.cancel();
                }
                a.bar(ui);
            });
            if !a.log.is_empty() {
                ui.push_id(&a.run.plan, |ui| {
                    ui.collapsing("Engine log", |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(160.0)
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                for l in &a.log {
                                    ui.label(RichText::new(l).monospace());
                                }
                            });
                    });
                });
            }
        }
        let mut view = None;
        let mut show = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for r in &self.runs {
                ui.group(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        let (color, word) = match r.status {
                            Status::Written => (good(ui), "Completed"),
                            Status::Refused => (warn(ui), "Refused"),
                            Status::Failed => (bad(ui), "Failed"),
                            Status::Cancelled => (warn(ui), "Cancelled"),
                        };
                        ui.colored_label(color, word);
                        ui.strong(run_name(r));
                        ui.label(format!("{:.1} s in total", r.wall_seconds));
                        if let Some(s) = r.compute_seconds() {
                            ui.label(format!("{s:.2} s computing"));
                        }
                        if let Some(s) = r.solver_text() {
                            ui.label(format!("solver: {s}"));
                        }
                        if let Some(t) = r.accuracy_tier() {
                            let color = if t == "unqualified" {
                                warn(ui)
                            } else {
                                ui.visuals().text_color()
                            };
                            ui.colored_label(color, format!("accuracy tier: {t}")).on_hover_text(
                                "The engine's grade for this kind of plan against HEC-RAS: L1 is \
                                 bitwise, L2 within engineering limits. It is not a check of this \
                                 model.",
                            );
                        }
                    });
                    let unqualified = r.unqualified();
                    if !unqualified.is_empty() {
                        ui.colored_label(
                            warn(ui),
                            format!("Unqualified, for testing only: {}", unqualified.join(", ")),
                        );
                    }
                    for o in &r.omitted {
                        ui.colored_label(warn(ui), format!("Left out: {o}"));
                    }
                    if let Some(note) = &r.prepared {
                        ui.small(note);
                    }
                    if let Some(m) = &r.message {
                        ui.label(m);
                    }
                    if let Some(out) = &r.output {
                        ui.horizontal(|ui| {
                            if ui.button("View results").clicked() {
                                view = Some((r.plan.clone(), out.clone()));
                            }
                            if ui.button("Show on map").clicked() {
                                show = Some(out.clone());
                            }
                            path_label(ui, out);
                        });
                    }
                });
            }
        });
        if let Some((plan, out)) = view {
            // A run may be of a plan other than the selected one: compare it with its own.
            if let Some(i) = self
                .project
                .as_ref()
                .and_then(|p| p.plans.iter().position(|r| r.number == plan))
            {
                self.select(i, ctx);
            }
            self.view_results(out, ctx);
        }
        if let Some(out) = show {
            self.load_map(out, ctx);
        }
    }

    fn results(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let mut open = None;
        let Some(v) = &self.viewed else {
            ui.heading("Choose results");
            if ui.button("Browse runs").clicked() {
                self.below = Some(Tab::Runs);
            }
            if let Some(native) = self.plan().and_then(|p| p.native_results.clone())
                && ui.button("View HEC-RAS results").clicked()
            {
                self.view_results(native, ctx);
            }
            return;
        };
        let unit = self
            .project
            .as_ref()
            .map_or("model units", Project::length_unit);
        let references = self.references(&v.path);
        let mut against = None;
        ui.horizontal(|ui| {
            if ui.button("Show on map").clicked() {
                open = Some(v.path.clone());
            }
            path_label(ui, &v.path);
        });
        egui::ScrollArea::both().id_salt("results").show(ui, |ui| {
            if !references.is_empty() {
                let name = v.reference.as_ref().map_or("nothing", |(n, _)| n.as_str());
                ui.horizontal(|ui| {
                    ui.heading("Compared with");
                    egui::ComboBox::from_id_salt("reference")
                        .width(320.0)
                        .selected_text(name)
                        .show_ui(ui, |ui| {
                            for r in &references {
                                let on = v.reference.as_ref() == Some(r);
                                if ui.selectable_label(on, &r.0).clicked() {
                                    against = Some((v.path.clone(), r.clone()));
                                }
                            }
                        });
                });
            }
            if let Some(job) = &v.comparison {
                match job.ready() {
                    None => {
                        ui.spinner();
                    }
                    Some(Err(e)) => {
                        ui.colored_label(warn(ui), format!("Not compared: {e}"));
                    }
                    Some(Ok(rows)) => {
                        differences(ui, rows, unit);
                    }
                }
                ui.add_space(8.0);
            }
            match v.summary.ready() {
                None => {
                    ui.spinner();
                }
                Some(Err(e)) => {
                    ui.colored_label(bad(ui), e);
                }
                Some(Ok(s)) => summary(ui, s, unit),
            }
        });
        if let Some(path) = open {
            self.load_map(path, ctx);
        }
        if let Some((path, reference)) = against {
            self.view_against(path, Some(reference), ctx);
        }
    }

    fn map_view(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let mut result = Ok(());
        let source = self.map_source();
        ui.horizontal(|ui| {
            if let Some(path) = &source
                && self.map.shown.as_ref() != Some(path)
                && ui
                    .add_enabled(self.map_job.is_none(), egui::Button::new("Show this plan"))
                    .clicked()
            {
                self.load_map(path.clone(), ctx);
            }
            if self.map_job.is_some() {
                ui.spinner();
                ui.label("Reading layers…");
            }
            let Some(shown) = self.map.shown.clone() else {
                return;
            };
            if ui.button("Full extent").clicked() {
                result = self.map.zoom_full();
            }
            path_label(ui, &shown);
        });
        if let Err(e) = result {
            self.error = Some(e);
        }
        for n in &self.map.notes {
            ui.colored_label(warn(ui), n);
        }
        if self.map.shown.is_none() {
            if self.map_job.is_none() {
                ui.label("This plan has no HDF to draw yet.");
                if let Some(p) = self.plan().filter(|p| make::lacks_files(p)).cloned() {
                    ui.label("HEC-RAS can create the files that hold its geometry and inputs.");
                    self.make_box(ui, &p, ctx);
                }
            }
            return;
        }
        // Also after a system was typed in, so that a wrong one can be corrected.
        if !self.map.placed || !self.crs.is_empty() {
            ui.horizontal(|ui| {
                let label = ui.label("Coordinate system if missing");
                ui.add(egui::TextEdit::singleline(&mut self.crs).hint_text("EPSG:2965"))
                    .labelled_by(label.id);
                let idle = self.map_job.is_none() && !self.crs.trim().is_empty();
                if ui.add_enabled(idle, egui::Button::new("Apply")).clicked()
                    && let Some(shown) = self.map.shown.clone()
                {
                    self.load_map(shown, ctx);
                }
            });
        }
        let unit = self.project.as_ref().map_or("", |p| p.length_unit());
        self.legend(ui, unit);
        self.map.view(ui);
    }

    /// The map's layers, grouped as in RAS Mapper, each with a box to turn it on or off.
    fn layer_list(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        egui::ScrollArea::vertical()
            .id_salt("layers")
            .auto_shrink([false, false])
            .show(ui, |ui| self.layer_rows(ui, ctx));
    }

    fn layer_rows(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let mut result = Ok(());
        if self.map.shown.is_none() {
            ui.small("The map's layers are listed here.");
            return;
        }
        ui.strong("Geometry and results");
        // The list reads from the top of the map down.
        for i in (0..self.map.vectors.len()).rev() {
            let v = &self.map.vectors[i];
            let mut on = v.on;
            let mut changed = false;
            ui.horizontal(|ui| {
                match v.color {
                    Some(color) => line_sample(ui, color),
                    // The depth classes have a legend above the map.
                    None => ui.add_space(LINE_SAMPLE + ui.spacing().item_spacing.x),
                }
                changed = ui.checkbox(&mut on, &v.name).changed();
                if on && self.map.too_small(i) {
                    ui.weak("zoom in to see");
                }
            });
            if changed {
                result = self.map.show_vector(i, on);
            }
        }
        let mut heading = "";
        let mut change = None;
        for (i, p) in self.map.pictures.iter().enumerate() {
            let group = if p.raster.is_terrain() {
                "Terrains"
            } else {
                "Map layers"
            };
            if group != heading {
                ui.add_space(8.0);
                ui.strong(group);
                heading = group;
            }
            let mut on = p.on;
            let readable = p.raster.pixels.is_ok();
            let name = if p.used {
                RichText::new(&p.raster.name).strong()
            } else {
                RichText::new(&p.raster.name)
            };
            let mut hint = format!("{}: {}", p.raster.kind, p.raster.path.display());
            if p.used {
                hint.push_str("\nThe geometry on the map was made with this layer.");
            }
            ui.horizontal(|ui| {
                let row = ui.add_enabled(readable, egui::Checkbox::new(&mut on, name));
                if row.on_hover_text(hint).changed() {
                    change = Some((i, on));
                }
                if p.busy() {
                    ui.spinner();
                }
            });
            ui.indent(("layer", i), |ui| {
                if !p.raster.is_terrain() && p.raster.kind != p.raster.name {
                    ui.small(&p.raster.kind);
                }
                if let Some(problem) = &p.problem {
                    ui.colored_label(warn(ui), problem);
                }
                if p.on {
                    for note in &p.notes {
                        ui.small(note);
                    }
                    self.raster_legend(ui, i, p);
                }
            });
        }
        if self.map.pictures.is_empty() {
            ui.add_space(8.0);
            ui.small("The project has no terrain or map layers in RAS Mapper.");
        }
        if self.map.placed {
            ui.add_space(8.0);
            ui.strong("Background");
            let mut streets = self.map.streets;
            let row = ui.checkbox(&mut streets, "Street map").on_hover_text(
                "Downloads tiles from openstreetmap.org, which shows that server the area \
                     you are looking at.",
            );
            if row.changed() {
                result = self.map.set_streets(streets);
            }
        }
        if let Some((i, on)) = change {
            self.map.show_picture(i, on, ctx);
        }
        if let Err(e) = result {
            self.error = Some(e);
        }
    }

    fn raster_legend(&self, ui: &mut Ui, i: usize, picture: &map::Picture) {
        if let Style::Terrain { colors } = &picture.raster.style {
            let unit = self.project.as_ref().map_or("", |p| p.length_unit());
            for (value, [r, g, b, _]) in colors.iter().rev() {
                swatch(
                    ui,
                    Color32::from_rgb(*r, *g, *b),
                    &format!("{value:.1} {unit}"),
                );
            }
            return;
        }
        let classes = self.map.classes(picture);
        if classes.is_empty() {
            return;
        }
        egui::CollapsingHeader::new(format!("{} classes", classes.len()))
            .id_salt(("classes", i))
            .default_open(classes.len() <= 20)
            .show(ui, |ui| {
                for (color, text) in classes {
                    swatch(ui, color, &text);
                }
            });
    }

    /// The colours of the depth classes.
    fn legend(&self, ui: &mut Ui, unit: &str) {
        for (name, classes) in self.map.depth_classes() {
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("{name} ({unit})"));
                for (color, low, high) in classes {
                    color_box(ui, color);
                    ui.label(format!("{low:.2}–{high:.2}"));
                }
            });
        }
    }
}

fn color_box(ui: &mut Ui, color: Color32) {
    let size = egui::vec2(14.0, 14.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter()
        .rect_stroke(rect, 2.0, line, egui::StrokeKind::Inside);
}

/// Points.
const LINE_SAMPLE: f32 = 16.0;

fn line_sample(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(LINE_SAMPLE, 14.0), egui::Sense::hover());
    let middle = egui::pos2(rect.left(), rect.center().y - 1.5);
    let line = egui::Rect::from_min_size(middle, egui::vec2(LINE_SAMPLE, 3.0));
    ui.painter().rect_filled(line, 1.0, color);
}

fn swatch(ui: &mut Ui, color: Color32, text: &str) {
    ui.horizontal(|ui| {
        color_box(ui, color);
        ui.add(egui::Label::new(RichText::new(text).small()).wrap());
    });
}

/// The name of HEC-RAS's own results among those to compare with.
const NATIVE: &str = "HEC-RAS results";

fn belongs_to(project: &Project, record: &Record) -> bool {
    let Some(input) = record.input.file_name() else {
        return false;
    };
    let Some(stem) = project.path.file_stem() else {
        return false;
    };
    ["hdf", "tmp.hdf"].iter().any(|suffix| {
        let mut expected = stem.to_owned();
        expected.push(".");
        expected.push(&record.plan);
        expected.push(".");
        expected.push(*suffix);
        input.eq_ignore_ascii_case(&expected)
    })
}

fn run_name(r: &Record) -> String {
    let folder = r.folder.file_name().unwrap_or_default().to_string_lossy();
    let version = r.solved_as().map(|v| format!(", as {}", v.release()));
    match r.solver_text() {
        Some(s) => format!("{folder} ({s}{})", version.unwrap_or_default()),
        None => folder.into_owned(),
    }
}

fn find_engine(settings: &Settings) -> Option<Engine> {
    let chosen = settings.engine.clone().filter(|p| p.is_file());
    Some(Engine {
        exe: chosen.or_else(engine::locate)?,
        mkl_dir: settings.mkl_dir.clone(),
        gpu_plugin: settings.gpu_plugin.clone(),
    })
}

/// One file the engine needs: where it is, and buttons to choose it or go back to searching.
/// Returns whether it changed.
fn file_row(
    ui: &mut Ui,
    enabled: bool,
    name: &str,
    value: &mut Option<PathBuf>,
    found: Option<&Path>,
    pick: impl FnOnce() -> Option<PathBuf>,
) -> bool {
    let before = value.clone();
    ui.horizontal(|ui| {
        ui.strong(name);
        if ui
            .add_enabled(enabled, egui::Button::new("Choose…"))
            .clicked()
            && let Some(path) = pick()
        {
            *value = Some(path);
        }
        if value.is_some()
            && ui
                .add_enabled(enabled, egui::Button::new("Search instead"))
                .clicked()
        {
            *value = None;
        }
        match value.as_deref().or(found) {
            Some(path) => {
                ui.add(
                    egui::Label::new(RichText::new(path.display().to_string()).monospace())
                        .truncate(),
                );
            }
            None => {
                ui.label("searched for");
            }
        }
    });
    *value != before
}

/// Identify a result by run folder as well as file name. Hover for the full path.
fn path_label(ui: &mut Ui, path: &Path) {
    let parent = path.parent();
    let name = if parent
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .is_some_and(|n| n == "fast-unsteady-runs")
    {
        PathBuf::from(parent.and_then(Path::file_name).unwrap_or_default())
            .join(path.file_name().unwrap_or_default())
    } else {
        PathBuf::from(path.file_name().unwrap_or_default())
    };
    let name = name.to_string_lossy();
    ui.add(egui::Label::new(RichText::new(name.as_ref()).monospace()).truncate())
        .on_hover_text(path.display().to_string());
}

fn differences(ui: &mut Ui, rows: &[Difference], unit: &str) {
    egui::Grid::new("differences")
        .num_columns(4)
        .striped(true)
        .show(ui, |ui| {
            for h in [
                "Where",
                "Elements",
                "Bitwise identical",
                "Largest difference",
            ] {
                ui.strong(h);
            }
            ui.end_row();
            for d in rows {
                ui.label(&d.name);
                ui.label(d.elements.to_string());
                ui.label(d.identical.to_string());
                ui.label(if d.at.is_empty() {
                    "none".into()
                } else {
                    format!("{:.6} {unit} at {}", d.largest, d.at)
                });
                ui.end_row();
            }
        });
    ui.small(
        "Maximum water surface only, in the model's length units. This is a quick check, not an \
         equivalence test.",
    );
}

fn summary(ui: &mut Ui, s: &Summary, unit: &str) {
    for n in &s.notes {
        ui.colored_label(warn(ui), n);
    }
    ui.heading(format!("Highest maximum water surface ({unit})"));
    egui::Grid::new("peaks")
        .num_columns(4)
        .striped(true)
        .show(ui, |ui| {
            for h in ["Where", "Elements", "Elevation", "At"] {
                ui.strong(h);
            }
            ui.end_row();
            for p in &s.peaks {
                ui.label(&p.name);
                ui.label(p.elements.to_string());
                ui.label(format!("{:.3}", p.highest_wse));
                ui.label(&p.at);
                ui.end_row();
            }
        });
    ui.add_space(8.0);
    ui.heading("Run summary");
    egui::Grid::new("attributes")
        .num_columns(3)
        .striped(true)
        .show(ui, |ui| {
            for (group, name, value) in &s.attributes {
                ui.label(group);
                ui.strong(name);
                ui.label(value);
                ui.end_row();
            }
        });
}

#[cfg(test)]
mod tests;

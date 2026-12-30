//! The window: a project's plans on the left, the map, the selected plan and the map's layers on the
//! right, and runs and results below the map.

mod agent;
mod before;
mod checks;
mod early;
mod layer_panel;
mod legend;
pub mod make;
mod map;
mod offer;
mod overlay;
mod plans;
mod rasters;
mod results_panel;
pub mod settings;
mod shapes;
mod tree;

use checks::{Answers, Key, Look};
use eframe::egui::{self, Color32, RichText, Ui};
use eframe::egui_wgpu::RenderState;
use map::{Map, Prepared};
use ras_gui_core::engine::{
    self, Assessment, Choice, Description, Engine, Event, OptIn, Record, Request, Solver, Status,
    Version,
};
use ras_gui_core::layers;
use ras_gui_core::project::{Input, InputKind, PlanRow, Project};
use ras_gui_core::results::{self, Comparison, Difference, Summary};
use ras_gui_core::stage::Stage;
use results_panel::belongs_to;
use settings::Settings;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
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

/// What the user is told when the window cannot be made at all, with what to try.
pub fn startup_message(error: &str) -> String {
    format!(
        "The window could not be opened, so the program cannot start.\n\n\
         Try these:\n\
         - Update the graphics driver.\n\
         - If you are connected by Remote Desktop, go to the computer itself and start the \
         program there.\n\
         - Set WGPU_BACKEND=gl and start the program again.\n\n\
         Details: {error}"
    )
}

/// A file chooser that is open beside the window, and what it chooses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    Project,
    Engine,
    MklDir,
    GpuPlugin,
    Python,
}

/// Work on its own thread, whose answer is taken by the frame after it is ready.
enum Job<T> {
    Working(Receiver<T>),
    Ready(T),
    /// It ended without answering.
    Gone,
}

impl<T: Send + 'static> Job<T> {
    fn start(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // Also after a panic the window is to look, and finds that nobody answers.
            if let Ok(v) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
                let _ = tx.send(v);
            }
            ctx.request_repaint();
        });
        Self::Working(rx)
    }

    fn poll(&mut self) {
        if let Self::Working(rx) = self {
            match rx.try_recv() {
                Ok(v) => *self = Self::Ready(v),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => *self = Self::Gone,
            }
        }
    }

    /// Polls. A worker that ended without answering has this one.
    fn poll_or(&mut self, answer: impl FnOnce() -> T) {
        if self.poll_gone() {
            *self = Self::Ready(answer());
        }
    }

    /// Polls, and says whether the worker ended without answering.
    fn poll_gone(&mut self) -> bool {
        self.poll();
        matches!(self, Self::Gone)
    }

    fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(v) => Some(v),
            Self::Working(_) | Self::Gone => None,
        }
    }
}

impl<T: Send + 'static> Job<Result<T, String>> {
    /// Polls `what` is being done. A worker that ended without answering has failed.
    fn poll_doing(&mut self, what: &str) {
        self.poll_or(|| Err(format!("{what} stopped unexpectedly. Try again.")));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Runs,
    Results,
}

/// A project and its earlier runs.
type Opened = Result<(Project, Vec<Record>), String>;

/// A results file being looked at, and its comparison with another of the same plan.
struct Viewed {
    path: PathBuf,
    summary: Job<Result<Summary, String>>,
    /// What it is compared with: a name and the file.
    reference: Option<(String, PathBuf)>,
    comparison: Option<Job<Result<Comparison, String>>>,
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
    checks: HashMap<Key, Look<Answers>>,
    /// What one solver said of a plan that was ticked or was to be run.
    looks: HashMap<(Key, Solver), Look<Result<Assessment, String>>>,
    /// What stops plans that are not prepared.
    early: early::EarlyLooks,
    /// Unqualified features the user has allowed, by plan number, until the project is reopened.
    allowed: HashMap<String, OptIn>,
    solver: Solver,
    /// Whether HEC-RAS itself runs plans, in place of the engine.
    hec_ras: bool,
    /// Runs that wait for the engine to look at their plans.
    before: Option<before::Before>,
    /// The HEC-RAS version to run plans as. `None` is each plan's own, or the nearest to it.
    version: Option<Version>,
    /// Whether runs keep time steps that do not converge, as HEC-RAS does.
    follow_ras: bool,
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
    compared: HashMap<PathBuf, Job<Result<Comparison, String>>>,
    to_compare: VecDeque<plans::Pair>,
    agent: agent::Agent,
    make: make::Make,
    runs: Vec<Record>,
    viewed: Option<Viewed>,
    map: Map,
    map_job: Option<(PathBuf, Job<Result<Prepared, String>>)>,
    /// Gone when the map is to show something else: its reading is given up then.
    map_wanted: Arc<AtomicUsize>,
    /// A test answers in place of the reading of files, however fast that is.
    #[cfg(test)]
    hold_maps: bool,
    /// The coordinate system the user has entered: an EPSG code or the text of a projection file.
    crs: String,
    /// The projection file the user is choosing.
    projection: Option<Job<Option<Result<String, String>>>>,
    /// What the projection choice was asked for: the file being read and the text then typed.
    projection_stamp: Option<(Option<PathBuf>, String)>,
    /// A file the user is choosing, beside the window.
    pick: Option<(Pick, Job<Option<PathBuf>>)>,
    /// Whether Engine files was shown last frame, so closing it can drop its choice.
    engine_files_shown: bool,
    /// Why the saved choices could not be read, shown once.
    settings_notice: Option<String>,
    error: Option<String>,
    /// The part of `error` that a map which loads clears.
    map_error: Option<String>,
    confirm_close: bool,
    offer: Option<offer::Offer>,
    /// What was told to stop and has not ended yet.
    stopping: Vec<Stopping>,
    /// The window closes as soon as nothing is left in `stopping`.
    closing: bool,
}

/// Something that was told to stop. It is kept until it has ended, so that no frame waits for that and
/// nothing it started is left behind.
enum Stopping {
    Run(Box<engine::Running>),
    Work(ras_gui_core::native::Work),
    Server(ras_gui_core::mcp::Server),
}

impl Stopping {
    fn what(&self) -> String {
        match self {
            Self::Run(r) => format!("The run of plan {}", r.plan),
            Self::Work(_) => "HEC-RAS, and clearing away its copy of the project".into(),
            Self::Server(_) => "Agent access".into(),
        }
    }

    fn is_done(&self) -> bool {
        match self {
            Self::Run(r) => r.is_done(),
            Self::Work(w) => w.is_done(),
            Self::Server(s) => s.is_done(),
        }
    }
}

impl App {
    pub fn new(settings: Settings) -> Self {
        let settings_notice = settings.notice.clone();
        let mut map = Map::default();
        map.streets = !settings.no_street_map;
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
            looks: HashMap::new(),
            early: early::EarlyLooks::default(),
            allowed: HashMap::new(),
            solver: Solver::default(),
            hec_ras: false,
            before: None,
            version: None,
            follow_ras: false,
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
            map,
            map_job: None,
            map_wanted: Arc::default(),
            #[cfg(test)]
            hold_maps: false,
            crs: String::new(),
            projection: None,
            projection_stamp: None,
            pick: None,
            engine_files_shown: false,
            settings_notice,
            error: None,
            map_error: None,
            confirm_close: false,
            offer: None,
            stopping: Vec::new(),
            closing: false,
        }
    }

    /// Reads a project in the background: on a network folder that can take seconds.
    pub fn open_project(&mut self, path: &Path, ctx: &egui::Context) {
        // Opening a project another way drops a project choice that is still open.
        if matches!(self.pick, Some((Pick::Project, _))) {
            self.pick = None;
        }
        let file = path.to_path_buf();
        let job = Job::start(ctx, move || {
            let project = Project::open(&file)?;
            let runs = engine::history(&project.runs_dir());
            Ok((project, runs))
        });
        self.opening = Some((path.to_path_buf(), job));
        // Runs that were asked for belong to the project that is replaced.
        self.before = None;
    }

    fn opened(&mut self, path: &Path, result: Opened, ctx: &egui::Context) {
        match result {
            Ok((p, mut runs)) => {
                // Sibling projects share fast-unsteady-runs and can both have a p01.
                // Match the input name, not the parent directory (projects can move).
                runs.retain(|r| belongs_to(&p, r));
                let same = self.project.as_ref().is_some_and(|old| old.path == p.path);
                // One that cannot be read has nothing to show.
                let readable = |r: &PlanRow| r.error.is_none();
                let first = || p.plans.iter().position(readable);
                let current = p.plans.iter().position(|r| r.current && readable(r));
                let shown = self.plan().filter(|_| same).map(|r| r.number.clone());
                let shown = shown.and_then(|n| p.plans.iter().position(|r| r.number == n));
                self.selected = shown.or(current).or_else(first).unwrap_or(0);
                let runnable = p.plans.iter().filter(|r| self.can_tick(r));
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
                    self.make.all_the_same = false;
                }
                self.make.look_again_if_missing();
                self.settings.last_project = Some(p.path.clone());
                self.project = Some(p);
                self.fit_solver();
                self.checks.clear();
                self.looks.clear();
                self.forget_early();
                self.allowed.clear();
                self.agent.ask = None;
                self.before = None;
                self.viewed = None;
                self.error = None;
                self.map_error = None;
                if !same {
                    self.crs.clear();
                    self.projection = None;
                    self.projection_stamp = None;
                    let unit = self.project.as_ref().map(Project::length_unit);
                    self.error = self.map.forget(unit == Some("m")).err();
                }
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
        if self.change_plan(i) {
            self.map_selected(ctx);
        }
        self.check_selected(ctx);
    }

    /// Selects a plan without drawing it. Returns whether another one was selected.
    fn change_plan(&mut self, i: usize) -> bool {
        let other = i != self.selected;
        if other {
            self.selected = i;
            self.viewed = None;
            self.forget_map_error();
            self.fit_solver();
        }
        other
    }

    /// Takes back an error about an earlier map, which no longer holds.
    fn forget_map_error(&mut self) {
        let old = self.map_error.take();
        if old.is_some() && self.error == old {
            self.error = None;
        }
    }

    /// The selected plan's input file.
    fn input(&self) -> Option<PathBuf> {
        match &self.plan()?.input {
            Input::Ready { path, .. } => Some(path.clone()),
            Input::Missing { .. } => None,
        }
    }

    fn stop_server(&mut self, server: ras_gui_core::mcp::Server) {
        server.stop();
        self.stopping.push(Stopping::Server(server));
    }

    fn poll_stopping(&mut self, ctx: &egui::Context) {
        self.stopping.retain(|s| !s.is_done());
        if !self.stopping.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Stops everything, and then closes the window.
    fn stop_and_close(&mut self) {
        self.closing = true;
        self.stop_all();
        self.make.stop();
        let runs = std::mem::take(&mut self.running).into_iter();
        self.stopping
            .extend(runs.map(|a| Stopping::Run(Box::new(a.run))));
        let work = self.make.work.take();
        self.stopping.extend(work.map(Stopping::Work));
        if let Some(server) = self.agent.server.take() {
            self.stop_server(server);
        }
        // A look that nobody waits for any more ends its engine.
        self.checks.clear();
        self.looks.clear();
        self.before = None;
        self.forget_early();
    }

    /// Closes the window once everything has ended, or at the second click on its close button. What is
    /// still to be cleared away then is, without a window.
    fn close_when_stopped(&mut self, ctx: &egui::Context) {
        self.poll_stopping(ctx);
        if self.stopping.is_empty() || ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        self.poll_stopping(ctx);
        self.poll_projection(ctx);
        self.poll_pick(ctx);
        if let Some((_, job)) = &mut self.opening {
            job.poll_doing("Opening the project");
        }
        if let Some((path, Job::Ready(result))) =
            self.opening.take_if(|(_, j)| matches!(j, Job::Ready(_)))
        {
            self.opened(&path, result, ctx);
        }
        if let Some(job) = &mut self.about {
            let waited = job.ready().is_none();
            job.poll_doing("Asking the engine what it can do");
            if waited && job.ready().is_some() {
                if let Some(solver) = self.description().and_then(Description::default_solver) {
                    self.solver = solver;
                }
                self.fit_solver();
                self.check_selected(ctx);
                // The versions the engine knows were not known when the run was asked for.
                let plans = self.project.as_ref().map(|p| &p.plans);
                let row = self.agent.ask.as_ref().zip(plans);
                let row = row.and_then(|(a, plans)| plans.iter().find(|p| p.number == a.plan));
                let version = row.and_then(|p| self.version_for(p));
                if let Some(ask) = &mut self.agent.ask {
                    ask.key.version = version;
                }
                if let Some(key) = self.agent.ask.as_ref().map(|a| a.key.clone()) {
                    self.check(key, ctx);
                }
            }
        }
        for look in self.checks.values_mut() {
            let stopped = |s| (s, Err(checks::STOPPED.into()));
            look.job.poll_or(|| Solver::ALL.map(stopped).into());
        }
        if let Some(v) = &mut self.viewed {
            v.summary.poll_doing("Reading the results");
            if let Some(j) = &mut v.comparison {
                j.poll_doing("Comparing the results");
            }
        }
        if let Some((_, job)) = &mut self.map_job {
            job.poll_doing("Reading the file for the map");
        }
        if let Some((path, Job::Ready(result))) =
            self.map_job.take_if(|(_, j)| matches!(j, Job::Ready(_)))
        {
            let shown = result.and_then(|made| self.map.show(path.clone(), made));
            self.forget_map_error();
            if let Err(e) = &shown {
                self.error = Some(e.clone());
                self.map_error = Some(e.clone());
                // The map of the plan before this one would pass for this one's.
                let old = self.map.shown.clone();
                if old.is_some_and(|f| self.of_another_plan(&f)) {
                    let _ = self.map.clear();
                }
            }
            self.map_changed(&path, shown);
        }
        self.answer_agent(ctx);
        self.answer_map();
        self.poll_early(ctx);
        self.poll_before(ctx);
        self.look_at_ticked(ctx);
        self.poll_runs(ctx);
        self.poll_make(ctx);
    }

    pub fn logic(&mut self, ctx: &egui::Context, render: Option<RenderState>) {
        if self.closing {
            return self.close_when_stopped(ctx);
        }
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
        if self.closing {
            self.stopping_notice(&ctx);
        } else if self.confirm_close {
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
            self.layer_list(ui);
            return;
        }
        if self.layer_panel {
            egui::Panel::bottom("layers")
                .resizable(true)
                .default_size(height * 0.45)
                .min_size(90.0)
                .max_size((height - 150.0).max(90.0))
                .show(ui, |ui| self.layer_list(ui));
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
        if self.agent.ask.is_some() || self.confirm_close || self.closing || self.offer_is_shown() {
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
                    self.confirm_close = false;
                    self.stop_and_close();
                }
            });
        });
    }

    /// Says what the window waits for before it closes.
    fn stopping_notice(&self, ctx: &egui::Context) {
        egui::Modal::new(egui::Id::unique("stopping")).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.strong("Stopping…");
            });
            for s in &self.stopping {
                ui.label(s.what());
            }
            ui.small(
                "The window closes by itself when this has ended. Closing it again doesn't wait.",
            );
        });
    }

    /// Takes the answer of the projection chooser, every frame wherever the user is. It
    /// counts only for the results and the typed text it was asked with.
    fn poll_projection(&mut self, ctx: &egui::Context) {
        if let Some(job) = &mut self.projection
            && job.poll_gone()
        {
            self.projection = None;
            self.projection_stamp = None;
            self.error = Some("The file window could not be opened, so nothing was chosen.".into());
            return;
        }
        let Some(Job::Ready(answer)) = self.projection.take_if(|j| matches!(j, Job::Ready(_)))
        else {
            return;
        };
        let stamp = self.projection_stamp.take();
        let Some(answer) = answer else { return };
        let current = self
            .map_job
            .as_ref()
            .map(|(path, _)| path)
            .or(self.map.shown.as_ref())
            .cloned();
        let still = match &stamp {
            None => true,
            Some((file, text)) => *file == current && *text == self.crs,
        };
        if !still {
            return;
        }
        match answer {
            Ok(text) => {
                self.crs = text;
                self.load_map(current.unwrap_or_default(), ctx);
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Opens a file chooser beside the window, so the window keeps being drawn. Only one
    /// chooser of the program is open at a time.
    fn start_pick(&mut self, what: Pick, ctx: &egui::Context) {
        if self.pick.is_some() || self.projection.is_some() {
            return;
        }
        let last_dir = self
            .settings
            .last_project
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_owned));
        let job = Job::start(ctx, move || {
            let mut dialog = rfd::FileDialog::new();
            match what {
                Pick::Project => {
                    dialog = dialog.add_filter("HEC-RAS project", &["prj"]);
                    if let Some(dir) = &last_dir {
                        dialog = dialog.set_directory(dir);
                    }
                }
                Pick::Python => {
                    // Endings only: `python*.exe` would show no file at all.
                    dialog = dialog.add_filter("Programs", &["exe"]);
                }
                _ => {}
            }
            match what {
                Pick::MklDir => dialog.pick_folder(),
                _ => dialog.pick_file(),
            }
        });
        self.pick = Some((what, job));
    }

    /// Takes the answer of a finished chooser. It changes only what it was asked for, and
    /// only what its button could change now.
    fn poll_pick(&mut self, ctx: &egui::Context) {
        if let Some((_, job)) = &mut self.pick
            && job.poll_gone()
        {
            self.pick = None;
            self.error = Some("The file window could not be opened, so nothing was chosen.".into());
            return;
        }
        let Some((what, Job::Ready(path))) = self.pick.take_if(|(_, j)| matches!(j, Job::Ready(_)))
        else {
            return;
        };
        let Some(path) = path else { return };
        // A question on screen, or work that has started, keeps its say.
        let working = self.busy() || self.opening.is_some() || self.make.working();
        let blocked = working
            || self.offer_is_shown()
            || self.agent.ask.is_some()
            || self.confirm_close
            || self.before.is_some();
        let tell = || {
            Some(
                "That file was not taken, because other work is going. Choose it again \
                 when the work has finished."
                    .to_string(),
            )
        };
        match what {
            Pick::Project => {
                if blocked {
                    if working {
                        self.error = tell();
                    }
                    return;
                }
                self.open_project(&path, ctx);
            }
            Pick::Engine | Pick::MklDir | Pick::GpuPlugin | Pick::Python => {
                // The window it was asked from is gone: its choice goes with it.
                if !self.engine_files {
                    return;
                }
                if blocked {
                    if working {
                        self.error = tell();
                    }
                    return;
                }
                match what {
                    Pick::Engine => self.settings.engine = Some(path),
                    Pick::MklDir => self.settings.mkl_dir = Some(path),
                    Pick::GpuPlugin => self.settings.gpu_plugin = Some(path),
                    _ => self.settings.python = Some(path),
                }
                if what == Pick::Python {
                    self.make.look_again();
                }
                self.engine = find_engine(&self.settings);
                self.save_settings();
                self.about = None;
                self.before = None;
                self.checks.clear();
                self.looks.clear();
                self.forget_early();
                self.check_selected(ctx);
            }
        }
    }

    fn top(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.horizontal_wrapped(|ui| {
            // A run belongs to the open project.
            let idle = !self.busy() && !self.make.working() && self.opening.is_none();
            if ui
                .add_enabled(
                    idle && self.pick.is_none() && self.projection.is_none(),
                    egui::Button::new("Open project…"),
                )
                .clicked()
            {
                self.start_pick(Pick::Project, ctx);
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
            if ui.button("Engine files…").clicked() {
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
        let mut notice_dismissed = false;
        if let Some(notice) = self.settings_notice.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(warn(ui), &notice);
                notice_dismissed = ui.small_button("Dismiss").clicked();
            });
        }
        if notice_dismissed {
            self.settings_notice = None;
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
        let mut python_changed = false;
        let mut pick_wanted: Option<Pick> = None;
        let mut look_again = false;
        // What the search found for Python, before the window borrows the settings.
        let tools = if open { self.tools(ctx).cloned() } else { None };
        let python_found = tools.as_ref().and_then(|t| t.python.clone());
        let python_problem = tools.as_ref().and_then(|t| t.chosen_python_problem.clone());
        egui::Window::new("Engine files")
            .open(&mut open)
            .default_width(640.0)
            .show(ctx, |ui| {
                // A run in progress keeps the files it started with.
                let idle = !self.busy() && !self.make.working() && self.opening.is_none();
                let can_pick = idle && self.pick.is_none() && self.projection.is_none();
                let found = self.engine.as_ref().map(|e| e.exe.clone());
                let set = &mut self.settings;
                let (row_changed, row_pick) =
                    file_row(ui, can_pick, "Engine", &mut set.engine, found.as_deref());
                changed |= row_changed;
                if row_pick {
                    pick_wanted = Some(Pick::Engine);
                }
                ui.small("The fast-unsteady program.");
                let (row_changed, row_pick) =
                    file_row(ui, can_pick, "oneMKL folder", &mut set.mkl_dir, None);
                changed |= row_changed;
                if row_pick {
                    pick_wanted = Some(Pick::MklDir);
                }
                ui.small("Holds mkl_rt.3.dll. Needed by a oneMKL build unless PATH has it.");
                let (row_changed, row_pick) =
                    file_row(ui, can_pick, "CUDA plugin", &mut set.gpu_plugin, None);
                changed |= row_changed;
                if row_pick {
                    pick_wanted = Some(Pick::GpuPlugin);
                }
                ui.small(
                    "fast_unsteady_gpu_agmg, for the GPU solvers. Needed unless it is beside the \
                     engine.",
                );
                let (row_changed, row_pick) = file_row(
                    ui,
                    can_pick,
                    "Python",
                    &mut set.python,
                    python_found.as_deref(),
                );
                changed |= row_changed;
                python_changed |= row_changed;
                if row_pick {
                    pick_wanted = Some(Pick::Python);
                }
                ui.small("The Python with RAS Commander that runs HEC-RAS.");
                if let Some(problem) = &python_problem {
                    ui.colored_label(warn(ui), problem);
                }
                ui.separator();
                if ui
                    .add_enabled(can_pick, egui::Button::new("Look again"))
                    .clicked()
                {
                    look_again = true;
                }
                ui.small("Searches for the engine, HEC-RAS and Python again.");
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
        // Closing this window drops a choice that was asked from it.
        if self.engine_files_shown
            && !open
            && matches!(
                self.pick,
                Some((
                    Pick::Engine | Pick::MklDir | Pick::GpuPlugin | Pick::Python,
                    _
                ))
            )
        {
            self.pick = None;
        }
        self.engine_files_shown = open;
        if let Some(what) = pick_wanted {
            self.start_pick(what, ctx);
        }
        if look_again {
            self.engine = find_engine(&self.settings);
            self.make.look_again();
            self.about = None;
            self.before = None;
            self.checks.clear();
            self.looks.clear();
            self.forget_early();
            self.check_selected(ctx);
        }
        if changed {
            if python_changed {
                self.make.look_again();
            }
            self.engine = find_engine(&self.settings);
            self.save_settings();
            self.about = None;
            self.before = None;
            self.checks.clear();
            self.looks.clear();
            self.forget_early();
            self.check_selected(ctx);
        }
    }

    fn welcome(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.add_space(ui.available_height() * 0.22);
        ui.vertical_centered(|ui| {
            ui.heading(RichText::new("Open a HEC-RAS project").size(24.0));
            ui.label("Inspect its plans and run them with the fast-unsteady engine.");
            ui.add_space(12.0);
            if ui
                .add_enabled(
                    self.pick.is_none() && self.projection.is_none() && self.opening.is_none(),
                    primary("Choose a .prj file…"),
                )
                .clicked()
            {
                self.start_pick(Pick::Project, ctx);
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
/// Returns whether it changed here, and whether a chooser is wanted beside the window.
fn file_row(
    ui: &mut Ui,
    enabled: bool,
    name: &str,
    value: &mut Option<PathBuf>,
    found: Option<&Path>,
) -> (bool, bool) {
    let before = value.clone();
    let mut pick = false;
    ui.horizontal(|ui| {
        ui.strong(name);
        if ui
            .add_enabled(enabled, egui::Button::new("Choose…"))
            .clicked()
        {
            pick = true;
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
    (*value != before, pick)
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

#[cfg(test)]
mod early_tests;
#[cfg(test)]
mod looks_tests;
#[cfg(test)]
mod map_tests;
#[cfg(test)]
mod runs_tests;
#[cfg(test)]
mod tests;

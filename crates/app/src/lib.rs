//! The window: a project's plans on the left, the map, the selected plan and the map's layers on the
//! right, and runs and results below the map.

mod agent;
mod before;
mod checks;
mod copy;
mod early;
mod layer_panel;
mod layer_properties;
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
mod snapshot_picture;
#[cfg(test)]
mod snapshot_tests;
mod snapshots;
mod tables_panel;
mod tree;

use checks::{Answers, Key, Look};
use eframe::egui::{self, Color32, RichText, Ui};
use eframe::egui_wgpu::RenderState;
use map::{Map, Prepared};
use ras_gui_core::engine::{
    self, Assessment, Choice, Description, Engine, OptIn, Record, Request, Solver, Status, Version,
};
use ras_gui_core::project::{Input, InputKind, PlanRow, Project};
use ras_gui_core::results::{self, Comparison, Difference, Summary};
use ras_gui_core::stage::Stage;
use ras_gui_core::{layers, native};
use results_panel::belongs_to;
use settings::Settings;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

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

/// A button that stands out if it is the one that leads on.
fn button(label: &str, leads: bool) -> egui::Button<'static> {
    match leads {
        true => primary(label),
        false => egui::Button::new(label.to_owned()),
    }
}

/// How long the end of the program waits for a slow drive.
const SAVED_WITHIN: Duration = Duration::from_secs(2);
const COPYING: &str = "Wait for the copy to finish or stop it before opening another project.";
const OPENING: &str = "A project is already opening.";

/// The smallest heights of the map and of the panel below it, in points.
const MAP: f32 = 160.0;
const BELOW: f32 = 110.0;
/// The width between the panels at the sides in which the coordinate system takes two rows.
const BETWEEN: f32 = 330.0;

/// The height there is for other things than the map.
fn beside_map(ui: &Ui) -> f32 {
    let margin = egui::Frame::central_panel(ui.style()).total_margin();
    ui.available_height() - margin.sum().y - MAP
}

/// The notes above the map: one line of them in a small window, two in others. A screen reader has
/// all of it. Where that is not all, a button opens the whole list.
fn short(ui: &mut Ui, notes: &[String], color: Color32) {
    if notes.is_empty() {
        return;
    }
    let text = notes.join("\n");
    let text = match notes.len() {
        1 => text,
        n => format!("{n} notes: {text}"),
    };
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut job = egui::text::LayoutJob::simple(text, font, color, ui.available_width());
    let small = ui.ctx().content_rect().height() < 760.0;
    job.wrap.max_rows = if small { 1 } else { 2 };
    let label = egui::Label::new(job.clone()).wrap();
    if !ui.painter().layout_job(job).elided {
        ui.add(label);
        return;
    }
    ui.horizontal_top(|ui| {
        let button = ui.small_button("Show all");
        egui::Popup::menu(&button)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(460.0);
                all_of(ui, notes, color);
            });
        ui.add(label);
    });
}

/// The project and its folder, so that a copy and its original can be told apart in the taskbar.
fn window_title(project: &Project) -> String {
    let full = std::path::absolute(&project.path).unwrap_or_else(|_| project.path.clone());
    let title = project.title.trim();
    let folder = full.parent().unwrap_or(&full).display();
    format!("{title} — {folder} — RAS Commander Desktop")
}

fn folder_name(project: &Path) -> String {
    let folder = project.parent().unwrap_or(project);
    folder
        .file_name()
        .unwrap_or(folder.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Scrolls what `ui` is in with the keys for that.
fn scroll_keys(ui: &mut Ui, height: f32) {
    let step = ui.input(|i| {
        let by = |key, step| if i.key_pressed(key) { step } else { 0.0 };
        by(egui::Key::PageUp, 0.8 * height) - by(egui::Key::PageDown, 0.8 * height)
            + by(egui::Key::Home, 1.0e6)
            - by(egui::Key::End, 1.0e6)
    });
    if step != 0.0 {
        ui.scroll_with_delta_animation(egui::vec2(0.0, step), egui::style::ScrollAnimation::none());
    }
}

/// A list that can be longer than the window. Page Up, Page Down, Home and End go through it too.
fn all_of(ui: &mut Ui, notes: &[String], color: Color32) {
    let height = ui.ctx().content_rect().height() * 0.6;
    egui::ScrollArea::vertical()
        .max_height(height)
        .show(ui, |ui| {
            scroll_keys(ui, height);
            for note in notes {
                ui.add(egui::Label::new(RichText::new(note).color(color)).wrap());
            }
        });
}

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
        std::thread::spawn(move || ras_gui_core::tell(tx, work, || ctx.request_repaint()));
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
        self.poll_or(|| Err(format!("{what} stopped unexpectedly")));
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

/// Writes to the same file must finish in order, even when a drive is slow.
struct Writes<T> {
    queue: std::sync::mpsc::Sender<T>,
    errors: Receiver<String>,
}

impl<T: Send + 'static> Writes<T> {
    fn new(ctx: &egui::Context, write: impl Fn(T) -> Result<(), String> + Send + 'static) -> Self {
        let (queue, jobs) = channel();
        let (failed, errors) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let again = ctx.clone();
            let write = move || {
                for job in jobs {
                    if let Err(e) = write(job) {
                        let _ = failed.send(e);
                        ctx.request_repaint();
                    }
                }
            };
            // After a panic the window is to look too, and finds that nobody writes any more.
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(write)).is_err() {
                again.request_repaint();
            }
        });
        Self { queue, errors }
    }

    /// Takes nothing more. What it gives closes once everything is written.
    fn close(self) -> Receiver<String> {
        self.errors
    }

    fn error(writes: &mut Option<Self>) -> Option<String> {
        match writes.as_ref()?.errors.try_recv() {
            Ok(e) => Some(e),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                *writes = None;
                Some("Saving stopped unexpectedly.".into())
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
        }
    }
}

/// What was chosen last is still saved when the program ends, unless the drive takes too long.
impl Drop for App {
    fn drop(&mut self) {
        let end = Instant::now() + SAVED_WITHIN;
        self.agent.snapshots.flush(end);
        let waits = [
            self.saving.take().map(Writes::close),
            self.agent.writing.take().map(Writes::close),
        ];
        for errors in waits.into_iter().flatten() {
            let left = || end.saturating_duration_since(Instant::now());
            while errors.recv_timeout(left()).is_ok() {}
        }
    }
}

/// The text field that has the keyboard.
fn typing(ctx: &egui::Context) -> Option<egui::Id> {
    let focused = ctx.memory(|m| m.focused());
    focused.filter(|_| ctx.text_edit_focused())
}

#[derive(PartialEq)]
enum Notice {
    Settings,
    General,
    /// A project that could not be opened.
    Opening,
    /// The open project could not be read again.
    Rereading,
    Project,
    Map,
}

pub struct App {
    settings: Settings,
    saving: Option<Writes<Settings>>,
    engine: Option<Engine>,
    /// What the engine build can do.
    about: Option<Job<Result<Description, String>>>,
    engine_files: bool,
    /// Shared, so that what draws it can change the rest of the window.
    project: Option<Arc<Project>>,
    opening: Option<(PathBuf, Job<Opened>)>,
    /// When each wait started, including ones hidden behind a longer wait.
    waits: [Option<f64>; 6],
    /// The text field that had the keyboard at the end of the last frame.
    typing: Option<egui::Id>,
    selected: usize,
    /// The panels around the map. `below` is the one under it.
    plan_panel: bool,
    layer_panel: bool,
    /// Shown in place of the plan while it is open.
    tables: Option<tables_panel::Tables>,
    below: Option<Tab>,
    checks: HashMap<Key, Look<Answers>>,
    /// What one solver said of a plan that was ticked or was to be run.
    looks: HashMap<(Key, Solver), Look<Result<Assessment, String>>>,
    /// How often what the engine said was forgotten ([`Key::read`]).
    read: u64,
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
    copy: Option<copy::Dialog>,
    runs: Vec<Record>,
    settling: Option<Job<Vec<Record>>>,
    check_owners: Option<Instant>,
    settled_here: Vec<Record>,
    viewed: Option<Viewed>,
    map: Map,
    map_job: Option<(PathBuf, Job<Result<Prepared, String>>)>,
    /// Gone when the map is to show something else: its reading is given up then.
    map_wanted: Arc<()>,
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
    #[cfg(test)]
    pick_answer: Option<Receiver<Option<PathBuf>>>,
    /// Whether Engine files was shown last frame, so closing it can drop its choice.
    engine_files_shown: bool,
    notices: Vec<(Notice, String)>,
    /// The map still needs to explain a blank view after Dismiss.
    map_error: Option<String>,
    /// The layer whose Properties window is open, if any.
    properties: Option<layer_properties::Properties>,
    /// The file window being opened for a layer, and how that went.
    folder_job: Option<Job<Result<(), String>>>,
    confirm_close: bool,
    offer: Option<offer::Offer>,
    /// What was told to stop and has not ended yet.
    stopping: Vec<Stopping>,
    unfinished_copy: Option<String>,
    /// The window closes as soon as nothing is left in `stopping`.
    closing: bool,
}

/// Something that was told to stop. It is kept until it has ended, so that no frame waits for that and
/// nothing it started is left behind.
enum Stopping {
    Run(Box<engine::Running>),
    Work(native::Work),
    Copy(ras_gui_core::copy::Work),
    Server(ras_gui_core::mcp::Server),
}

impl Stopping {
    fn what(&self) -> String {
        match self {
            Self::Run(r) => format!("The run of plan {}", r.plan),
            Self::Work(w) => {
                let what = match w.task {
                    native::Task::Prepare => "Preparing the plans",
                    native::Task::Compute => "HEC-RAS",
                };
                format!("{what}, and clearing away the copy of the project")
            }
            Self::Copy(_) => "Making a copy".into(),
            Self::Server(_) => "Agent access".into(),
        }
    }

    fn is_done(&self) -> bool {
        match self {
            Self::Run(r) => r.is_done(),
            Self::Work(w) => w.is_done(),
            Self::Copy(w) => w.is_done(),
            Self::Server(s) => s.is_done(),
        }
    }
}

impl App {
    pub fn new(settings: Settings) -> Self {
        let notices = settings
            .notice
            .iter()
            .map(|s| (Notice::Settings, s.clone()))
            .collect();
        let mut map = Map::default();
        map.streets = settings.street_map;
        let log = settings.file.as_ref();
        let agent = agent::Agent::new(log.map(|f| f.with_file_name("agent-log.jsonl")));
        Self {
            engine: find_engine(&settings),
            settings,
            saving: None,
            about: None,
            engine_files: false,
            project: None,
            opening: None,
            waits: [None; 6],
            typing: None,
            selected: 0,
            plan_panel: true,
            layer_panel: true,
            tables: None,
            below: None,
            checks: HashMap::new(),
            looks: HashMap::new(),
            read: 0,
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
            copy: None,
            runs: Vec::new(),
            settling: None,
            check_owners: None,
            settled_here: Vec::new(),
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
            #[cfg(test)]
            pick_answer: None,
            engine_files_shown: false,
            notices,
            map_error: None,
            properties: None,
            folder_job: None,
            confirm_close: false,
            offer: None,
            stopping: Vec::new(),
            unfinished_copy: None,
            closing: false,
        }
    }

    /// Reads a project in the background: on a network folder that can take seconds.
    pub fn open_project(&mut self, path: &Path, ctx: &egui::Context) {
        if self.copying() {
            self.report(Notice::General, COPYING.into());
            return;
        }
        // Opening a project another way drops a project choice that is still open.
        if matches!(self.pick, Some((Pick::Project, _))) {
            self.pick = None;
        }
        let file = path.to_path_buf();
        let notes = self.settings.attempts();
        let job = Job::start(ctx, move || {
            let project = Project::open(&file)?;
            let runs = engine::reopen(&project.runs_dir(), &notes);
            Ok((project, runs))
        });
        self.agent.snapshots.opening(true);
        self.opening = Some((path.to_path_buf(), job));
        // Runs that were asked for belong to the project that is replaced.
        self.before = None;
    }

    fn opened(&mut self, path: &Path, result: Opened, ctx: &egui::Context) {
        self.agent.snapshots.opening(false);
        match result {
            Ok((p, mut runs)) => {
                if !self.copying() {
                    self.dismiss_copy();
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(window_title(&p)));
                // Sibling projects share fast-unsteady-runs and can both have a p01.
                // Match the input name, not the parent directory (projects can move).
                runs.retain(|r| belongs_to(&p, r));
                for row in runs
                    .iter_mut()
                    .filter(|r| r.unresolved() && !r.other_window)
                {
                    if let Some(saved) = self.settled_here.iter().find(|s| s.same_attempt(row)) {
                        *row = saved.clone();
                    }
                }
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
                self.agent
                    .snapshots
                    .open(&p, &runs, self.selected, self.settings.attempts(), ctx);
                self.runs = runs;
                self.watch_runs(ctx);
                if !same {
                    // Another project's plans have the same numbers.
                    self.make.failed.clear();
                    self.make.release = None;
                    self.make.all_the_same = false;
                }
                self.make.look_again_if_missing();
                self.settings.last_project = Some(p.path.clone());
                self.project = Some(Arc::new(p));
                self.fit_solver();
                self.forget_answers();
                self.allowed.clear();
                self.agent.ask = None;
                self.before = None;
                self.viewed = None;
                self.properties = None;
                self.folder_job = None;
                self.close_tables();
                self.forget_map_error();
                self.notices
                    .retain(|(kind, _)| !matches!(kind, Notice::Opening | Notice::Rereading));
                if !same {
                    self.notices.retain(|(kind, _)| *kind != Notice::Project);
                    self.crs.clear();
                    self.projection = None;
                    self.projection_stamp = None;
                    let unit = self.project.as_ref().map(|p| p.length_unit());
                    if let Err(e) = self.map.forget(unit == Some("m")) {
                        self.report(Notice::Project, e);
                    }
                }
                self.save_settings(ctx);
                self.compare_latest();
                self.check_selected(ctx);
                self.map_selected(ctx);
            }
            Err(e) => self.report(
                Notice::Opening,
                format!("Could not open {}: {e}", path.display()),
            ),
        }
    }

    fn watch_runs(&mut self, _ctx: &egui::Context) {
        #[cfg(windows)]
        for record in self.runs.extract_if(.., |r| r.status == Status::Running) {
            let wake = _ctx.clone();
            if !record.other_window {
                self.agent
                    .snapshots
                    .group([snapshots::record_key(&record)].into());
            }
            self.running.push(plans::Active {
                run: engine::Running::resume_observed(
                    record,
                    self.settings.attempts(),
                    move || wake.request_repaint(),
                    self.agent.snapshots.ended(),
                ),
                progress: None,
                log: VecDeque::new(),
            });
        }
        self.check_owners = self
            .runs
            .iter()
            .any(|r| r.other_window)
            .then(|| Instant::now() + Duration::from_secs(1));
    }

    fn save_settings(&mut self, ctx: &egui::Context) {
        if self.settings.file.is_none() && !self.settings.save_blocked {
            return;
        }
        let saves = self
            .saving
            .get_or_insert_with(|| Writes::new(ctx, |s: Settings| s.save()));
        if saves.queue.send(self.settings.clone()).is_err() {
            self.saving = None;
            self.report(Notice::General, "Your choices could not be saved.".into());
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
            self.agent.snapshots.select(i);
            self.viewed = None;
            self.close_tables();
            self.forget_map_error();
            self.fit_solver();
        }
        other
    }

    /// Takes back an error about an earlier map, which no longer holds.
    fn forget_map_error(&mut self) {
        self.map_error = None;
        self.notices.retain(|(kind, _)| *kind != Notice::Map);
    }

    fn report(&mut self, kind: Notice, text: String) {
        self.notices.retain(|(_, old)| *old != text);
        self.notices.insert(0, (kind, text));
    }

    fn error(&self) -> Option<&str> {
        self.notices.first().map(|(_, text)| text.as_str())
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
        self.stopping.retain_mut(|s| {
            if !s.is_done() {
                return true;
            }
            if let Stopping::Copy(w) = s
                && let Some(Err(reason)) = w.finished()
                && w.left_files()
            {
                self.unfinished_copy = Some(reason);
            }
            false
        });
        if !self.stopping.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Stops everything, and then closes the window.
    fn stop_and_close(&mut self, ctx: &egui::Context) {
        self.closing = true;
        self.stop_all();
        self.make.stop();
        self.dismiss_copy();
        let runs = std::mem::take(&mut self.running).into_iter();
        self.stopping.extend(runs.map(|a| {
            a.run.close();
            Stopping::Run(Box::new(a.run))
        }));
        let work = self.make.work.take();
        self.stopping.extend(work.map(Stopping::Work));
        if let Some(server) = self.agent.server.take() {
            self.stop_server(server);
        }
        self.forget_calls();
        // A look that nobody waits for any more ends its engine, and so does the reading of a map.
        self.checks.clear();
        self.looks.clear();
        self.before = None;
        self.forget_early();
        self.map_wanted = Arc::default();
        ctx.request_repaint();
    }

    /// Closes the window once everything has ended, or at the second click on its close button. What is
    /// still to be cleared away then is, without a window.
    fn close_when_stopped(&mut self, ctx: &egui::Context) {
        self.poll_stopping(ctx);
        if (self.stopping.is_empty() && self.unfinished_copy.is_none())
            || ctx.input(|i| i.viewport().close_requested())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        self.poll_stopping(ctx);
        while let Some(e) = Writes::error(&mut self.saving) {
            self.report(Notice::General, e);
        }
        if let Some(job) = &mut self.folder_job {
            job.poll_doing("Opening the folder");
        }
        if let Some(Job::Ready(result)) = self.folder_job.take_if(|j| matches!(j, Job::Ready(_)))
            && let Err(e) = result
        {
            self.report(Notice::General, e);
        }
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
        self.poll_checks();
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
            self.properties = None;
            let shown = result.and_then(|made| self.map.show(path.clone(), made));
            self.forget_map_error();
            if let Err(e) = &shown {
                self.report(Notice::Map, e.clone());
                self.map_error = Some(e.clone());
                // The map of the plan before this one would pass for this one's.
                let old = self.map.shown.clone();
                if old.is_some_and(|f| self.of_another_plan(&f)) {
                    let _ = self.map.clear();
                }
            }
            self.map_changed(&path, shown);
            self.mark_again(ctx);
        }
        self.poll_tables(ctx);
        self.answer_agent(ctx);
        self.answer_map(ctx);
        self.poll_early(ctx);
        self.poll_before(ctx);
        self.look_at_ticked(ctx);
        if let Some(job) = &mut self.settling {
            job.poll();
        }
        if let Some(result) = self.settling.take_if(|j| !matches!(j, Job::Working(_))) {
            match result {
                Job::Ready(records) => {
                    for record in records {
                        let Some(i) = self.runs.iter().position(|r| r.same_attempt(&record)) else {
                            continue;
                        };
                        if record.status == Status::Running {
                            if let Some(message) = &record.message {
                                self.report(Notice::Project, message.clone());
                            }
                        } else if !record.unresolved() && record.unsaved.is_some() {
                            self.settled_here.push(record.clone());
                        }
                        if record.status == Status::Written {
                            self.compare_with_native(&record);
                        }
                        self.agent.snapshots.settled(record.clone());
                        self.runs[i] = record;
                    }
                    self.watch_runs(ctx);
                }
                _ => self.report(
                    Notice::Project,
                    "The run could not be updated. Reload the project and try again.".into(),
                ),
            }
        }
        if let Some(at) = self.check_owners
            && self.settling.is_none()
            && self.opening.is_none()
        {
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let held: Vec<_> = self
                    .runs
                    .iter()
                    .filter(|r| r.other_window)
                    .cloned()
                    .collect();
                let notes = self.settings.attempts();
                self.settling = Some(Job::start(ctx, move || {
                    held.into_iter().map(|r| r.recheck(&notes)).collect()
                }));
            } else {
                ctx.request_repaint_after(left);
            }
        }
        self.poll_runs(ctx);
        self.poll_make(ctx);
        self.poll_copy(ctx);
    }

    pub fn logic(&mut self, ctx: &egui::Context, render: Option<RenderState>) {
        if self.closing {
            return self.close_when_stopped(ctx);
        }
        self.dropped(ctx);
        self.map.logic(ctx, render);
        self.poll(ctx);
        if !self.running.is_empty() || self.make.working() || self.copying() {
            // The elapsed time.
            ctx.request_repaint_after(Duration::from_millis(250));
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm_close = true;
            }
        } else {
            // What it asks about has ended by itself.
            self.confirm_close = false;
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.spacing_mut().button_padding = egui::vec2(9.0, 4.0);
        ui.spacing_mut().item_spacing = egui::vec2(9.0, 5.0);
        self.shortcuts(&ctx);
        egui::Panel::top("top").show(ui, |ui| self.top(ui, &ctx));
        self.agent_window(&ctx);
        self.engine_window(&ctx);
        self.properties_window(&ctx);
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
            self.typing = typing(&ctx);
            return;
        }
        // Every panel can be resized. The limits leave some of the map in view.
        let (width, height) = (ui.available_width(), ui.available_height());
        egui::Panel::left("project")
            .resizable(true)
            .default_size((width * 0.26).clamp(240.0, 350.0))
            .min_size(200.0)
            .max_size((width * 0.5).min(width - 200.0 - BETWEEN).max(200.0))
            .show(ui, |ui| self.plan_list(ui, &ctx));
        if self.plan_panel || self.layer_panel || self.tables.is_some() {
            egui::Panel::right("plan")
                .resizable(true)
                .default_size((width * 0.23).clamp(230.0, 320.0))
                .min_size(200.0)
                .max_size(
                    (width * 0.45)
                        .min(ui.available_width() - BETWEEN)
                        .max(200.0),
                )
                .show(ui, |ui| self.right_side(ui, height, &ctx));
        }
        let below = if self.below.is_some() { BELOW } else { 0.0 };
        let room = beside_map(ui) - below;
        egui::Panel::top("above the map")
            .show_separator_line(false)
            .show(ui, |ui| {
                // With everything at once in the smallest window, the last row is scrolled to.
                let margin = egui::Frame::side_top_panel(ui.style()).total_margin();
                let most = room - margin.sum().y;
                // Without the least height it would stay as low as the panel was before.
                egui::ScrollArea::vertical()
                    .min_scrolled_height(most)
                    .max_height(most)
                    .show(ui, |ui| self.above_map(ui, &ctx));
            });
        if let Some(tab) = self.below {
            self.below_map(ui, tab, height, &ctx);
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
        } else if self.copy.as_ref().is_some_and(|d| !d.hidden) {
            self.copy_window(&ctx);
        } else {
            self.offer_question(&ctx);
        }
        offer::hint(&ctx);
        self.typing = typing(&ctx);
    }

    /// The panel below the map, which leaves the map its height.
    fn below_map(&mut self, ui: &mut Ui, tab: Tab, height: f32, ctx: &egui::Context) {
        let most = beside_map(ui).min(height * 0.7).floor().max(BELOW);
        let id = ui.scope_id().with("below");
        let chosen = egui::PanelState::load(ctx, id);
        let panel = egui::Panel::bottom("below")
            .resizable(true)
            .default_size(height * 0.28)
            .min_size(BELOW)
            .max_size(most)
            .show(ui, |ui| {
                // Or the panel would shrink to what is in it, and forget the height the user chose.
                ui.take_available_height();
                match tab {
                    Tab::Runs => self.run_list(ui, ctx),
                    Tab::Results => self.results(ui, ctx),
                }
            });
        // A height there is no room for now is kept until there is.
        if let Some(chosen) = chosen
            && chosen.size().y > most
            && panel.response.rect.height() >= most - 1.0
        {
            ctx.data_mut(|d| d.insert_persisted(id, chosen));
        }
    }

    /// The selected plan or a place's tables, and the map's layers below.
    fn right_side(&mut self, ui: &mut Ui, height: f32, ctx: &egui::Context) {
        if !self.plan_panel && self.tables.is_none() {
            self.layer_list(ui);
            return;
        }
        if self.layer_panel {
            // A table needs more height than the plan.
            let (id, part) = match self.tables {
                Some(_) => ("layers below tables", 0.3),
                None => ("layers", 0.45),
            };
            egui::Panel::bottom(id)
                .resizable(true)
                .default_size(height * part)
                .min_size(90.0)
                // The plan's state and the button for it stay in view.
                .max_size((height - 260.0).max(90.0))
                .show(ui, |ui| self.layer_list(ui));
        }
        if self.tables.is_some() {
            self.tables_panel(ui, ctx);
        } else {
            self.plan_details(ui, ctx);
        }
    }

    fn plan_shown(&self) -> bool {
        self.plan_panel && self.tables.is_none()
    }

    /// Shows the plan, also where the tables are now, or closes it.
    fn toggle_plan(&mut self) {
        self.plan_panel = !self.plan_shown();
        self.close_tables();
    }

    /// The buttons that open and close the panels around the map.
    fn panel_buttons(&mut self, ui: &mut Ui) {
        let key = |ui: &Ui, key| {
            ui.ctx()
                .format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key))
        };
        let hint = key(ui, egui::Key::Num1);
        let plan = ui.selectable_label(self.plan_shown(), "Plan");
        if plan.on_hover_text(hint).clicked() {
            self.toggle_plan();
        }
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
        let hint = key(ui, egui::Key::Num5);
        let tables = ui.selectable_label(self.tables.is_some(), "Tables");
        if tables.on_hover_text(hint).clicked() {
            self.toggle_tables(ui.ctx());
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.closing {
            return;
        }
        let escape = || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        // egui has left the field at this press already. That is all it does, in a list too. A field
        // that went away with the last frame had the keys no more.
        let typing = self.typing;
        if typing.is_some_and(|id| ctx.memory(|m| m.had_focus_last_frame(id))) && escape() {
            return;
        }
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        if self.confirm_close || self.agent.ask.is_some() || self.question().is_some() {
            if !escape() {
                return;
            }
            if self.confirm_close {
                self.confirm_close = false;
            } else if self.agent.ask.is_some() {
                self.decline_run(ctx);
            } else {
                self.before = None;
            }
            return;
        }
        if self.copy.as_ref().is_some_and(|d| !d.hidden) {
            if escape() {
                self.escape_copy();
            }
            return;
        }
        if self.offer_is_shown() {
            if escape() {
                self.offer = None;
            }
            return;
        }
        if (self.properties.is_some() || self.engine_files || self.agent.shown) && escape() {
            // The map legend is another area at the same level as the windows.
            let properties = egui::Id::unique("Properties");
            let agent = egui::Id::unique("Agent access");
            let engine = egui::Id::unique("Engine files");
            let top = ctx.memory(|m| {
                m.layer_ids()
                    .map(|layer| layer.id)
                    .filter(|&id| {
                        (self.properties.is_some() && id == properties)
                            || (self.agent.shown && id == agent)
                            || (self.engine_files && id == engine)
                    })
                    .last()
            });
            // Escape can arrive before egui records a newly opened window.
            let top = top.unwrap_or_else(|| {
                if self.properties.is_some() {
                    properties
                } else if self.agent.shown {
                    agent
                } else {
                    engine
                }
            });
            if top == properties {
                self.properties = None;
            } else if top == agent {
                self.agent.shown = false;
            } else {
                self.engine_files = false;
            }
            return;
        }
        let pressed = |key| {
            let shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key);
            ctx.input_mut(|i| i.consume_shortcut(&shortcut))
        };
        if self.copying() && (pressed(egui::Key::O) || ctx.input(|i| i.key_pressed(egui::Key::F5)))
        {
            self.report(Notice::General, COPYING.into());
        }
        if self.can_open() {
            if pressed(egui::Key::O) {
                self.start_pick(Pick::Project, ctx);
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F5))
                && let Some(path) = self.project.as_ref().map(|p| p.path.clone())
            {
                self.open_project(&path, ctx);
            }
        }
        if self.project.is_none() {
            return;
        }
        if pressed(egui::Key::Num1) {
            self.toggle_plan();
        }
        if pressed(egui::Key::Num5) {
            self.toggle_tables(ctx);
        } else if self.map.popup_is_seen() && escape() {
            self.map.close_popup();
        } else if self.tables.is_some() && escape() {
            self.close_tables();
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
            ui.label(if self.copying() {
                "Closing the window stops the copy and any running plans."
            } else if self.make.working() {
                "HEC-RAS is still working on a plan. Closing the window stops it, and plans that run."
            } else {
                "Plans are still running. Closing the window stops them."
            });
            ui.horizontal(|ui| {
                if ui.button("Keep running").on_hover_text("Esc").clicked() {
                    self.confirm_close = false;
                }
                if ui.button("Stop them and close").clicked() {
                    self.confirm_close = false;
                    self.stop_and_close(ctx);
                }
            });
        });
    }

    /// Says what the window waits for before it closes.
    fn stopping_notice(&self, ctx: &egui::Context) {
        egui::Modal::new(egui::Id::unique("stopping")).show(ctx, |ui| {
            if let Some(note) = &self.unfinished_copy {
                ui.set_max_width(520.0);
                ui.label(note);
                if ui.button("Close").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                return;
            }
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
            self.report(
                Notice::Project,
                "The file window could not be opened, so nothing was chosen.".into(),
            );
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
            Err(e) => self.report(Notice::Project, e),
        }
    }

    /// Opens a file chooser beside the window, so the window keeps being drawn. Only one
    /// chooser of the program is open at a time.
    fn start_pick(&mut self, what: Pick, ctx: &egui::Context) {
        if self.pick.is_some() || self.projection.is_some() {
            return;
        }
        #[cfg(test)]
        if let Some(rx) = self.pick_answer.take() {
            self.pick = Some((what, Job::Working(rx)));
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
            self.report(
                Notice::General,
                "The file window could not be opened, so nothing was chosen.".into(),
            );
            return;
        }
        let Some((what, Job::Ready(path))) = self.pick.take_if(|(_, j)| matches!(j, Job::Ready(_)))
        else {
            return;
        };
        let Some(path) = path else { return };
        // A question on screen, or work that has started, keeps its say.
        let working = self.busy() || self.opening.is_some() || self.make.working();
        if self.copy.is_some() {
            self.report(
                Notice::General,
                if self.copying() {
                    COPYING
                } else {
                    "Finish choosing the copy first, then choose the file again."
                }
                .into(),
            );
            return;
        }
        let blocked = working
            || self.offer_is_shown()
            || self.agent.ask.is_some()
            || self.confirm_close
            || self.before.is_some();
        let tell = "That file was not taken, because other work is going. Choose it again \
                    when the work has finished.";
        match what {
            Pick::Project => {
                if blocked {
                    if working {
                        self.report(Notice::General, tell.into());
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
                        self.report(Notice::General, tell.into());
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
                self.save_settings(ctx);
                self.about = None;
                self.before = None;
                self.forget_answers();
                self.check_selected(ctx);
            }
        }
    }

    fn can_open(&self) -> bool {
        self.settling.is_none()
            && !self.copying()
            && !self.busy()
            && !self.make.working()
            && self.opening.is_none()
            && self.before.is_none()
            && self.pick.is_none()
            && self.projection.is_none()
    }

    fn open_button(&self, ui: &mut Ui, button: egui::Button<'_>) -> egui::Response {
        let response = ui.add_enabled(self.can_open(), button);
        if self.copying() {
            response.on_disabled_hover_text(COPYING)
        } else if self.opening.is_some() {
            response.on_disabled_hover_text(OPENING)
        } else {
            response
        }
    }

    fn top(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.horizontal_wrapped(|ui| {
            if self
                .open_button(ui, egui::Button::new("Open project…"))
                .on_hover_text("Ctrl+O")
                .clicked()
            {
                self.start_pick(Pick::Project, ctx);
            }
            let open = self.project.as_ref().map(|p| p.path.clone());
            if let Some(path) = open
                && self
                    .open_button(ui, egui::Button::new("Reload"))
                    .on_hover_text("F5")
                    .clicked()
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
            if ui
                .button("Engine files…")
                .on_hover_text("Esc to close")
                .clicked()
            {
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
                .on_hover_text("Let an AI agent on this computer use this window. Esc to close.")
                .clicked()
            {
                self.agent.shown = !self.agent.shown;
            }
            if self.project.is_some() {
                ui.separator();
                self.panel_buttons(ui);
            }
        });
        self.wait_line(ui);
        let mut dismissed = None;
        let mut show = |ui: &mut Ui, i: usize| {
            let (kind, text) = &self.notices[i];
            let color = if *kind == Notice::Settings {
                warn(ui)
            } else {
                bad(ui)
            };
            ui.push_id(text, |ui| {
                ui.horizontal(|ui| {
                    if ui.small_button("Dismiss").clicked() {
                        dismissed = Some(i);
                    }
                    ui.add(egui::Label::new(RichText::new(text).color(color)).truncate());
                });
            });
        };
        let n = self.notices.len();
        for i in 0..n.min(3) {
            show(ui, i);
        }
        if n > 3 {
            ui.menu_button(format!("{} more", n - 3), |ui| {
                ui.set_width(500.0);
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .show(ui, |ui| {
                        for i in 3..n {
                            show(ui, i);
                        }
                    });
            });
        }
        if let Some(i) = dismissed {
            self.notices.remove(i);
        }
    }

    fn wait_line(&mut self, ui: &mut Ui) {
        let checking = self.key().is_some_and(|key| {
            matches!(self.about, Some(Job::Working(_)))
                || self
                    .checks
                    .get(&key)
                    .is_some_and(|look| look.job.ready().is_none())
        }) || self.plan().is_some_and(|p| self.early_waits(p));
        let opening = self.opening.as_ref().map(|(path, _)| {
            let name = path.file_name().unwrap_or(path.as_os_str());
            format!("Opening {}…", name.to_string_lossy())
        });
        let reading = (self.map_job.is_some() || self.map.busy()).then_some("Reading map data…");
        if self.copy.as_ref().is_some_and(|d| d.hidden) {
            ui.label("Making a copy… Use Make a copy… to see progress or stop.");
        }
        let work = [
            opening.as_deref(),
            self.make
                .refresh
                .as_ref()
                .map(|_| "Reading the project again…"),
            matches!(self.offer, Some(Job::Working(_))).then_some("Searching the folder…"),
            checking.then_some("Checking the selected plan…"),
            reading,
            self.map.drawing().then_some("Drawing the map…"),
        ];
        let now = ui.input(|i| i.time);
        let mut visible = Vec::new();
        for (start, text) in self.waits.iter_mut().zip(work) {
            let Some(text) = text else {
                *start = None;
                continue;
            };
            let left = 0.3 - (now - *start.get_or_insert(now));
            if left > 0.0 {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64(left));
            } else {
                visible.push(text);
            }
        }
        ui.horizontal(|ui| {
            ui.set_height(18.0);
            if let Some((first, rest)) = visible.split_first() {
                let spin = ui.add(egui::Spinner::new().size(16.0));
                // The hover says it whole, with everything else.
                let label = egui::Label::new(*first).truncate();
                let label = ui.add(label.show_tooltip_when_elided(false));
                let line = spin.union(label);
                let path = self
                    .opening
                    .as_ref()
                    .filter(|_| Some(*first) == opening.as_deref());
                let layer = reading
                    .filter(|s| visible.contains(s))
                    .and_then(|_| self.map.reading());
                line.on_hover_ui(|ui| {
                    if let Some((path, _)) = path {
                        ui.label(path.display().to_string());
                    } else {
                        ui.label(*first);
                    }
                    for text in rest {
                        ui.label(*text);
                    }
                    if let Some(layer) = layer {
                        ui.label(layer);
                    }
                });
            }
        });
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
        let python_problem = tools.and_then(|t| {
            // The button below searches again here.
            let broken = t.broken.map(|_| format!("{}.", make::BROKEN));
            broken.or(t.chosen_python_problem)
        });
        egui::Window::new("Engine files")
            .id(egui::Id::unique("Engine files"))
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
            self.forget_answers();
            self.check_selected(ctx);
        }
        if changed {
            if python_changed {
                self.make.look_again();
            }
            self.engine = find_engine(&self.settings);
            self.save_settings(ctx);
            self.about = None;
            self.before = None;
            self.forget_answers();
            self.check_selected(ctx);
        }
    }

    fn welcome(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.add_space(ui.available_height() * 0.22);
        ui.vertical_centered(|ui| {
            ui.heading(RichText::new("Open a HEC-RAS project").size(24.0));
            ui.label("Inspect its plans and run them with the fast-unsteady engine.");
            ui.add_space(12.0);
            if self
                .open_button(ui, primary("Choose a .prj file…"))
                .on_hover_text("Ctrl+O")
                .clicked()
            {
                self.start_pick(Pick::Project, ctx);
            }
            ui.label("or drop its folder or .prj file here");
            let last = self.settings.last_project.clone();
            if let Some(last) = last {
                ui.add_space(6.0);
                let reopen = egui::Button::new(format!("Reopen {}", last.display()));
                if self.open_button(ui, reopen).clicked() {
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
mod small_window_tests;
#[cfg(test)]
mod tables_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod waits_tests;

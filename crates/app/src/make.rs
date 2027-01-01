//! Has the files a plan lacks made, or a plan computed in HEC-RAS.

use super::choices::Chosen;
use super::look::{self, Tone};
use super::plans::{HEC_RAS, ITSELF};
use super::{App, Input, Job};
use eframe::egui::{self, Ui};
use ras_gui_core::engine::Version;
use ras_gui_core::native::{
    self, CHANGED, Doing, NativeRun, Order, Said, Task, Texts, Tools, Work,
};
use ras_gui_core::progress::Standing;
use ras_gui_core::project::{PlanRow, Project};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What is asked to be made, and how that went.
#[derive(Default)]
pub(super) struct Make {
    pub tools: Option<Job<Tools>>,
    pub work: Option<Work>,
    /// The plans that `work` began with, also those that have ended since.
    plans: Vec<String>,
    /// The number of the job that was last begun for a plan, by plan number.
    pub jobs: HashMap<String, String>,
    /// What is being done in it, and for which plan.
    pub doing: Doing,
    orders: VecDeque<Order>,
    pub(super) failed_step: HashMap<String, Task>,
    snapshots: super::snapshots::Service,
    /// Why a plan's files could not be made, by plan number.
    pub failed: HashMap<String, String>,
    /// The same for plans that have files, which another HEC-RAS version was to make again.
    pub stopped: HashMap<String, String>,
    /// Plans with which nothing was begun, because the model had changed since the person was asked.
    pub changed: HashSet<String>,
    /// The installed HEC-RAS chosen to run plans. `None` is the one each plan was authored in, or the
    /// nearest to it.
    pub release: Option<String>,
    pub refresh: Option<Job<Read>>,
    /// Whether more was made since the project began to be read again.
    pub more: bool,
    /// When to look whether the window that has a run is still there.
    others: Option<Instant>,
    /// A run of which a person says that it isn't running any more.
    pub settling: Option<Job<NativeRun>>,
    /// The ones that could not be saved so.
    settled_here: Vec<NativeRun>,
}

/// A project, and a job of HEC-RAS in it that goes on although its window is gone.
type Read = Result<(Project, Option<native::Job>), String>;

/// Reads a project. What HEC-RAS left behind in it is brought to its end before. A window that is `busy`
/// with HEC-RAS doesn't look after what goes on. Files that could not be kept before are tried `again`
/// when a person opens or reloads the project.
pub(super) fn read(file: &Path, notes: &Path, busy: bool, again: bool) -> Read {
    let left = native::recover(file, notes, again).filter(|_| !busy);
    let project = Project::open_with_notes(file, notes)?;
    Ok((project, left))
}

/// The search that found nothing because it broke down.
pub(super) const BROKEN: &str = "The search for HEC-RAS and Python stopped unexpectedly";

/// Stands for a release where not all plans have the same.
const EACH: &str = "Each plan's version";

/// The installed HEC-RAS that runs these plans, when it is the same for all of them.
fn common(tools: &Tools, plans: &[&PlanRow]) -> Option<String> {
    let mut own = plans.iter().filter_map(|p| tools.nearest(&p.authored_in));
    let first = &own.next()?.name;
    own.all(|r| r.name == *first).then(|| first.clone())
}

/// Which plans each installed HEC-RAS runs, where not all have the same.
fn by_version(tools: &Tools, plans: &[&PlanRow]) -> String {
    let mut all: Vec<_> = tools.releases.iter().map(|r| (r, Vec::new())).collect();
    for p in plans {
        let own = tools.nearest(&p.authored_in);
        let own = all.iter_mut().find(|(r, _)| Some(*r) == own);
        own.into_iter().for_each(|(_, l)| l.push(p.number.as_str()));
    }
    all.retain(|(_, plans)| !plans.is_empty());
    let lines = all.iter();
    let lines = lines.map(|(r, plans)| format!("\n{}: {}", r.name, plans.join(", ")));
    EACH.to_owned() + &lines.collect::<String>()
}

impl Make {
    pub(super) fn problem_for(&self, plan: &str) -> Option<&String> {
        self.failed.get(plan).or_else(|| self.stopped.get(plan))
    }

    fn clear_problem(&mut self, plan: &str) {
        self.failed_step.remove(plan);
        self.failed.remove(plan);
        self.stopped.remove(plan);
    }

    /// The version the user chose, once a search does not find it any more.
    fn gone(&self, tools: &Tools) -> Option<&str> {
        let chosen = self.release.as_deref()?;
        let mut releases = tools.releases.iter();
        (!releases.any(|r| r.name == chosen)).then_some(chosen)
    }

    /// The same, as the lists show it.
    fn not_found(&self, tools: &Tools) -> Option<String> {
        self.gone(tools).map(|gone| format!("{gone}, not found"))
    }

    /// The installed HEC-RAS that runs these plans, when it is the same for all of them.
    fn release_of(&self, tools: &Tools, plans: &[&PlanRow]) -> Option<String> {
        self.release.clone().or_else(|| common(tools, plans))
    }

    /// What HEC-RAS or the pre-compute program is doing, while one of them works.
    pub fn now(&self) -> Option<String> {
        self.work.as_ref().map(|_| self.doing.text())
    }

    /// The stage of this plan while it is worked on.
    pub fn standing(&self, plan: &str) -> Option<Standing> {
        let at_it = self.doing.plan.as_deref() == Some(plan);
        let now = self.doing.standing().filter(|_| at_it);
        now.filter(|_| self.stage(plan) == Some(true))
    }

    pub fn computing_with(&self, n: &str) -> Option<&str> {
        if let Some(w) = self
            .work
            .as_ref()
            .filter(|w| w.task == Task::Compute && w.left.iter().any(|p| p == n))
        {
            return Some(&w.release);
        }
        let order = self.orders.iter().find(|o| {
            o.task == Task::Compute
                && o.plans
                    .iter()
                    .any(|p| p.extension().is_some_and(|s| s.eq_ignore_ascii_case(n)))
        })?;
        Some(&order.hec_ras.as_ref().ok()?.release.name)
    }
    pub fn working(&self) -> bool {
        self.work.is_some() || self.refresh.is_some() || self.more
    }

    /// Whether HEC-RAS computes plans, or will.
    pub fn computes(&self) -> bool {
        let now = self.work.as_ref().map(|w| w.task);
        let mut all = now.into_iter().chain(self.orders.iter().map(|o| o.task));
        all.any(|task| task == Task::Compute)
    }

    /// Whether a plan is being made (`true`) or waits for that.
    pub fn stage(&self, plan: &str) -> Option<bool> {
        self.stage_of(None, |n| n.eq_ignore_ascii_case(plan))
            .map(|(_, now)| now)
    }

    pub fn stage_of(
        &self,
        task: Option<Task>,
        same: impl Fn(&str) -> bool,
    ) -> Option<(&str, bool)> {
        let fits = |t| task.is_none_or(|wanted| wanted == t);
        if let Some(w) = self.work.as_ref().filter(|w| fits(w.task))
            && let Some(n) = w.left.iter().find(|n| same(n))
        {
            let now = self.doing.plan.as_ref().or_else(|| w.left.first());
            return Some((n, now == Some(n)));
        }
        let mut plans = self
            .orders
            .iter()
            .filter(|o| fits(o.task))
            .flat_map(|o| &o.plans)
            .filter_map(|p| p.extension()?.to_str());
        plans.find(|n| same(n)).map(|n| (n, false))
    }

    /// Whether a plan is not in work any more, and the project has been read since.
    pub fn over(&self, plan: &str) -> bool {
        self.refresh.is_none() && !self.more && self.stage(plan).is_none()
    }

    /// Has the engine, HEC-RAS and Python looked for again, also when nothing was missing.
    pub fn look_again(&mut self) {
        self.tools = None;
    }

    /// Has HEC-RAS and Python looked for again when something was missing, as when a project
    /// is opened.
    pub fn look_again_if_missing(&mut self) {
        let lacks = |t: &Tools| t.problem(Task::Compute).is_some();
        self.tools.take_if(|t| t.ready().is_some_and(lacks));
    }

    /// How the work goes, above the list of plans and under Runs.
    pub fn how_far(&self, ui: &mut Ui) {
        let Some(work) = &self.work else { return };
        if work.stop_denied() {
            let denied = "Windows did not allow it to stop. It is still running.";
            look::says(ui, Tone::Warn, denied);
        }
        match self.doing.standing() {
            Some(now) => {
                ui.scope(|ui| {
                    // The time would stand far from the stage in a wide window.
                    ui.set_max_width(ui.available_width().min(420.0));
                    look::standing(ui, &now, 0.);
                });
            }
            None => {
                ui.small(self.doing.text());
            }
        }
        let waiting: usize = self.orders.iter().map(|o| o.plans.len()).sum();
        let left = work.left.len() + waiting;
        if left > 1 {
            ui.small(format!("{left} plans left"));
        }
    }

    fn begin(&mut self, work: Work, doing: Doing) {
        self.doing = doing;
        self.plans.clone_from(&work.left);
        let job = |p: &String| (p.clone(), work.number().to_owned());
        self.jobs.extend(self.plans.iter().map(job));
        self.work = Some(work);
    }

    /// Ends the work, and HEC-RAS with it. Returns the plans that it was ordered for.
    pub fn stop(&mut self) -> Vec<String> {
        let mut stopped = Vec::new();
        for order in self.orders.drain(..) {
            for n in order.plans.iter().filter_map(|p| p.extension()) {
                let n = n.to_string_lossy().to_lowercase();
                if order.task == Task::Compute {
                    let key = super::snapshots::native_key(&n);
                    self.snapshots.stopped(key);
                }
                stopped.push(n);
            }
        }
        if let Some(w) = &self.work {
            w.cancel();
            stopped.extend(self.plans.iter().cloned());
        }
        stopped
    }
}

/// What the work is called where no plan is named.
pub(super) fn work_name(task: Task) -> &'static str {
    match task {
        Task::Geometry => "Geometry preprocessor",
        Task::Prepare => "Pre-compute",
        Task::Compute => "HEC-RAS is working",
    }
}

pub(super) fn lacks_files(p: &PlanRow) -> bool {
    p.error.is_none() && p.flow_kind == "unsteady" && matches!(p.input, Input::Missing { .. })
}

impl App {
    pub(super) fn tools(&mut self, ctx: &egui::Context) -> Option<&Tools> {
        let chosen = self.settings.python.clone();
        let tools = &mut self.make.tools;
        let job = tools
            .get_or_insert_with(|| Job::start(ctx, move || Tools::find_with(chosen.as_deref())));
        job.poll_or(|| Tools {
            broken: Some(format!("{BROKEN}. Press F5 to search again")),
            ..Tools::default()
        });
        job.ready()
    }

    /// Has HEC-RAS compute plans, one after the other.
    pub(super) fn run_in_hec_ras(&mut self, plans: &[usize], ctx: &egui::Context) {
        let project = self.project.clone();
        let all = project.iter().flat_map(|p| p.plans.iter().enumerate());
        let chosen = all.filter(|(i, _)| plans.contains(i)).map(|(_, p)| p);
        self.enqueue([], &chosen.collect::<Vec<_>>(), &Texts::default(), ctx);
    }

    /// The HEC-RAS that computes these plans, by name, and why it cannot.
    pub(super) fn native_name(
        &mut self,
        plans: &[&PlanRow],
        ctx: &egui::Context,
    ) -> (String, Option<String>) {
        self.tools(ctx);
        let problem = self.native_problem();
        let Some(tools) = self.make.tools.as_ref().and_then(Job::ready) else {
            return (HEC_RAS.into(), problem);
        };
        let own = plans.iter().map(|p| self.make.release_of(tools, &[p]));
        let mut own: Vec<String> = match self.make.not_found(tools) {
            Some(gone) => vec![gone],
            None => own.flatten().collect(),
        };
        own.sort();
        own.dedup();
        let name = format!("{HEC_RAS} {}", own.join(", "));
        (name.trim_end().into(), problem)
    }

    /// The HEC-RAS versions that can prepare files here and that the engine has rules for,
    /// the one chosen to solve as first. `installed` leaves out those that only the pre-compute program
    /// may do.
    pub(super) fn preprocesses(&mut self, installed: bool, ctx: &egui::Context) -> Vec<Version> {
        let tools = self.tools(ctx).cloned().unwrap_or_default();
        if tools.problem(Task::Prepare).is_some() {
            return Vec::new();
        }
        let rust = tools.precompute.is_some() && !installed;
        let here = |v: &Version| (rust && *v == Version::V70) || tools.has(v.release());
        let known = self.description().map(|d| &d.versions);
        let known = |v: &Version| known.is_some_and(|k| k.contains(v));
        let mut all = vec![Version::V70, Version::V66];
        all.retain(|v| here(v) && known(v));
        all.sort_by_key(|v| Some(*v) != self.version);
        all
    }

    /// Why HEC-RAS cannot run plans now. Another version than the one the user chose never does.
    pub(super) fn native_problem(&self) -> Option<String> {
        let Some(tools) = self.make.tools.as_ref().and_then(Job::ready) else {
            return Some("Looking for HEC-RAS".into());
        };
        let gone = |v| format!("HEC-RAS {v} is not found any more. Choose another version");
        let problem = tools.problem(Task::Compute);
        problem.or_else(|| self.make.gone(tools).map(gone))
    }

    /// Whether HEC-RAS can run plans, in a few words, and what to know about it. A version is named
    /// only when everything that can be started now runs as that one.
    pub(super) fn hec_ras_state(&self) -> (Tone, String, String) {
        let Some(tools) = self.make.tools.as_ref().and_then(Job::ready) else {
            return (Tone::Idle, HEC_RAS.into(), "Looking for HEC-RAS".into());
        };
        if let Some(why) = self.native_problem() {
            return (Tone::Bad, "HEC-RAS not ready".into(), why);
        }
        let plans = self.startable();
        match self.make.release_of(tools, &plans) {
            Some(release) => (Tone::Good, format!("{HEC_RAS} {release}"), ITSELF.into()),
            None => (Tone::Good, HEC_RAS.into(), by_version(tools, &plans)),
        }
    }

    /// The installed HEC-RAS that runs the plans.
    pub(super) fn release_choice(&mut self, ui: &mut Ui, ctx: &egui::Context, plans: &[&PlanRow]) {
        let Some(tools) = self.tools(ctx).cloned() else {
            return;
        };
        self.release_list(ui, ctx, plans, &tools, common(&tools, plans));
    }
    pub(super) fn release_list(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        plans: &[&PlanRow],
        tools: &Tools,
        common: Option<String>,
    ) {
        let shown = self.make.release.clone().or(common.clone());
        let shown = self.make.not_found(tools).or(shown);
        let shown = shown.unwrap_or(EACH.into());
        // The one it was authored in may not be installed.
        let authored = plans.iter().map(|p| p.authored_in.as_str());
        let absent = authored
            .filter(|a| !a.is_empty())
            .find(|a| !tools.releases.iter().any(|r| r.name == **a));
        let hint = match absent {
            Some(a) => format!(
                "The installed HEC-RAS that runs the plans. {a}, which a plan was authored in, is not \
                 installed here."
            ),
            None => "The installed HEC-RAS that runs the plans".into(),
        };
        let hint = match shown == EACH {
            true => format!("{hint}\n{}", by_version(tools, plans)),
            false => hint,
        };
        egui::ComboBox::from_id_salt("HEC-RAS release")
            .width(70.0)
            .selected_text(&shown)
            .show_ui(ui, |ui| {
                if common.is_none() || self.make.release.is_some() {
                    let on = self.make.release.is_none();
                    if look::choice(ui, on, EACH).clicked() {
                        self.choose(Chosen::Release(None), ctx);
                    }
                }
                for r in tools.releases.iter().rev() {
                    if look::choice(ui, r.name == shown, &r.name).clicked() {
                        self.choose(Chosen::Release(Some(r.name.clone())), ctx);
                    }
                }
            })
            .response
            .accessible_name("HEC-RAS version")
            .on_hover_text(hint);
    }

    /// What is being made.
    pub(super) fn make_bar(&mut self, ui: &mut Ui) {
        let Some(work) = &self.make.work else {
            return;
        };
        let seconds = work.started.elapsed().as_secs();
        let what = work_name(work.task);
        let stop = match work.task {
            Task::Prepare => "Stop Pre-compute",
            Task::Geometry | Task::Compute => "Stop HEC-RAS",
        };
        look::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.strong(what);
                let time = ui.label(format!("{}:{:02}", seconds / 60, seconds % 60));
                // A screen reader would have something new to say every second.
                look::read_as(&time, &format!("{} min", seconds / 60));
                if ui.button(stop).clicked() {
                    self.stop_hec_ras();
                }
            });
            // Under Runs the plan stands above it.
            let doing = &self.make.doing;
            if let (Some(_), Some(plan)) = (doing.standing(), &doing.plan) {
                ui.small(format!("{}, {plan}", doing.who));
            }
            self.make.how_far(ui);
        });
    }

    /// Compute here always means HEC-RAS, including a fallback in the question.
    pub(super) fn runner(
        &self,
        p: &PlanRow,
        task: Task,
        version: Option<Version>,
    ) -> (Result<native::HecRas, String>, Option<String>) {
        let engine = !self.hec_ras && task != Task::Compute;
        let target =
            version.or_else(|| engine.then(|| self.version_for(p).unwrap_or_else(|| p.nearest())));
        let named = target.map(|v| v.release().to_owned());
        let run = || {
            let tools = self
                .make
                .tools
                .as_ref()
                .and_then(Job::ready)
                .ok_or("Looking for HEC-RAS")?;
            if let Some(v) = version {
                return tools.exactly(v.release());
            }
            if let Some(v) = target {
                return tools.hec_ras(v.release());
            }
            if let Some(why) = self.native_problem() {
                return Err(why);
            }
            tools.hec_ras(self.make.release.as_deref().unwrap_or(&p.authored_in))
        };
        (run(), named)
    }

    /// Ends the work of HEC-RAS, and what was to follow it. What follows an earlier order stays.
    pub(super) fn stop_hec_ras(&mut self) {
        self.batch = None;
        let stopped = self.make.stop();
        self.later.retain(|b| !b.is_about(&stopped));
    }

    /// Has HEC-RAS prepare or compute plans, as `version` and no other, or else as the one that goes
    /// with each. `texts` are what the person was asked about, if at all.
    pub(super) fn order(
        &mut self,
        plans: &[&PlanRow],
        task: Task,
        version: Option<Version>,
        texts: &Texts,
        ctx: &egui::Context,
    ) {
        let Some(project) = &self.project else { return };
        let (path, runs_dir) = (project.path.clone(), project.runs_dir());
        let notes = self.settings.attempts();
        let Some(tools) = self.tools(ctx).cloned() else {
            return;
        };
        let mut orders: Vec<Order> = Vec::new();
        for plan in plans {
            let (hec_ras, named) = self.runner(plan, task, version);
            self.make.clear_problem(&plan.number);
            self.make.changed.remove(&plan.number);
            self.make.jobs.remove(&plan.number);
            match orders
                .iter_mut()
                .find(|o| o.hec_ras == hec_ras && o.named == named)
            {
                Some(o) => o.plans.push(plan.path.clone()),
                None => orders.push(Order {
                    project: path.clone(),
                    runs_dir: runs_dir.clone(),
                    notes: notes.clone(),
                    plans: vec![plan.path.clone()],
                    task,
                    hec_ras,
                    precompute: tools
                        .precompute
                        .clone()
                        .filter(|_| self.rust_first(plan, task, version)),
                    named,
                    texts: texts.clone(),
                }),
            }
        }
        if task == Task::Compute {
            self.make.snapshots = self.agent.snapshots.clone();
        }
        self.agent.remember_steps(plans, task);
        self.make.orders.extend(orders);
        self.next_order(ctx);
    }

    fn next_order(&mut self, ctx: &egui::Context) {
        if self.make.work.is_none()
            && let Some(order) = self.make.orders.pop_front()
        {
            let work = self.agent.snapshots.native(order, ctx);
            self.make.begin(work, Doing::plain("Starting"));
        }
    }

    pub(super) fn poll_make(&mut self, ctx: &egui::Context) {
        let ready = |p: &PlanRow| matches!(p.input, Input::Ready { .. });
        if let Some(work) = &mut self.make.work {
            let plans = self.project.iter().flat_map(|p| &p.plans);
            let again = plans.filter(|p| work.task != Task::Compute && ready(p));
            let again: Vec<&str> = again.map(|p| p.number.as_str()).collect();
            let (failed, stopped) = (&mut self.make.failed, &mut self.make.stopped);
            let task = work.task;
            let mut fail = |plan: String, why: String| {
                self.make.failed_step.insert(plan.clone(), task);
                match again.contains(&plan.as_str()) {
                    true => stopped.insert(plan, why),
                    false => failed.insert(plan, why),
                }
            };
            // Asked first, so nothing said before the end is missed.
            let end = work.finished();
            // Something new can be there even if it failed or was stopped, such as the run in the list.
            let mut made = end.is_some();
            for said in work.news() {
                match said {
                    Said::Doing(doing) => self.make.doing = doing,
                    Said::Ended(plan, why) => {
                        made = true;
                        // Those after one whose files can't be kept yet end too, without having begun.
                        let doing = &mut self.make.doing;
                        if doing.plan.as_ref().is_none_or(|p| *p == plan) {
                            let last = work.left.is_empty();
                            *doing = Doing::plain(if last { "Clearing up" } else { "Starting" });
                        }
                        if let Some(why) = why {
                            fail(plan, why);
                        }
                    }
                }
            }
            if let Some(end) = end {
                if let Err(e) = end {
                    for plan in std::mem::take(&mut work.left) {
                        if e == CHANGED {
                            // A changed plan in an existing question is reconsidered there.
                            if !self.later.iter().any(|b| b.contains(&plan)) {
                                fail(plan.clone(), e.clone());
                            }
                            self.make.changed.insert(plan);
                        } else {
                            fail(plan, e.clone());
                        }
                    }
                }
                self.make.work = None;
                self.next_order(ctx);
            }
            self.make.more |= made;
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if let Some(job) = &mut self.make.settling {
            job.poll();
        }
        if let Some(job) = self
            .make
            .settling
            .take_if(|j| !matches!(j, Job::Working(_)))
        {
            match job {
                Job::Ready(run) => match run.unsaved.clone() {
                    // Without its folder it has no row that could say so.
                    Some(why) if run.waits => {
                        self.report(super::Notice::Project, format!("{}: {why}", run.plan))
                    }
                    Some(_) => self.make.settled_here.push(run),
                    None => {}
                },
                _ => self.report(super::Notice::Project, super::NOT_UPDATED.into()),
            }
            self.make.more = true;
        }
        self.look_at_others(ctx);
        // One at a time: reading a large project takes longer than some plans.
        if self.make.refresh.is_none()
            && std::mem::take(&mut self.make.more)
            && let Some(p) = &self.project
        {
            let path = p.path.clone();
            let notes = self.settings.attempts();
            let busy = self.make.work.is_some();
            // Whoever has a run is looked for again once the project could be read.
            self.make.others = None;
            self.make.refresh = Some(Job::start(ctx, move || read(&path, &notes, busy, false)));
        }
        if let Some(job) = &mut self.make.refresh {
            job.poll_doing("Reading the project again");
        }
        let done = self.make.refresh.take_if(|j| matches!(j, Job::Ready(_)));
        match done {
            Some(Job::Ready(Ok((project, left)))) => self.refreshed(project, left, ctx),
            Some(Job::Ready(Err(e))) => {
                // Nobody can be asked about what cannot be read.
                self.before.take_if(|b| b.waits_for_project());
                self.report(
                    super::Notice::Rereading,
                    format!("The project could not be read again: {e}. Press F5 to try once more."),
                );
            }
            _ => {}
        }
        self.finish_steps();
    }

    /// Goes on with a job whose window is gone, and sees to the runs of a project that was just read.
    pub(super) fn look_after(
        &mut self,
        project: &mut Project,
        left: Option<native::Job>,
        ctx: &egui::Context,
    ) {
        if self.make.work.is_none()
            && let Some(job) = left
        {
            // From the first look on, and not only when it says something new.
            let doing = job.doing().clone();
            let notes = self.settings.attempts();
            let work = self.agent.snapshots.resume(job, project, notes, ctx);
            self.make.begin(work, doing);
        }
        let runs = &mut project.hec_ras_runs;
        // Those that go on in this window are above the list of plans.
        let own = |r: &NativeRun| self.make.work.as_ref().is_some_and(|w| r.is_of(w.number()));
        runs.retain(|r| !r.unresolved() || !own(r));
        for run in runs.iter_mut().filter(|r| r.unresolved()) {
            let mut settled = self.make.settled_here.iter();
            if let Some(known) = settled.find(|s| s.same_attempt(run)) {
                *run = known.clone();
            }
        }
        let others = runs.iter().any(|r| r.other_window);
        self.make.others = others.then(|| Instant::now() + Duration::from_secs(1));
    }

    /// Reads the project again when the window is gone that has one of its runs.
    fn look_at_others(&mut self, ctx: &egui::Context) {
        let at = self.make.others.filter(|_| self.being_read().is_none());
        let Some(at) = at else { return };
        let left = at.saturating_duration_since(Instant::now());
        if !left.is_zero() {
            return ctx.request_repaint_after(left);
        }
        let notes = self.settings.attempts();
        let mut runs = self.project.iter().flat_map(|p| &p.hec_ras_runs);
        let free = runs.any(|r| r.other_window && r.free(&notes));
        self.make.more |= free && self.make.work.is_none();
        self.make.others = Some(Instant::now() + Duration::from_secs(1));
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    /// Takes in new files of the open project, and shows nothing any more that was about the old ones.
    /// What the user chose stays.
    pub(super) fn refreshed(
        &mut self,
        mut new: Project,
        left: Option<native::Job>,
        ctx: &egui::Context,
    ) {
        let (source, files) = (self.map_source(), self.table_files());
        let Some(old) = self.project.take_if(|p| p.path == new.path) else {
            return;
        };
        self.look_after(&mut new, left, ctx);
        self.properties = None;
        self.folder_job = None;
        let before = |p: &PlanRow| old.plans.iter().find(|o| o.number == p.number);
        for p in &new.plans {
            if self.make.failed_step.get(&p.number) == Some(&Task::Geometry)
                && let Some(file) = super::steps::tables(p)
                && before(p)
                    .and_then(super::steps::tables)
                    .and_then(|old| old.modified_ms)
                    < file.modified_ms
            {
                self.make.clear_problem(&p.number);
            }
        }
        let same_results = |p: &PlanRow| {
            before(p).is_some_and(|o| {
                (&o.native_results, o.results_ms) == (&p.native_results, p.results_ms)
            })
        };
        let computed = new.plans.iter().filter(|p| !same_results(p));
        let computed: Vec<String> = computed.map(|p| p.number.clone()).collect();
        let selected = old.plans.get(self.selected);
        let mut plans = new.plans.iter();
        let same = plans.position(|p| selected.is_some_and(|s| s.number == p.number));
        self.selected = same.unwrap_or(0);
        self.agent.snapshots.refresh(&new, self.selected);
        self.validation.refresh(&new, &self.runs);
        self.project = Some(Arc::new(new));
        if self.table_files() != files
            && let Some(t) = &mut self.tables
        {
            // What it shows can be from a file that is no longer the plan's.
            *t = Default::default();
            self.mark_again(ctx);
        }
        self.notices
            .retain(|(kind, _)| *kind != super::Notice::Rereading);
        self.fit_solver();
        self.compare_again(&computed);
        self.look_at_new_files(ctx);
        if let Some(plan) = selected
            && computed.contains(&plan.number)
        {
            self.view_again(plan.native_results.as_deref(), ctx);
        }
        // A run or another file the user put on the map stays there.
        let drawn = self.map_job.as_ref().map(|(file, _)| file);
        let drawn = drawn.or(self.map.shown.as_ref());
        if self.map_source() != source && (drawn.is_none() || drawn == source.as_ref()) {
            self.map_selected(ctx);
        }
    }
}

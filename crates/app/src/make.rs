//! Has the files a plan lacks made, or a plan computed in HEC-RAS.

use super::before::first_reason;
use super::choices::Chosen;
use super::look::{self, Tone, button};
use super::plans::{HEC_RAS, ITSELF, Lead};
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
    /// Whether to prepare plans too that no solver of the engine can run.
    pub all_the_same: bool,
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
    let mut project = Project::open(file)?;
    native::look(&mut project.hec_ras_runs, notes);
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
        let mut left = self.work.iter().flat_map(|w| &w.left);
        let first = left.clone().next();
        // Not always the first of those that are left: that one can wait for its files, or for HEC-RAS
        // after the Rust program.
        let at_it = self.doing.plan.as_ref().or(first);
        let there = left.any(|p| p == plan);
        let ordered = self.orders.iter().flat_map(|o| &o.plans);
        let mut ordered = ordered.filter_map(|p| p.extension());
        let waits = there || ordered.any(|e| e.eq_ignore_ascii_case(plan));
        waits.then(|| there && at_it.is_some_and(|p| p == plan))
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
                    look::standing(ui, &now);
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
        Task::Geometry => "Making geometry tables",
        Task::Prepare => "Preprocessing plans",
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

    /// The version to use for a plan.
    fn release_for(&self, p: &PlanRow, task: Task) -> String {
        match task {
            // The engine reads what the version it solves as writes.
            Task::Prepare => {
                let version = self.version_for(p).unwrap_or_else(|| p.nearest());
                version.release().into()
            }
            Task::Geometry | Task::Compute => {
                let chosen = self.make.release.as_ref();
                chosen.unwrap_or(&p.authored_in).clone()
            }
        }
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

    /// The HEC-RAS versions that can preprocess these plans here and that the engine has rules for,
    /// the one chosen to solve as first. `installed` leaves out those that only the pre-compute program
    /// may do.
    pub(super) fn preprocesses(
        &mut self,
        plans: &[&PlanRow],
        installed: bool,
        ctx: &egui::Context,
    ) -> Vec<Version> {
        let tools = self.tools(ctx).cloned().unwrap_or_default();
        if plans.is_empty() || tools.problem(Task::Prepare).is_some() {
            return Vec::new();
        }
        let rust = tools.precompute.is_some() && !installed;
        let here = |v: &Version| rust || tools.has(v.release());
        let known = self.description().map(|d| &d.versions);
        let known = |v: &Version| known.is_some_and(|k| k.contains(v));
        let fits = |v: &Version| self.not_as(*v, plans.iter().copied()).is_none();
        let mut all = vec![Version::V70, Version::V66];
        all.retain(|v| here(v) && known(v) && fits(v));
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

    /// The version the selected plan runs as, when that is not what the list for the ticked plans
    /// shows. The one that a plan is preprocessed as first is picked in the question.
    pub(super) fn own_version(&self, p: &PlanRow) -> Option<String> {
        let version = |p: &PlanRow| {
            if !self.hec_ras {
                return Some(format!("as {}", self.version_for(p)?.release()));
            }
            let tools = self.make.tools.as_ref()?.ready()?;
            let release = self.make.release_of(tools, &[p])?;
            Some(format!("{HEC_RAS} {release}"))
        };
        let own = version(p).filter(|_| self.hec_ras || !self.preprocessed_by_another(p));
        let listed = self.chosen_for(&self.project.as_ref()?.plans);
        let same = listed.iter().all(|p| version(p) == own);
        own.filter(|_| !same)
    }

    /// The installed HEC-RAS that runs the plans.
    pub(super) fn release_choice(&mut self, ui: &mut Ui, ctx: &egui::Context, plans: &[&PlanRow]) {
        let Some(tools) = self.tools(ctx).cloned() else {
            return;
        };
        let common = common(&tools, plans);
        let shown = self.make.release.clone().or(common.clone());
        let shown = self.make.not_found(&tools).or(shown);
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
            true => format!("{hint}\n{}", by_version(&tools, plans)),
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
            Task::Prepare => "Stop preprocessing",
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

    /// Ends the work of HEC-RAS, and what was to follow it. What follows an earlier order stays.
    pub(super) fn stop_hec_ras(&mut self) {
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
        let named: Vec<_> = plans
            .iter()
            .map(|p| {
                let given = version.map(|v| v.release().to_owned());
                (given.unwrap_or_else(|| self.release_for(p, task)), p)
            })
            .collect();
        let Some(tools) = self.tools(ctx).cloned() else {
            return;
        };
        let problem = self.native_problem().filter(|_| task == Task::Compute);
        // The plans of one version share a copy of the project.
        let mut orders: Vec<Order> = Vec::new();
        for (name, plan) in named {
            let hec_ras = match &problem {
                Some(why) => Err(why.clone()),
                None if version.is_some() => tools.exactly(&name),
                None => tools.hec_ras(&name),
            };
            self.make.failed.remove(&plan.number);
            self.make.stopped.remove(&plan.number);
            self.make.changed.remove(&plan.number);
            self.make.jobs.remove(&plan.number);
            match orders.iter_mut().find(|o| o.hec_ras == hec_ras) {
                Some(o) => o.plans.push(plan.path.clone()),
                None => orders.push(Order {
                    project: path.clone(),
                    runs_dir: runs_dir.clone(),
                    notes: notes.clone(),
                    plans: vec![plan.path.clone()],
                    task,
                    hec_ras,
                    precompute: tools.precompute.clone(),
                    named: version.map(|v| v.release().to_owned()),
                    texts: texts.clone(),
                }),
            }
        }
        if task == Task::Compute {
            self.make.snapshots = self.agent.snapshots.clone();
        }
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
            let mut fail = |plan: String, why: String| match again.contains(&plan.as_str()) {
                true => stopped.insert(plan, why),
                false => failed.insert(plan, why),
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
        let ready = |p: &PlanRow| matches!(p.input, Input::Ready { .. });
        let before = |p: &PlanRow| old.plans.iter().find(|o| o.number == p.number);
        // They were made to be run.
        let made = new.plans.iter().filter(|p| ready(p));
        let made = made.filter(|p| !before(p).is_some_and(ready));
        self.ticked.extend(made.map(|p| p.number.clone()));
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

    /// What is being made for the selected plan, or why it could not be. Whether it is being made.
    pub(super) fn made(&mut self, ui: &mut Ui, p: &PlanRow) -> bool {
        let Some(now) = self.make.stage(&p.number) else {
            if let Some(why) = self.make.failed.get(&p.number) {
                look::says(ui, Tone::Bad, format!("It could not be done. {why}"));
            }
            if let Some(why) = self.make.stopped.get(&p.number) {
                ui.label(format!("Preprocessing stopped: {}", first_reason(why)));
                ui.push_id("stopped", |ui| ui.collapsing("Details", |ui| ui.label(why)));
            }
            return false;
        };
        ui.horizontal_wrapped(|ui| {
            ui.spinner();
            // What can be done about it is above the list of plans.
            ui.label(if now {
                self.make.doing.what()
            } else {
                "Waiting for another plan to be finished".into()
            });
        });
        true
    }

    /// The offer to make the files the selected plan lacks.
    pub(super) fn make_box(&mut self, ui: &mut Ui, p: &PlanRow, ctx: &egui::Context) {
        self.make_button(ui, p, ctx);
        self.made(ui, p);
    }

    /// The button that has the files made which a plan lacks.
    pub(super) fn make_button(&mut self, ui: &mut Ui, p: &PlanRow, ctx: &egui::Context) {
        let name = self.release_for(p, Task::Prepare);
        let Some(tools) = self.tools(ctx).cloned() else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.small("Looking for HEC-RAS");
            });
            return;
        };
        let problem = tools.problem(Task::Prepare);
        let hec_ras = tools.hec_ras(&name).ok().map(|h| h.release.name);
        let missing = p.missing_files();
        if !missing.is_empty() {
            let text = format!(
                "Files this plan names are not there: {}. Put them in place and press F5. The plan \
                 cannot be prepared without them.",
                missing.join(", ")
            );
            look::says(ui, Tone::Warn, text);
        }
        let useless = self.early_box(ui, p, ctx);
        ui.horizontal_wrapped(|ui| {
            let not_now = self.not_now(&[p]);
            let (what, leads) = if useless {
                ("Prepare it anyway", false)
            } else if !missing.is_empty() {
                ("Try it anyway", false)
            } else {
                ("Create them", self.lead(p) == Lead::Prepare)
            };
            let can = not_now.is_none() && problem.is_none();
            let button = button(ui, can, what, leads);
            let button = match problem.as_ref().or(not_now.as_ref()) {
                Some(why) => button.on_disabled_hover_text(why),
                None => button,
            };
            let button = button.on_hover_text(
                "HEC-RAS works on a temporary copy beside the project's folder. The results, and \
                 the DSS and restart files it writes with them, are kept with this program's runs. \
                 The project's own files and the results in them are not changed.",
            );
            const RUST: &str = "with the Rust pre-compute program";
            match (&tools.precompute, &hec_ras) {
                (Some(_), Some(name)) => {
                    ui.label(format!("{RUST}, or HEC-RAS {name} if that cannot"));
                }
                (Some(_), None) => {
                    ui.label(format!("{RUST}, which takes only some plans"));
                }
                (None, Some(name)) => {
                    ui.label(format!("with HEC-RAS {name}"));
                }
                (None, None) => {}
            }
            if button.clicked() {
                self.order(&[p], Task::Prepare, None, &Texts::default(), ctx);
            }
        });
        if let Some(why) = &problem {
            ui.small(format!("{why}."));
        }
        // What stands above it has offered that already.
        if hec_ras.is_none() && !(useless && self.early_other(p).is_none()) {
            let button = ui.button("Look for HEC-RAS again");
            if button
                .on_hover_text("After you installed HEC-RAS or Python")
                .clicked()
            {
                self.make.look_again();
            }
        }
    }

    /// The offer to make the files of every plan that lacks them.
    pub(super) fn make_all(&mut self, ui: &mut Ui, plans: &[PlanRow], ctx: &egui::Context) {
        let lacking = plans.iter().filter(|p| lacks_files(p));
        let lacking = lacking.filter(|p| self.make.stage(&p.number).is_none());
        let (lacking, without): (Vec<&PlanRow>, Vec<&PlanRow>) =
            lacking.partition(|p| p.missing_files().is_empty());
        if lacking.len() + without.len() < 2 {
            return;
        }
        if !without.is_empty() {
            let numbers: Vec<&str> = without.iter().map(|p| p.number.as_str()).collect();
            let text = match numbers.as_slice() {
                [one] => format!("{one} names files that are not there. Select it to see them."),
                _ => format!(
                    "{} plans name files that are not there. Select one to see them.",
                    numbers.len()
                ),
            };
            ui.small(text).on_hover_text(numbers.join(", "));
        }
        if lacking.len() < 2 {
            return;
        }
        let looking = lacking.iter().any(|p| self.early_waits(p));
        let (useless, mut lacking): (Vec<&PlanRow>, Vec<&PlanRow>) =
            lacking.iter().partition(|p| self.early(p).is_some());
        if !useless.is_empty() {
            let numbers: Vec<&str> = useless.iter().map(|p| p.number.as_str()).collect();
            let text = match numbers.as_slice() {
                [one] => format!("No solver of the engine can run {one}. Select it to see why."),
                _ => format!(
                    "No solver of the engine can run {} of the plans that are not prepared. Select \
                     one to see why.",
                    numbers.len()
                ),
            };
            look::says(ui, Tone::Warn, text).on_hover_text(numbers.join(", "));
            let text = match useless.len() {
                1 => "Prepare it all the same".into(),
                n => format!("Prepare those {n} all the same"),
            };
            ui.checkbox(&mut self.make.all_the_same, text);
            if self.make.all_the_same {
                lacking.extend(useless);
            }
        }
        if lacking.is_empty() {
            return;
        }
        let Some(problem) = self.tools(ctx).map(|t| t.problem(Task::Prepare)) else {
            return;
        };
        let text = match lacking.len() {
            1 => "Create the files of 1 plan".into(),
            n => format!("Create the files of {n} plans"),
        };
        let problem = problem.or(looking.then(|| "The engine is looking at the plans".into()));
        let problem = self.not_now(&lacking).or(problem);
        let button = ui.add_enabled(problem.is_none(), egui::Button::new(text));
        let button = button.on_hover_text(
            "Prepares the plans that are not, one after the other. HEC-RAS works on a temporary copy \
             of the project.",
        );
        if button
            .on_disabled_hover_text(problem.unwrap_or_default())
            .clicked()
        {
            self.order(&lacking, Task::Prepare, None, &Texts::default(), ctx);
        }
    }
}

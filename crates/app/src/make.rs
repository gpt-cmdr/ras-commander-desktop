//! Has HEC-RAS make the files a plan lacks, or compute a plan.

use super::{App, Input, Job, bad, primary};
use eframe::egui::{self, Ui};
use ras_gui_core::native::{self, Order, Said, Task, Tools, Work};
use ras_gui_core::project::{PlanRow, Project};
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

/// How long HEC-RAS works before the window says what it may be waiting for.
const LONG: Duration = Duration::from_secs(30);

/// What HEC-RAS is asked to make, and how that went.
#[derive(Default)]
pub(super) struct Make {
    pub tools: Option<Job<Tools>>,
    work: Option<Work>,
    doing: String,
    orders: VecDeque<Order>,
    /// Why a plan's files could not be made, by plan number.
    pub failed: HashMap<String, String>,
    /// The HEC-RAS version chosen for the selected plan.
    pub release: Option<String>,
    pub refresh: Option<Job<Result<Project, String>>>,
}

impl Make {
    pub fn working(&self) -> bool {
        self.work.is_some() || self.refresh.is_some()
    }

    /// Whether a plan is being made (`true`) or waits for that.
    pub fn stage(&self, plan: &str) -> Option<bool> {
        let left = self.work.iter().flat_map(|w| &w.left);
        let at = left.clone().position(|p| p == plan);
        let ordered = self.orders.iter().flat_map(|o| &o.plans);
        let mut ordered = ordered.filter_map(|p| p.extension());
        at.map(|i| i == 0).or_else(|| {
            ordered
                .any(|e| e.eq_ignore_ascii_case(plan))
                .then_some(false)
        })
    }

    /// Ends the work, and HEC-RAS with it.
    pub fn stop(&mut self) {
        self.orders.clear();
        if let Some(w) = &self.work {
            w.cancel();
        }
    }
}

pub(super) fn lacks_files(p: &PlanRow) -> bool {
    p.error.is_none() && p.flow_kind == "unsteady" && matches!(p.input, Input::Missing { .. })
}

impl App {
    fn tools(&mut self, ctx: &egui::Context) -> Option<&Tools> {
        let tools = &mut self.make.tools;
        let job = tools.get_or_insert_with(|| Job::start(ctx, Tools::find));
        job.poll();
        job.ready()
    }

    /// The version to use for a plan: the chosen one, or the one that suits the task best.
    fn release_for(&self, p: &PlanRow, task: Task) -> String {
        if let Some(chosen) = &self.make.release {
            return chosen.clone();
        }
        match task {
            // The engine reads what the version it solves as writes.
            Task::Prepare => {
                let version = self.version_for(p).unwrap_or_else(|| p.nearest());
                version.release().into()
            }
            Task::Compute => p.authored_in.clone(),
        }
    }

    fn order(&mut self, plans: &[&PlanRow], task: Task, ctx: &egui::Context) {
        let Some(project) = &self.project else { return };
        let (path, runs_dir) = (project.path.clone(), project.runs_dir());
        let named: Vec<_> = plans
            .iter()
            .map(|p| (self.release_for(p, task), p))
            .collect();
        let Some(tools) = self.tools(ctx).cloned() else {
            return;
        };
        // The plans of one version share a copy of the project.
        let mut orders: Vec<Order> = Vec::new();
        for (name, plan) in named {
            let Some(release) = tools.nearest(&name).cloned() else {
                return;
            };
            self.make.failed.remove(&plan.number);
            match orders.iter_mut().find(|o| o.release == release) {
                Some(o) => o.plans.push(plan.path.clone()),
                None => orders.push(Order {
                    project: path.clone(),
                    runs_dir: runs_dir.clone(),
                    plans: vec![plan.path.clone()],
                    task,
                    release,
                    python: tools.python.clone(),
                    precompute: native::precompute(),
                }),
            }
        }
        self.make.orders.extend(orders);
        self.next_order(ctx);
    }

    fn next_order(&mut self, ctx: &egui::Context) {
        if self.make.work.is_none()
            && let Some(order) = self.make.orders.pop_front()
        {
            let wake = ctx.clone();
            self.make.doing = "Starting".into();
            self.make.work = Some(Work::start(order, move || wake.request_repaint()));
        }
    }

    pub(super) fn poll_make(&mut self, ctx: &egui::Context) {
        if let Some(work) = &mut self.make.work {
            // Asked first, so nothing said before the end is missed.
            let end = work.finished();
            let mut made = false;
            for said in work.news() {
                match said {
                    Said::Doing(what) => self.make.doing = what,
                    Said::Ended(_, None) => made = true,
                    Said::Ended(plan, Some(why)) => {
                        self.make.failed.insert(plan, why);
                    }
                }
            }
            if let Some(end) = end {
                if let Err(e) = end {
                    for plan in std::mem::take(&mut work.left) {
                        self.make.failed.insert(plan, e.clone());
                    }
                }
                self.make.work = None;
                self.next_order(ctx);
            }
            if made && let Some(p) = &self.project {
                let path = p.path.clone();
                self.make.refresh = Some(Job::start(ctx, move || Project::open(&path)));
            }
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if let Some(job) = &mut self.make.refresh {
            job.poll();
        }
        let done = self.make.refresh.take_if(|j| matches!(j, Job::Ready(_)));
        match done {
            Some(Job::Ready(Ok(project))) => self.refreshed(project, ctx),
            Some(Job::Ready(Err(e))) => {
                self.error = Some(format!(
                    "The files were made, but the project could not be read again: {e}. Press \
                     Reload to use them."
                ));
            }
            _ => {}
        }
    }

    /// Takes in new files of the open project. What the user chose stays.
    fn refreshed(&mut self, new: Project, ctx: &egui::Context) {
        let Some(old) = self.project.as_ref().filter(|p| p.path == new.path) else {
            return;
        };
        let was_ready = |number: &str| {
            let mut plans = old.plans.iter();
            plans.any(|p| p.number == number && matches!(p.input, Input::Ready { .. }))
        };
        let ready = new.plans.iter();
        let ready = ready.filter(|p| matches!(p.input, Input::Ready { .. }));
        let ready = ready.filter(|p| !was_ready(&p.number));
        // They were made to be run.
        self.ticked.extend(ready.map(|p| p.number.clone()));
        let number = self.plan().map(|p| p.number.clone());
        let shown = self.map_source();
        let same = new
            .plans
            .iter()
            .position(|p| Some(&p.number) == number.as_ref());
        self.selected = same.unwrap_or(0);
        self.project = Some(new);
        self.compared.clear();
        self.compare_latest();
        self.check_selected(ctx);
        if self.map_source() != shown {
            self.map_selected(ctx);
        }
    }

    /// The offer to make the files the selected plan lacks, or to compute it in HEC-RAS.
    pub(super) fn make_box(&mut self, ui: &mut Ui, p: &PlanRow, ctx: &egui::Context) {
        let task = if lacks_files(p) {
            Task::Prepare
        } else {
            Task::Compute
        };
        if let Some(now) = self.make.stage(&p.number) {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label(if now {
                    self.make.doing.as_str()
                } else {
                    "Waiting for HEC-RAS to finish another plan"
                });
                if ui.button("Stop HEC-RAS").clicked() {
                    self.make.stop();
                }
            });
            let long = |w: &Work| w.started.elapsed() > LONG;
            if now && self.make.work.as_ref().is_some_and(long) {
                ui.small(
                    "If this does not end, look for a HEC-RAS message box, which may be behind \
                     this window. It waits for your answer.",
                );
            }
            return;
        }
        let name = self.release_for(p, task);
        let Some(tools) = self.tools(ctx).cloned() else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.small("Looking for HEC-RAS");
            });
            return;
        };
        let problem = tools.problem();
        let release = tools.nearest(&name).map(|r| r.name.clone());
        ui.horizontal_wrapped(|ui| {
            let idle = self.opening.is_none();
            let text = match task {
                Task::Prepare => "Create them",
                Task::Compute => "Run in HEC-RAS",
            };
            let button = match task {
                Task::Prepare => primary(text),
                Task::Compute => egui::Button::new(text),
            };
            let button = ui.add_enabled(idle && problem.is_none(), button);
            let button = match &problem {
                Some(why) => button.on_disabled_hover_text(why),
                None => button,
            };
            let button = button.on_hover_text(
                "HEC-RAS works on a temporary copy beside the project's folder. What it makes is \
                 kept with this program's runs. The project's own files are not changed.",
            );
            let clicked = button.clicked();
            if let Some(release) = &release {
                egui::ComboBox::from_id_salt("HEC-RAS release")
                    .width(70.0)
                    .selected_text(format!("HEC-RAS {release}"))
                    .show_ui(ui, |ui| {
                        for r in tools.releases.iter().rev() {
                            if ui.selectable_label(r.name == *release, &r.name).clicked() {
                                self.make.release = Some(r.name.clone());
                            }
                        }
                    })
                    .response
                    .on_hover_text("The installed HEC-RAS that does it");
            }
            if clicked {
                self.order(&[p], task, ctx);
            }
        });
        if task == Task::Prepare
            && let Some(why) = &problem
        {
            ui.small(format!("{why}."));
        }
        if let Some(why) = self.make.failed.get(&p.number) {
            ui.colored_label(bad(ui), format!("HEC-RAS could not do it: {why}"));
        }
    }

    /// The offer to make the files of every plan that lacks them.
    pub(super) fn make_all(&mut self, ui: &mut Ui, plans: &[PlanRow], ctx: &egui::Context) {
        let lacking = plans.iter().filter(|p| lacks_files(p));
        let lacking: Vec<&PlanRow> = lacking
            .filter(|p| self.make.stage(&p.number).is_none())
            .collect();
        if lacking.len() < 2 {
            return;
        }
        let Some(problem) = self.tools(ctx).map(Tools::problem) else {
            return;
        };
        let text = format!("Create the files of {} plans", lacking.len());
        let idle = self.opening.is_none();
        let button = ui.add_enabled(idle && problem.is_none(), egui::Button::new(text));
        let button = button.on_hover_text(
            "Has HEC-RAS prepare the plans that are not, one after the other, on a temporary copy \
             of the project",
        );
        if button
            .on_disabled_hover_text(problem.unwrap_or_default())
            .clicked()
        {
            self.make.release = None;
            self.order(&lacking, Task::Prepare, ctx);
        }
    }
}

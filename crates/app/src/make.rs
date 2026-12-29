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
    /// The installed HEC-RAS chosen to run plans. `None` is the one each plan was authored in, or the
    /// nearest to it.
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
    pub(super) fn tools(&mut self, ctx: &egui::Context) -> Option<&Tools> {
        let tools = &mut self.make.tools;
        let job = tools.get_or_insert_with(|| Job::start(ctx, Tools::find));
        job.poll();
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
            Task::Compute => {
                let chosen = self.make.release.as_ref();
                chosen.unwrap_or(&p.authored_in).clone()
            }
        }
    }

    /// Has HEC-RAS compute plans, one after the other.
    pub(super) fn run_in_hec_ras(&mut self, plans: &[usize], ctx: &egui::Context) {
        let all = self.project.iter().flat_map(|p| p.plans.iter().enumerate());
        let chosen = all.filter(|(i, p)| plans.contains(i) && self.make.stage(&p.number).is_none());
        let chosen: Vec<PlanRow> = chosen.map(|(_, p)| p.clone()).collect();
        if !chosen.is_empty() {
            self.order(&chosen.iter().collect::<Vec<_>>(), Task::Compute, ctx);
        }
    }

    /// The installed HEC-RAS that runs the plans.
    pub(super) fn release_choice(&mut self, ui: &mut Ui, ctx: &egui::Context, plans: &[&PlanRow]) {
        let Some(tools) = self.tools(ctx).cloned() else {
            return;
        };
        let own: Vec<String> = plans
            .iter()
            .filter_map(|p| tools.nearest(&p.authored_in))
            .map(|r| r.name.clone())
            .collect();
        let alike = own.windows(2).all(|w| w[0] == w[1]);
        let each = "Each plan's version";
        let shown = match (&self.make.release, own.first()) {
            (Some(chosen), _) => chosen.as_str(),
            (None, Some(first)) if alike => first,
            _ => each,
        }
        .to_owned();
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
        egui::ComboBox::from_id_salt("HEC-RAS release")
            .width(70.0)
            .selected_text(&shown)
            .show_ui(ui, |ui| {
                if !alike {
                    ui.selectable_value(&mut self.make.release, None, each);
                }
                for r in tools.releases.iter().rev() {
                    if ui.selectable_label(r.name == shown, &r.name).clicked() {
                        self.make.release = Some(r.name.clone());
                    }
                }
            })
            .response
            .on_hover_text(hint);
    }

    /// What HEC-RAS is doing.
    pub(super) fn make_bar(&mut self, ui: &mut Ui) {
        let Some(work) = &self.make.work else {
            return;
        };
        let waiting = self
            .make
            .orders
            .iter()
            .map(|o| o.plans.len())
            .sum::<usize>();
        let left = work.left.len() + waiting;
        let seconds = work.started.elapsed().as_secs();
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.strong("HEC-RAS is working");
                ui.label(format!("{}:{:02}", seconds / 60, seconds % 60));
                if ui.button("Stop HEC-RAS").clicked() {
                    self.make.stop();
                }
            });
            ui.small(&self.make.doing);
            if left > 1 {
                ui.small(format!("{left} plans left"));
            }
        });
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

    /// What HEC-RAS is doing with the selected plan, or why it could not do it. Whether it is busy
    /// with it.
    pub(super) fn made(&mut self, ui: &mut Ui, p: &PlanRow) -> bool {
        let Some(now) = self.make.stage(&p.number) else {
            if let Some(why) = self.make.failed.get(&p.number) {
                ui.colored_label(bad(ui), format!("HEC-RAS could not do it: {why}"));
            }
            return false;
        };
        ui.horizontal_wrapped(|ui| {
            ui.spinner();
            ui.label(if now {
                self.make.doing.as_str()
            } else {
                "Waiting for HEC-RAS to finish another plan"
            });
        });
        let long = |w: &Work| w.started.elapsed() > LONG;
        if now && self.make.work.as_ref().is_some_and(long) {
            ui.small(
                "If this does not end, look for a HEC-RAS message box, which may be behind this \
                 window. It waits for your answer.",
            );
        }
        true
    }

    /// The offer to make the files the selected plan lacks.
    pub(super) fn make_box(&mut self, ui: &mut Ui, p: &PlanRow, ctx: &egui::Context) {
        if self.make.stage(&p.number).is_none() {
            self.make_button(ui, p, ctx);
        }
        self.made(ui, p);
    }

    /// The button that has a plan's files made, for the first time or again.
    pub(super) fn make_button(&mut self, ui: &mut Ui, p: &PlanRow, ctx: &egui::Context) {
        let name = self.release_for(p, Task::Prepare);
        let Some(tools) = self.tools(ctx).cloned() else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.small("Looking for HEC-RAS");
            });
            return;
        };
        let problem = tools.problem();
        let release = tools.nearest(&name).map(|r| r.name.as_str());
        ui.horizontal_wrapped(|ui| {
            let idle = self.opening.is_none();
            let idle = idle && self.make.stage(&p.number).is_none();
            let text = if lacks_files(p) {
                "Create them"
            } else {
                "Prepare again"
            };
            let button = ui.add_enabled(idle && problem.is_none(), primary(text));
            let button = match &problem {
                Some(why) => button.on_disabled_hover_text(why),
                None => button,
            };
            let button = button.on_hover_text(
                "HEC-RAS works on a temporary copy beside the project's folder. What it makes is \
                 kept with this program's runs. The project's own files and the results in them are \
                 not changed.",
            );
            if let Some(release) = release {
                ui.label(format!("with HEC-RAS {release}"));
            }
            if button.clicked() {
                self.order(&[p], Task::Prepare, ctx);
            }
        });
        if let Some(why) = &problem {
            ui.small(format!("{why}."));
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
            self.order(&lacking, Task::Prepare, ctx);
        }
    }
}

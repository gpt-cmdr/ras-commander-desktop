//! Has the engine look at every plan before a run starts, so none is started only to be refused.

#[cfg(test)]
use super::Job;
use super::checks::{STOPPED, old_files, refusal_list};
use super::{App, Key, Look, bad, primary, warn};
use eframe::egui::{self, Ui};
use ras_gui_core::engine::{Assessment, OptIn, Request, Solver};
use ras_gui_core::native::Task;
use ras_gui_core::project::{Companions, Input, PlanRow};
use ras_gui_core::turns;

/// What the engine says of one run.
#[derive(Clone)]
pub(super) struct Answer {
    run: Result<Assessment, String>,
    /// The engine's default solver, when it can run a plan that the chosen one cannot.
    instead: Option<Solver>,
}

struct Row {
    plan: String,
    title: String,
    solver: Solver,
    /// What to say when the engine cannot run it, if an old HEC-RAS wrote its files.
    old: Option<String>,
    key: Key,
    companions: Companions,
    look: Option<Look<Answer>>,
    answer: Option<Answer>,
}

impl Row {
    fn done(&self) -> Option<&Answer> {
        self.answer.as_ref()
    }

    /// The permission it needs, when that is all it needs.
    fn need(&self) -> Option<&OptIn> {
        let a = self.done()?.run.as_ref().ok()?;
        a.opt_in.as_ref().filter(|_| !a.supported)
    }

    fn supported(&self) -> bool {
        self.done()
            .is_some_and(|a| a.run.as_ref().is_ok_and(|a| a.supported))
    }

    fn instead(&self) -> Option<Solver> {
        self.done()?.instead
    }
}

/// Runs that were asked for and have not started.
pub(super) struct Before {
    rows: Vec<Row>,
    list: bool,
    /// Whether to run those that need a permission, those another solver can run, and those only
    /// HEC-RAS can run. `None` until the engine has looked at all of them.
    choice: Option<[bool; 3]>,
}

impl App {
    /// Runs plans with each of these solvers, once the engine has said that it can.
    pub(super) fn ask_runs(&mut self, plans: &[usize], solvers: &[Solver], ctx: &egui::Context) {
        self.ask_group(plans, solvers, plans.len() * solvers.len() > 1, ctx);
    }
    pub(super) fn ask_group(
        &mut self,
        plans: &[usize],
        solvers: &[Solver],
        list: bool,
        ctx: &egui::Context,
    ) {
        let mut rows = Vec::new();
        for &i in plans {
            let Some(p) = self.project.as_ref().and_then(|p| p.plans.get(i)) else {
                continue;
            };
            let Some(key) = self.key_of(p) else { continue };
            for &solver in solvers {
                let known = self.answer(&key, solver).cloned();
                // A refusal is looked at again, for a solver that can run it.
                let known = known.filter(|a| a.as_ref().is_ok_and(|a| a.supported));
                rows.push(Row {
                    plan: p.number.clone(),
                    title: p.title.clone(),
                    solver,
                    old: old_files(p),
                    key: key.clone(),
                    companions: companions(p),
                    look: None,
                    answer: known.map(|run| Answer { run, instead: None }),
                });
            }
        }
        if !rows.is_empty() {
            self.before = Some(Before {
                rows,
                choice: None,
                list,
            });
            self.poll_before(ctx);
        }
    }

    /// Looks at the plans again when one of them has other files by now.
    pub(super) fn look_again_before(&mut self, ctx: &egui::Context) {
        let Some(before) = &self.before else { return };
        let all: Vec<&PlanRow> = self.project.iter().flat_map(|p| &p.plans).collect();
        let mut changed = false;
        let (mut plans, mut solvers) = (Vec::new(), Vec::new());
        for row in &before.rows {
            let Some(i) = all.iter().position(|p| p.number == row.plan) else {
                continue;
            };
            let now = self.key_of(all[i]);
            changed |= now.is_none_or(|k| !k.same_files(&row.key));
            if !plans.contains(&i) {
                plans.push(i);
            }
            if !solvers.contains(&row.solver) {
                solvers.push(row.solver);
            }
        }
        if changed {
            let list = before.list;
            self.before = None;
            self.ask_group(&plans, &solvers, list, ctx);
        }
    }

    pub(super) fn poll_before(&mut self, ctx: &egui::Context) {
        let Some(mut before) = self.before.take() else {
            return;
        };
        if before.choice.is_some() {
            self.before = Some(before);
            return;
        }
        let mut going = 0;
        for row in before.rows.iter_mut().filter(|r| r.answer.is_none()) {
            if row.look.is_none() && going < turns::LOOKS.at_once {
                row.look = self.look_before(row.solver, &row.key, ctx);
            }
            let Some(look) = &mut row.look else { continue };
            look.job.poll_or(|| Answer {
                run: Err(STOPPED.into()),
                instead: None,
            });
            let Some(answer) = look.job.ready().cloned() else {
                going += 1;
                continue;
            };
            // The list says it from now on, whatever becomes of the run.
            let look = Look::done(answer.run.clone(), look.asked);
            self.keep(row.key.clone(), row.solver, look);
            row.answer = Some(answer);
        }
        if before.rows.iter().any(|r| r.done().is_none()) {
            self.before = Some(before);
        } else if before.rows.iter().all(Row::supported) {
            self.start_asked(before.rows, [false; 3], before.list, ctx);
        } else {
            let runs = |r: &Row| r.supported() || r.need().is_some() || r.instead().is_some();
            // Offered as the one thing left to do. Next to other runs it is easily overlooked.
            let only_hec_ras = !before.rows.iter().any(runs);
            before.choice = Some([true, true, only_hec_ras]);
            self.before = Some(before);
        }
    }

    fn look_before(&self, solver: Solver, key: &Key, ctx: &egui::Context) -> Option<Look<Answer>> {
        let default = self.description()?.default_solver();
        let default = default.filter(|d| *d != solver);
        self.look(key, true, ctx, move |ask| {
            let run = ask(solver);
            let stuck = !run
                .as_ref()
                .is_ok_and(|a| a.supported || a.opt_in.is_some());
            let instead = default.filter(|d| stuck && ask(*d).is_ok_and(|a| a.supported));
            Answer { run, instead }
        })
    }

    fn start_asked(
        &mut self,
        mut rows: Vec<Row>,
        choice: [bool; 3],
        list: bool,
        ctx: &egui::Context,
    ) {
        let [anyway, other, hec_ras] = choice;
        // HEC-RAS may have made new files for a plan since the engine looked at it.
        let mut again = false;
        rows.retain_mut(|row| {
            let plans = self.project.iter().flat_map(|p| &p.plans);
            let Some(p) = plans.into_iter().find(|p| p.number == row.plan) else {
                return false;
            };
            let Some(now) = self.key_of(p) else {
                return false;
            };
            if !now.same_files(&row.key) || companions(p) != row.companions {
                (row.key.input, row.key.read) = (now.input, now.read);
                row.companions = companions(p);
                (row.look, row.answer) = (None, None);
                again = true;
            }
            true
        });
        if again {
            self.before = Some(Before {
                rows,
                choice: None,
                list,
            });
            self.poll_before(ctx);
            return;
        }
        let index = |app: &Self, plan: &str| {
            let mut plans = app.project.iter().flat_map(|p| &p.plans);
            plans.position(|p| p.number == plan)
        };
        let mut requests: Vec<Request> = Vec::new();
        let mut natives = Vec::new();
        for row in &rows {
            let Some(i) = index(self, &row.plan) else {
                continue;
            };
            let mut key = row.key.clone();
            let mut solver = row.solver;
            if let Some(need) = row.need() {
                if !anyway {
                    continue;
                }
                key.allowed.add(need);
                self.allowed.insert(row.plan.clone(), key.allowed.clone());
            } else if let Some(instead) = row.instead() {
                if !other {
                    continue;
                }
                solver = instead;
            } else if !row.supported() {
                if hec_ras && !natives.contains(&i) {
                    natives.push(i);
                }
                continue;
            }
            requests.extend(self.request(i, solver, self.threads, self.follow_ras, &key));
        }
        let native = natives
            .iter()
            .filter_map(|&i| self.project.as_ref()?.plans.get(i))
            .map(|p| super::snapshots::native_key(&p.number));
        let keys = requests
            .iter()
            .map(super::snapshots::key)
            .chain(native)
            .collect();
        self.agent.snapshots.group(keys, list);
        self.run_in_hec_ras(&natives, ctx);
        self.enqueue(requests, ctx);
        self.check_selected(ctx);
    }

    /// What the open question would run, when there is one.
    pub(super) fn question(&self) -> Option<[bool; 3]> {
        self.before.as_ref()?.choice
    }

    /// The looks at the plans to be run that are not over.
    #[cfg(test)]
    pub(super) fn looks_before(&mut self) -> Vec<&mut Job<Answer>> {
        let rows = self.before.iter_mut().flat_map(|b| &mut b.rows);
        let looks = rows.filter_map(|r| r.look.as_mut());
        looks
            .map(|l| &mut l.job)
            .filter(|j| j.ready().is_none())
            .collect()
    }

    /// How far the engine is with looking at the plans.
    pub(super) fn before_bar(&mut self, ui: &mut Ui) {
        let Some(before) = self.before.as_ref().filter(|b| b.choice.is_none()) else {
            return;
        };
        let all = before.rows.len();
        let done = before.rows.iter().filter(|r| r.done().is_some()).count();
        let mut cancel = false;
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(if all == 1 {
                "Checking that the engine can run it".into()
            } else {
                format!("Checking that the engine can run them: {done} of {all}")
            });
            cancel = ui.button("Cancel").clicked();
        });
        if cancel {
            self.before = None;
        }
    }

    /// Asks what to do with plans that cannot simply be run.
    pub(super) fn before_question(&mut self, ctx: &egui::Context) {
        let hec_ras = self.tools(ctx).map(|t| t.problem(Task::Compute));
        let Some(before) = &mut self.before else {
            return;
        };
        let Some(choice) = &mut before.choice else {
            return;
        };
        let (mut run, mut cancel) = (false, false);
        let rows = &before.rows;
        let several = rows.iter().any(|r| r.solver != rows[0].solver);
        let group = |test: &dyn Fn(&Row) -> bool| rows.iter().filter(|r| test(r)).collect();
        let ready: Vec<&Row> = group(&Row::supported);
        let need: Vec<&Row> = group(&|r| r.need().is_some());
        let instead: Vec<&Row> = group(&|r| r.instead().is_some());
        let never: Vec<&Row> =
            group(&|r| !r.supported() && r.need().is_none() && r.instead().is_none());
        // The plans, not the runs: HEC-RAS computes a plan once.
        let mut natives: Vec<&str> = never.iter().map(|r| r.plan.as_str()).collect();
        natives.dedup();
        let on = matches!(hec_ras, Some(None));
        egui::Modal::new(egui::Id::unique("before")).show(ctx, |ui| {
            ui.set_max_width(560.0);
            ui.heading("Before they run");
            let height = ctx.content_rect().height() * 0.55;
            egui::ScrollArea::vertical()
                .max_height(height.max(120.0))
                .show(ui, |ui| {
                    if !ready.is_empty() {
                        ui.label(match ready.len() {
                            1 => "1 is ready to run.".to_owned(),
                            n => format!("{n} are ready to run."),
                        });
                    }
                    if !need.is_empty() {
                        ui.add_space(6.0);
                        ui.colored_label(
                            warn(ui),
                            "These use something whose results are not shown to match HEC-RAS. Compare \
                             them with HEC-RAS before you rely on them:",
                        );
                        for r in &need {
                            reasons(ui, r, several);
                        }
                        ui.checkbox(&mut choice[0], "Run them anyway");
                    }
                    if let Some(solver) = instead.first().and_then(|r| r.instead()) {
                        ui.add_space(6.0);
                        let with = rows[0].solver.flag();
                        ui.colored_label(
                            bad(ui),
                            if several {
                                "The chosen solver cannot run these:".into()
                            } else {
                                format!("{with} cannot run these:")
                            },
                        );
                        for r in &instead {
                            reasons(ui, r, several);
                        }
                        let text = format!("Run them with {} instead", solver.flag());
                        ui.checkbox(&mut choice[1], text);
                    }
                    if !never.is_empty() {
                        ui.add_space(6.0);
                        ui.colored_label(bad(ui), "The engine cannot run these:");
                        for r in &never {
                            reasons(ui, r, several);
                        }
                        // It stays as it was while HEC-RAS is still looked for.
                        choice[2] &= on || hec_ras.is_none();
                        ui.add_enabled_ui(on, |ui| {
                            let why = hec_ras.clone().flatten();
                            ui.checkbox(&mut choice[2], "Run them in HEC-RAS instead")
                                .on_disabled_hover_text(why.unwrap_or("Looking for HEC-RAS".into()));
                        });
                    }
                });
            ui.add_space(8.0);
            let chosen = |on: bool, n: usize| if on { n } else { 0 };
            let n = ready.len()
                + chosen(choice[0], need.len())
                + chosen(choice[1], instead.len())
                + chosen(choice[2] && on, natives.len());
            ui.horizontal(|ui| {
                let text = match n {
                    0 => "Run".into(),
                    1 => "Run 1 plan".into(),
                    _ if several => format!("Start {n} runs"),
                    _ => format!("Run {n} plans"),
                };
                run = ui.add_enabled(n > 0, primary(&text)).clicked();
                cancel = ui.button("Cancel").on_hover_text("Esc").clicked();
            });
        });
        if run
            && let Some(Before {
                rows,
                list,
                choice: Some([anyway, other, native]),
            }) = self.before.take()
        {
            self.start_asked(rows, [anyway, other, native && on], list, ctx);
        } else if cancel {
            self.before = None;
        }
    }
}

/// The other files the engine reads with a plan's own.
fn companions(plan: &PlanRow) -> Companions {
    match &plan.input {
        Input::Ready { companions, .. } => companions.clone(),
        Input::Missing { .. } => Companions::default(),
    }
}

/// A plan with what the engine has against it.
fn reasons(ui: &mut Ui, row: &Row, name_solver: bool) {
    let mut title = format!("{}  {}", row.plan, row.title);
    if name_solver {
        title = format!("{title}, {}", row.solver.flag());
    }
    ui.strong(title);
    let old = row.old.as_ref().filter(|_| row.need().is_none());
    ui.indent((&row.plan, row.solver.flag()), |ui| {
        if let Some(why) = old {
            ui.label(why);
            ui.small("Cancel this and select the plan for that.");
        }
        match row.done().map(|a| &a.run) {
            Some(Ok(a)) => refusal_list(ui, a),
            Some(Err(e)) if old.is_some() => {
                ui.collapsing("Details", |ui| ui.label(e));
            }
            Some(Err(e)) => {
                ui.label(e);
            }
            None => {}
        }
    });
}

//! What the engine says about plans: which solvers can run them, and what stops them.

use super::plans::Lead;
use super::*;
use ras_gui_core::engine::{Feature, Omission};
use ras_gui_core::native::Task;
use ras_gui_core::project::Companions;
use ras_gui_core::refusals;
use ras_gui_core::turns;
use std::sync::{Arc, OnceLock, Weak};

/// The solvers in the order in which they are offered in place of another: faer is quick with most
/// plans and runs on every computer.
pub(super) const OFFERED: [Solver; 5] = [
    Solver::Faer,
    Solver::Mkl,
    Solver::Amg,
    Solver::GpuAmg,
    Solver::GpuAmgVram,
];

/// The permission with which a solver would run a plan that it refuses.
pub(super) fn needs(a: &Assessment) -> Option<&OptIn> {
    a.opt_in.as_ref().filter(|_| !a.supported)
}

/// Whether to offer a solver for a plan that the chosen one does not simply run, by what the engine
/// says of both. Where each needs a permission, one that comes before the chosen one is a help when
/// its results were found to be otherwise off from those of HEC-RAS.
pub(super) fn helps(
    (chosen, said): (Solver, &Result<Assessment, String>),
    (other, its): (Solver, &Result<Assessment, String>),
) -> bool {
    let Ok(its) = its else { return false };
    let place = |solver| OFFERED.iter().position(|s| *s == solver);
    its.supported
        || needs(its).is_some()
            && said.as_ref().ok().is_none_or(|a| {
                needs(a).is_none() || place(other) < place(chosen) && a.differs != its.differs
            })
}

/// The list to pick another solver from. What was picked before stays if it is `offered`.
pub(super) fn solver_list(
    ui: &mut Ui,
    id: &str,
    pick: &mut Solver,
    offered: &[Solver],
    text: impl Fn(Solver) -> String,
) {
    if !offered.contains(pick) {
        *pick = offered[0];
    }
    egui::ComboBox::from_id_salt(id)
        .selected_text(text(*pick))
        .show_ui(ui, |ui| {
            for s in offered {
                ui.selectable_value(pick, *s, text(*s))
                    .on_hover_text(s.label());
            }
        });
}

impl App {
    pub(super) fn description(&self) -> Option<&Description> {
        self.about.as_ref()?.ready()?.as_ref().ok()
    }

    /// The selected plan's input with what is allowed for it.
    pub(super) fn key(&self) -> Option<Key> {
        self.key_of(self.plan()?)
    }

    pub(super) fn key_of(&self, plan: &PlanRow) -> Option<Key> {
        let Input::Ready { path, .. } = &plan.input else {
            return None;
        };
        Some(Key {
            input: path.clone(),
            read: self.read,
            allowed: self.allowed.get(&plan.number).cloned().unwrap_or_default(),
            version: self.version_for(plan),
        })
    }

    /// The HEC-RAS version a plan is run as: the chosen one, or the nearest the engine has rules for.
    /// `None` when there is none to tell the engine.
    pub(super) fn version_for(&self, plan: &PlanRow) -> Option<Version> {
        let known = &self.description()?.versions;
        if let Some(chosen) = self.version {
            return known.contains(&chosen).then_some(chosen);
        }
        let mut nearest_first = std::iter::once(plan.nearest()).chain(Version::ALL);
        nearest_first.find(|v| known.contains(v) && self.not_as(*v, [plan]).is_none())
    }

    /// Why these plans cannot all be run as a HEC-RAS version.
    pub(super) fn not_as<'a>(
        &self,
        version: Version,
        plans: impl IntoIterator<Item = &'a PlanRow>,
    ) -> Option<&'static str> {
        let mut plans = plans.into_iter();
        (version == Version::V66)
            .then(|| plans.find_map(|p| p.not_as_66))
            .flatten()
    }

    /// Asks the engine what it can do, once.
    pub(super) fn ask_about(&mut self, ctx: &egui::Context) {
        if let (None, Some(engine)) = (&self.about, self.engine.clone()) {
            self.about = Some(Job::start(ctx, move || engine.describe()));
        }
    }

    /// Asks the engine what it can do, then about the selected plan. Each is asked once.
    pub(super) fn check_selected(&mut self, ctx: &egui::Context) {
        if let Some(key) = self.key() {
            self.check(key, ctx);
        }
    }

    /// Forgets what the engine said. The project was read again, or the engine is another one.
    pub(super) fn forget_answers(&mut self) {
        self.read += 1;
        self.checks.clear();
        self.looks.clear();
        self.forget_early();
    }

    /// Asks anew for whoever waits for an answer. Whether files are others than before cannot be told
    /// from their size and time.
    pub(super) fn look_at_new_files(&mut self, ctx: &egui::Context) {
        self.forget_answers();
        self.look_again_for_agent(ctx);
        self.look_again_before(ctx);
        self.check_selected(ctx);
    }

    pub(super) fn check(&mut self, key: Key, ctx: &egui::Context) {
        if self.engine.is_none() {
            return;
        }
        self.ask_about(ctx);
        if self.checks.contains_key(&key) {
            return;
        }
        let fit = self.fitting(&key);
        // Without the description there is no job yet, and `poll` comes back here when it is in.
        let look = self.look(&key, false, ctx, move |ask| {
            std::thread::scope(|scope| {
                let ask = &ask;
                let asked = fit.into_iter().map(|s| (s, scope.spawn(move || ask(s))));
                let asked: Vec<_> = asked.collect();
                let failed = |_| Err(STOPPED.into());
                let answers = asked.into_iter();
                let answers = answers.map(|(s, t)| (s, t.join().unwrap_or_else(failed)));
                answers.collect()
            })
        });
        if let Some(look) = look {
            self.checks.insert(key, look);
        }
    }

    /// The solvers that the engine is asked about for a plan, in the order in which they are offered.
    pub(super) fn fitting(&self, key: &Key) -> Vec<Solver> {
        let plan = self.plan_of(key);
        let fit = OFFERED.into_iter();
        fit.filter(|s| self.unfit(*s, plan).is_none()).collect()
    }

    /// The other solvers that help with a plan which the chosen one does not simply run.
    pub(super) fn others(&self, plan: &PlanRow) -> Vec<(Solver, &Assessment)> {
        let Some(key) = self.key_of(plan) else {
            return Vec::new();
        };
        let Some(chosen) = self.answer(&key, self.solver) else {
            return Vec::new();
        };
        let fit = self.fitting(&key).into_iter();
        fit.filter(|s| *s != self.solver)
            .filter_map(|s| {
                let other = self.answer(&key, s)?;
                let other = Some(other).filter(|a| helps((self.solver, chosen), (s, a)))?;
                Some((s, other.as_ref().ok()?))
            })
            .collect()
    }

    /// Whether the engine has said of every solver whether it can run a plan.
    pub(super) fn all_said(&self, key: &Key) -> bool {
        let mut fit = self.fitting(key).into_iter();
        fit.all(|s| self.answer(key, s).is_some())
    }

    /// Takes in what the engine said of the selected plan and the one an agent asks to run. A look at
    /// one the user has gone past is ended.
    pub(super) fn poll_checks(&mut self) {
        for look in self.checks.values_mut() {
            let stopped = |s| (s, Err(STOPPED.into()));
            look.job.poll_or(|| Solver::ALL.map(stopped).into());
        }
        let selected = self.key();
        let asked = self.agent.ask.as_ref().map(|a| &a.key);
        self.checks.retain(|k, look| {
            look.job.ready().is_some() || Some(k) == selected.as_ref() || Some(k) == asked
        });
    }

    /// The plan that has this input.
    fn plan_of(&self, key: &Key) -> Option<&PlanRow> {
        let mut plans = self.project.iter().flat_map(|p| &p.plans);
        plans.find(|p| matches!(&p.input, Input::Ready { path, .. } if *path == key.input))
    }

    /// Asks the engine about a plan, away from the window; `first` before what others wait for. A plan that needs files of its own for that has them only until the
    /// answer is in.
    pub(super) fn look<T: Send + 'static>(
        &self,
        key: &Key,
        first: bool,
        ctx: &egui::Context,
        answer: impl FnOnce(&(dyn Fn(Solver) -> Result<Assessment, String> + Sync)) -> T
        + Send
        + 'static,
    ) -> Option<Look<T>> {
        let engine = self.engine.clone()?;
        let about = self.description()?.clone();
        let runs = self.project.as_ref()?.runs_dir();
        let companions = match self.plan_of(key).map(|p| &p.input) {
            Some(Input::Ready { companions, .. }) => companions.clone(),
            _ => Companions::default(),
        };
        let Key {
            input,
            allowed,
            version,
            ..
        } = key.clone();
        Some(Look::start(ctx, move |wanted| {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = runs.join(format!(".check-{}-{n}", std::process::id()));
            let new = !runs.exists();
            let stage = OnceLock::new();
            let answer = answer(&|solver| {
                let _turn = turns::LOOKS
                    .turn(first, wanted)
                    .ok_or("nobody waits for this")?;
                let stage = stage.get_or_init(|| Stage::new(&input, &companions, &dir));
                let input = stage.as_ref().map_err(Clone::clone)?.input();
                let wanted = || wanted.strong_count() > 0;
                engine.assess_solver(input, &about, solver, version, &allowed, &wanted)
            });
            drop(stage);
            if new {
                // Only looking at a plan leaves nothing behind. One with runs in it stays.
                let _ = std::fs::remove_dir(&runs);
            }
            answer
        }))
    }

    /// What holds for each solver, once the engine has looked at a plan with all of them.
    pub(super) fn answers(&self, key: &Key) -> Option<Vec<(Solver, &Result<Assessment, String>)>> {
        let all = self.checks.get(key)?.job.ready()?.iter();
        all.map(|(s, _)| Some((*s, self.answer(key, *s)?)))
            .collect()
    }

    /// What the engine said of a plan and a solver when it was asked last.
    pub(super) fn answer(&self, key: &Key, solver: Solver) -> Option<&Result<Assessment, String>> {
        let all = self.checks.get(key).and_then(|look| {
            let mut answers = look.job.ready()?.iter();
            Some((look.asked, &answers.find(|(s, _)| *s == solver)?.1))
        });
        let one = self.looks.get(&(key.clone(), solver));
        let one = one.and_then(|look| Some((look.asked, look.job.ready()?)));
        let latest = all.into_iter().chain(one).max_by_key(|(asked, _)| *asked);
        latest.map(|(_, answer)| answer)
    }

    /// Keeps what the engine said of a plan and a solver, unless it was asked again since.
    pub(super) fn keep(
        &mut self,
        key: Key,
        solver: Solver,
        look: Look<Result<Assessment, String>>,
    ) {
        let place = (key, solver);
        let known = self.looks.get(&place);
        if known.is_none_or(|known| known.asked < look.asked) {
            self.looks.insert(place, look);
        }
    }

    /// Has the engine look at the ticked plans with the chosen solver, so that the list says which of
    /// them it can run. Runs that were asked for have looks of their own, which go first.
    pub(super) fn look_at_ticked(&mut self, ctx: &egui::Context) {
        for look in self.looks.values_mut() {
            look.job.poll_or(|| Err(STOPPED.into()));
        }
        let solver = self.solver;
        let mut wanted: Vec<Key> = Vec::new();
        if !self.hec_ras && self.before.is_none() && self.opening.is_none() {
            let plans = self.project.iter().flat_map(|p| &p.plans);
            let plans = plans.filter(|p| self.ticked.contains(&p.number));
            let plans = plans.filter(|p| self.unfit(solver, [*p]).is_none());
            wanted.extend(plans.filter_map(|p| self.key_of(p)));
        }
        self.looks.retain(|(k, s), look| {
            look.job.ready().is_some() || *s == solver && wanted.contains(k)
        });
        for key in wanted {
            let going = self.looks.values().filter(|l| l.job.ready().is_none());
            if going.count() >= turns::LOOKS.at_once {
                break;
            }
            // The selected plan is looked at with every solver anyway.
            if self.checks.contains_key(&key) || self.answer(&key, solver).is_some() {
                continue;
            }
            self.ask_about(ctx);
            let place = (key, solver);
            if !self.looks.contains_key(&place)
                && let Some(look) = self.look(&place.0, false, ctx, move |ask| ask(solver))
            {
                self.looks.insert(place, look);
            }
        }
    }

    /// The solvers that can run the selected plan as things are.
    pub(super) fn able(&self) -> Vec<Solver> {
        // A run belongs to the open project, which is about to be replaced.
        if self.opening.is_some() {
            return Vec::new();
        }
        let Some(key) = self.key() else {
            return Vec::new();
        };
        let able = self.answers(&key).into_iter().flatten();
        able.filter(|(s, _)| self.unfit(*s, self.plan()).is_none())
            .filter(|(_, a)| a.as_ref().is_ok_and(|a| a.supported))
            .map(|(s, _)| s)
            .collect()
    }

    /// Why a solver cannot be used for these plans, known without asking the engine about them.
    pub(super) fn unfit<'a>(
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
    pub(super) fn fit_solver(&mut self) {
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

    /// Whether a run of the plan can depart from HEC-RAS where a step does not converge, and be told
    /// not to. Only the steps of 2D areas are taken again.
    pub(super) fn can_follow(&self, p: &PlanRow) -> bool {
        self.description().is_some_and(|d| d.follow_ras) && p.two_d != Some(false)
    }

    pub(super) fn one_solver_only(&self) -> bool {
        let Some(key) = self.key() else { return false };
        let mut answers = self.answers(&key).into_iter().flatten();
        answers.any(|(_, a)| a.as_ref().is_ok_and(Assessment::one_solver_only))
    }

    /// A run with the input, version and permissions of `key`, which are the ones that were looked
    /// at. `None` when the plan has another input by now.
    pub(super) fn request(
        &self,
        plan: usize,
        solver: Solver,
        threads: usize,
        follow_ras: bool,
        key: &Key,
    ) -> Option<Request> {
        let project = self.project.as_ref()?;
        let row = project.plans.get(plan)?;
        let Input::Ready {
            path, companions, ..
        } = &row.input
        else {
            return None;
        };
        if *path != key.input {
            return None;
        }
        let about = self.description()?;
        Some(Request {
            engine: self.engine.clone()?,
            input: path.clone(),
            companions: companions.clone(),
            runs_dir: project.runs_dir(),
            notes: self.settings.attempts(),
            plan: row.number.clone(),
            choice: Choice {
                solver,
                version: key.version,
                opt_in: about.grants(solver, &key.allowed),
                follow_ras: follow_ras && self.can_follow(row),
            },
            threads,
            progress: about.progress,
        })
    }

    /// What the engine says about this plan: for the chosen solver, then for each of them.
    pub(super) fn solvers(&mut self, ui: &mut Ui, ctx: &egui::Context) {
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
        // The engine is not asked about a solver that is known not to apply.
        let unfit = self.unfit(self.solver, self.plan()).map(Err);
        let answer = unfit.or_else(|| self.answer(&key, self.solver).cloned());
        self.answer_detail(ui, &key, answer.as_ref(), ctx);
        // None is marked while HEC-RAS is what runs plans.
        let mut solver = (!self.hec_ras).then_some(self.solver);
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
                            ui.radio_value(&mut solver, Some(s), label)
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
                                        ui.colored_label(warn(ui), "Needs your permission")
                                            .on_hover_text(o.names().join("\n"));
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
        if let Some(solver) = solver {
            self.solver = solver;
            self.hec_ras = false;
        }
    }

    /// Why the chosen solver can or cannot run the plan, and what can be done about it.
    pub(super) fn answer_detail(
        &mut self,
        ui: &mut Ui,
        key: &Key,
        answer: Option<&Result<Assessment, String>>,
        ctx: &egui::Context,
    ) {
        let allowed = &key.allowed;
        let mut set = None;
        if !allowed.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(warn(ui), "Allowed for this plan, for testing only.")
                    .on_hover_text(allowed.names().join("\n"));
                if ui.button("Withdraw").clicked() {
                    set = Some(OptIn::default());
                }
            });
        }
        let stuck = |a: &Assessment| !a.supported && a.opt_in.is_none();
        let plan = self.plan().filter(|_| match answer {
            Some(Ok(a)) => stuck(a),
            Some(Err(_)) => true,
            None => false,
        });
        let old = plan.and_then(|p| Some((p.clone(), old_files(p)?)));
        if let Some((plan, why)) = &old {
            ui.colored_label(bad(ui), why);
            self.make_button(ui, plan, ctx);
        }
        match answer {
            None => {}
            Some(Err(e)) if old.is_some() => {
                ui.collapsing("Details", |ui| ui.label(e));
            }
            Some(Err(e)) => {
                ui.colored_label(bad(ui), e);
            }
            Some(Ok(a)) => {
                if !a.supported {
                    ui.colored_label(
                        bad(ui),
                        if a.opt_in.is_some() {
                            "This solver needs your permission to run this plan:"
                        } else {
                            "This solver cannot run this plan:"
                        },
                    );
                    refusal_list(ui, a);
                }
                if let Some(need) = &a.opt_in {
                    ui.label(
                        "Results with this are not shown to match HEC-RAS. Compare them with HEC-RAS \
                         before you rely on them.",
                    );
                    let button = ui.button("Allow it for this plan");
                    if button.on_hover_text(need.names().join("\n")).clicked() {
                        let mut more = allowed.clone();
                        more.add(need);
                        set = Some(more);
                    }
                }
                if stuck(a) {
                    self.other_ways(ui, old.is_none(), ctx);
                } else if !a.supported {
                    self.other_solver(ui, false);
                }
                for f in &a.not_compared {
                    let what = refusals::in_words(std::slice::from_ref(&f.key));
                    let text = format!("{what} Results with this: {}.", f.detail);
                    ui.colored_label(warn(ui), text).on_hover_text(&f.key);
                }
                left_out(ui, "Will be left out", &a.omitted);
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
            let plan = self.plan().map(|p| p.number.clone());
            self.allowed.extend(plan.map(|p| (p, set)));
            self.check_selected(ctx);
        }
    }

    /// Offers what can run the selected plan when the chosen solver cannot. `look` is whether it also
    /// offers to look for HEC-RAS again, which the offer to prepare the plan does too.
    pub(super) fn other_ways(&mut self, ui: &mut Ui, look: bool, ctx: &egui::Context) {
        let leads = self.plan().is_some_and(|p| self.lead(p) == Lead::Another);
        if self.other_solver(ui, leads) {
            return;
        }
        let hec_ras = self.tools(ctx).map(|t| t.problem(Task::Compute));
        ui.horizontal_wrapped(|ui| match hec_ras {
            Some(None) if !self.hec_ras => {
                ui.label("HEC-RAS can run it.");
                self.hec_ras = ui.add(button("Use HEC-RAS", leads)).clicked();
            }
            Some(Some(why)) => {
                ui.label(format!("Only HEC-RAS can run it. {why}."));
                if look && ui.button("Look for HEC-RAS again").clicked() {
                    self.make.look_again();
                }
            }
            _ => {}
        });
    }

    /// Offers the engine's other solvers for the selected plan. Whether there is one.
    fn other_solver(&mut self, ui: &mut Ui, leads: bool) -> bool {
        // A choice belongs to the open project, which is about to be replaced.
        let plan = self.plan().filter(|_| self.opening.is_none());
        let others = plan.map(|p| self.others(p)).unwrap_or_default();
        if others.is_empty() {
            return false;
        }
        let (offered, need): (Vec<Solver>, Vec<bool>) =
            others.iter().map(|(s, a)| (*s, needs(a).is_some())).unzip();
        ui.horizontal_wrapped(|ui| {
            let pick = &mut self.instead;
            let at = offered.iter().position(|s| s == pick).unwrap_or(0);
            ui.label(if need[at] {
                "Another solver can run it with your permission:"
            } else {
                "Another solver can run it:"
            });
            solver_list(ui, "on the page", pick, &offered, |s| s.flag().into());
            let use_it = button(&format!("Use {}", pick.flag()), leads);
            if ui.add(use_it).clicked() {
                self.solver = *pick;
                self.hec_ras = false;
            }
        });
        true
    }
}

/// Explains a refusal or failure when an old HEC-RAS wrote the plan's files.
pub(super) fn old_files(plan: &PlanRow) -> Option<String> {
    let by = &plan.written_by;
    refusals::too_old(by).then(|| {
        format!(
            "HEC-RAS {by} wrote this plan's files. The engine needs them from 6.6 or later. Prepare \
             them again?"
        )
    })
}

/// What stops a plan, or needs a permission, in sentences. The engine's own words are in the
/// details.
pub(super) fn refusal_list(ui: &mut Ui, a: &Assessment) {
    for reason in refusals::reasons(&a.blocking) {
        ui.label(format!("• {reason}"));
    }
    for known in &a.differs {
        ui.colored_label(warn(ui), format!("Compared with HEC-RAS: {known}"));
    }
    let said: Vec<&Feature> = a.blocking.iter().chain(&a.cleared_too).collect();
    details(ui, &said);
}

/// Outputs a plan does without. One that every plan does without is no warning.
pub(super) fn left_out(ui: &mut Ui, how: &str, omitted: &[Omission]) {
    for o in omitted {
        let text = format!("{how}: {}", o.what);
        let label = if o.usual {
            ui.small(text)
        } else {
            ui.colored_label(warn(ui), text)
        };
        if !o.detail.is_empty() {
            label.on_hover_text(&o.detail);
        }
    }
}

/// What the engine said, in its own words.
pub(super) fn details(ui: &mut Ui, said: &[&Feature]) {
    ui.collapsing("Details", |ui| {
        for f in said {
            ui.label(format!("{}: {}", f.key, f.detail));
        }
    });
}

/// Questions to the engine about a plan. When this is dropped, those that still wait their turn are
/// never put, and the others end.
pub(super) struct Look<T> {
    pub(super) job: Job<T>,
    _wanted: Arc<()>,
    /// Which of all looks it is. Of two answers the one that was asked for later holds.
    pub(super) asked: usize,
}

impl<T: Send + 'static> Look<T> {
    /// Asks away from the window. What `ask` is given lasts as long as somebody waits for the answer.
    pub(super) fn start(
        ctx: &egui::Context,
        ask: impl FnOnce(&Weak<()>) -> T + Send + 'static,
    ) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let asked = NEXT.fetch_add(1, Ordering::Relaxed);
        let wanted = Arc::new(());
        let still = Arc::downgrade(&wanted);
        let job = Job::start(ctx, move || ask(&still));
        Self {
            job,
            _wanted: wanted,
            asked,
        }
    }

    /// One that is over.
    pub(super) fn done(answer: T, asked: usize) -> Self {
        Self {
            job: Job::Ready(answer),
            _wanted: Arc::default(),
            asked,
        }
    }
}

/// What the engine is asked about.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Key {
    pub(super) input: PathBuf,
    /// Which reading of the project it is about. After another one there can be other files at the
    /// same place.
    pub(super) read: u64,
    /// The unqualified features allowed for it.
    pub(super) allowed: OptIn,
    /// The HEC-RAS version to run it as.
    pub(super) version: Option<Version>,
}

impl Key {
    pub(super) fn same_files(&self, other: &Self) -> bool {
        (&self.input, self.read) == (&other.input, other.read)
    }
}

/// What is said when a look at a plan broke down.
pub(super) const STOPPED: &str = "the check stopped unexpectedly";

/// Each solver's answer about an input.
pub(super) type Answers = Vec<(Solver, Result<Assessment, String>)>;

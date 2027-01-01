//! What the engine says about plans: which solvers can run them, and what stops them.

use super::plans::Lead;
use super::*;
use ras_gui_core::engine::{Feature, Omission};
use ras_gui_core::native::Task;
use ras_gui_core::project::Companions;
use ras_gui_core::refusals;
use ras_gui_core::stage::contents;
use ras_gui_core::turns;
use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::io::Read as _;
use std::sync::{Arc, LazyLock, OnceLock, Weak};

/// Hashes the engine executable bytes so an in-place replacement is never treated as unchanged.
pub(super) fn engine_file_hash(path: &Path) -> Option<u64> {
    static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = KEY.build_hasher();
    let mut buf = vec![0u8; 1 << 16];
    let mut len = 0u64;
    loop {
        match file.read(&mut buf) {
            Ok(0) => {
                hasher.write_u64(len);
                return Some(hasher.finish());
            }
            Ok(n) => {
                hasher.write(&buf[..n]);
                len += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// The solvers in the order in which they are offered in place of another: faer is quick with most
/// plans and runs on every computer.
pub(super) const OFFERED: [Solver; 5] = [
    Solver::Faer,
    Solver::Mkl,
    Solver::Amg,
    Solver::GpuAmg,
    Solver::GpuAmgVram,
];

/// What the engine says of a plan with a solver. An error is no refusal: it says nothing of the plan.
pub(super) type Said = Result<Assessment, String>;

/// The permission with which a solver would run a plan that it refuses.
pub(super) fn needs(a: &Assessment) -> Option<&OptIn> {
    a.opt_in.as_ref().filter(|_| !a.supported)
}

/// What is said by a solver that runs the plan, if need be with a permission.
pub(super) fn runs(said: &Said) -> Option<&Assessment> {
    let said = said.as_ref().ok();
    said.filter(|a| a.supported || a.opt_in.is_some())
}

/// Whether no solver takes a plan because of the HEC-RAS version that made its files, by what has
/// been said of it so far.
pub(super) fn of_version<'a>(by: &str, mut said: impl Iterator<Item = &'a Said> + Clone) -> bool {
    let of_version = |s: &Said| match s {
        Ok(a) => refusals::of_version(by, &a.blocking),
        Err(_) => refusals::too_old(by),
    };
    !said.clone().any(|s| runs(s).is_some()) && said.any(of_version)
}

/// The refusal of a solver that is known not to fit a plan. The engine has no words for it.
pub(super) fn unfit_answer(detail: String) -> Said {
    Ok(Assessment::refused(Feature {
        key: String::new(),
        detail,
        support: "refused".into(),
    }))
}

/// A solver in a list to pick from, with what to pick it for.
pub(super) fn solver_text(name: String, solver: Solver) -> (RichText, RichText) {
    let hint = RichText::new(solver.hint()).small().weak();
    (RichText::new(name), hint)
}

/// Plans by number, the first of them when there are many.
pub(super) fn names(all: &[String]) -> String {
    match all {
        [a, b, _, _, _, ..] => format!("{a}, {b} and {} more", all.len() - 2),
        _ => all.join(", "),
    }
}

/// Adds a plan to those of which the same is said.
pub(super) fn group(groups: &mut Vec<(String, Vec<String>)>, text: String, plan: String) {
    match groups.iter_mut().find(|(t, _)| *t == text) {
        Some((_, plans)) if plans.contains(&plan) => {}
        Some((_, plans)) => plans.push(plan),
        None => groups.push((text, vec![plan])),
    }
}

/// After a full stop, rather than after a plan number or “With it,”.
pub(super) fn sentence(a: &Assessment) -> String {
    let mut text = consequence(a);
    text[..1].make_ascii_uppercase();
    text
}

/// What the permission that a plan needs means for its results.
pub(super) fn consequence(a: &Assessment) -> String {
    let (mut known, mut unknown): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for key in needs(a).iter().flat_map(|need| &need.keys) {
        let found = a.differs.iter().find(|(k, _)| k == key);
        let found = found.filter(|(_, what)| !what.starts_with("not yet compared"));
        let (all, text) = match found {
            Some((_, what)) => (&mut known, what.clone()),
            None => (&mut unknown, refusals::in_words(std::slice::from_ref(key))),
        };
        if !all.contains(&text) {
            all.push(text);
        }
    }
    let mut text = "results may differ from HEC-RAS.".to_owned();
    if !known.is_empty() {
        text += &format!(" In tests on other models: {}.", known.join("; "));
    }
    if !unknown.is_empty() {
        text += &format!(" Never compared: {}", unknown.join(" "));
    }
    text
}

/// Why plans cannot simply be run, folded: each reason once, with the plans it holds for, and then
/// the engine's own words. `said` has the plan, or nothing where it is clear, and what comes before
/// its reasons.
pub(super) fn why(ui: &mut Ui, titles: &[String], said: &[(String, String, &Said)]) {
    ui.collapsing("Why?", |ui| {
        let (mut reasons, mut own) = (Vec::new(), Vec::new());
        for (plan, with, said) in said {
            let mut add = |text: String| group(&mut reasons, format!("{with}{text}"), plan.clone());
            match said {
                Ok(a) => {
                    refusals::reasons(&a.blocking).into_iter().for_each(add);
                    let all = a.blocking.iter().chain(&a.cleared_too);
                    for f in all.filter(|f| !f.key.is_empty()) {
                        group(&mut own, format!("{}: {}", f.key, f.detail), plan.clone());
                    }
                }
                Err(e) => add(e.clone()),
            }
        }
        for title in titles {
            ui.label(title);
        }
        let of = |plans: &[String]| match plans.join(", ") {
            none if none.is_empty() => none,
            plans => format!(" ({plans})"),
        };
        for (text, plans) in reasons {
            ui.label(format!("• {text}{}", of(&plans)));
        }
        for (text, plans) in own {
            ui.weak(format!("{text}{}", of(&plans)));
        }
    });
}

/// Whether to offer a solver for a plan that the chosen one does not simply run, by what the engine
/// says of both. Where each needs a permission, one that comes before the chosen one is a help when
/// its results were found to be otherwise off from those of HEC-RAS.
pub(super) fn helps(
    (chosen, said): (Solver, Option<&Said>),
    (other, its): (Solver, &Said),
) -> bool {
    let Ok(its) = its else { return false };
    let place = |solver| OFFERED.iter().position(|s| *s == solver);
    its.supported
        || needs(its).is_some()
            && said.and_then(|s| s.as_ref().ok()).is_none_or(|a| {
                needs(a).is_none() || place(other) < place(chosen) && a.differs != its.differs
            })
}

impl App {
    pub(super) fn description(&self) -> Option<&Description> {
        self.about.as_ref()?.ready()?.as_ref().ok()
    }

    /// The selected plan's input.
    pub(super) fn key(&self) -> Option<Key> {
        self.key_of(self.plan()?)
    }

    pub(super) fn key_of(&self, plan: &PlanRow) -> Option<Key> {
        self.check_key(plan, false)
    }
    pub(super) fn check_key(&self, plan: &PlanRow, prepared: bool) -> Option<Key> {
        let Input::Ready { path, .. } = &plan.input else {
            return None;
        };
        Some(Key {
            input: path.clone(),
            read: self.read,
            allowed: OptIn::default(),
            version: Version::ALL
                .into_iter()
                .find(|v| prepared && v.release() == plan.written_by)
                .or_else(|| self.version_for(plan)),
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
        if let Some(key) = self.key()
            && !self.agent.verifying(&key)
        {
            self.check(key, ctx);
        }
    }

    /// Forgets what the engine said. The project was read again, or the engine is another one.
    pub(super) fn forget_answers(&mut self) {
        self.read += 1;
        self.checks.clear();
        self.looks.clear();
        self.agent.ask_verify = None;
        self.forget_early();
    }

    /// Asks anew for whoever waits for an answer. Whether files are others than before cannot be told
    /// from their size and time.
    pub(super) fn look_at_new_files(&mut self, ctx: &egui::Context) {
        self.forget_keeping_agent(ctx);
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
        let chosen = self.answer(&key, self.solver);
        let fit = self.fitting(&key).into_iter();
        fit.filter(|s| *s != self.solver)
            .filter_map(|s| {
                let other = self.answer(&key, s)?;
                let other = Some(other).filter(|a| helps((self.solver, chosen), (s, a)))?;
                Some((s, other.as_ref().ok()?))
            })
            .collect()
    }

    /// Whether the engine has refused a plan with every solver that fits it. One that could not be
    /// checked, or is not yet, may still run it.
    pub(super) fn none_runs(&self, key: &Key) -> bool {
        let refuses = |said: &Said| said.is_ok() && runs(said).is_none();
        let fit = self.fitting(key);
        // Where none fits, none was asked.
        !fit.is_empty()
            && fit
                .iter()
                .all(|s| self.answer(key, *s).is_some_and(refuses))
    }

    /// Whether no solver takes a plan because of the HEC-RAS version that made its files, as far as
    /// is known.
    pub(super) fn preprocessed_by_another(&self, plan: &PlanRow) -> bool {
        let Some(key) = self.key_of(plan) else {
            return false;
        };
        let fit = self.fitting(&key);
        let said = fit.iter().filter_map(|s| self.answer(&key, *s));
        of_version(&plan.written_by, said)
    }

    /// Keep unfinished checks only while a page, an approved run or the agent needs them.
    pub(super) fn poll_checks(&mut self) {
        for look in self.checks.values_mut() {
            let stopped = |s| (s, Err(STOPPED.into()));
            look.job.poll_or(|| Solver::ALL.map(stopped).into());
        }
        let plans = self.project.iter().flat_map(|p| &p.plans);
        let validate = self
            .validation
            .plan
            .filter(|_| self.mode == super::Mode::Validate);
        let batch = self.batch.as_ref().map(|b| &b.plan);
        let plan = plans
            .enumerate()
            .filter(|(i, p)| Some(*i) == validate || Some(&p.number) == batch);
        let mut wanted: Vec<_> = plan.filter_map(|(_, p)| self.check_key(p, true)).collect();
        wanted.extend(self.key());
        wanted.extend(self.agent.ask.as_ref().map(|a| a.key.clone()));
        self.checks
            .retain(|k, look| look.job.ready().is_some() || wanted.contains(k));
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
        let engine_hash = Arc::new(OnceLock::new());
        let record_engine = engine_hash.clone();
        let mut look = Look::start(ctx, move |wanted| {
            let stage = OnceLock::new();
            let answer = answer(&|solver| {
                let _turn = turns::LOOKS
                    .turn(first, wanted)
                    .ok_or("nobody waits for this")?;
                // First, so that no answer is about later contents than these.
                let (seen, stage) = stage.get_or_init(|| {
                    let _ = record_engine.set(engine_file_hash(&engine.exe));
                    let seen = contents(&input, &companions);
                    (seen, Stage::for_look(&input, &companions, &runs))
                });
                let input = stage.as_ref().map_err(Clone::clone)?.input();
                let wanted = || wanted.strong_count() > 0;
                let said = engine.assess_solver(input, &about, solver, version, &allowed, &wanted);
                said.map(|a| Assessment {
                    looked_at: Some(*seen),
                    ..a
                })
            });
            drop(stage);
            answer
        });
        look.engine_hash = engine_hash;
        Some(look)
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
            if self.checks.contains_key(&key)
                || self.answer(&key, solver).is_some()
                || self.agent.verifying(&key)
            {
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

    /// The solvers that can run the selected plan, if need be with a permission.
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
            .filter(|(_, said)| runs(said).is_some())
            .map(|(s, _)| s)
            .collect()
    }

    /// Why a solver cannot be used for any of these plans, known without asking the engine about them.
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
            let mut plans = plans.into_iter().peekable();
            if plans.peek().is_some() && plans.all(|p| p.two_d == Some(false)) {
                return Some("Only for 2D flow areas".into());
            }
        }
        let problem = about.gpu_plugin_problem.as_ref();
        let problem = problem.filter(|_| info.needs_gpu_plugin)?;
        Some(format!("The CUDA plugin does not load: {problem}"))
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
    /// at, and only if the files still hold what they did then. `seen` is what the engine said of them.
    /// `None` when the plan has another input by now.
    pub(super) fn request(
        &self,
        plan: usize,
        solver: Solver,
        threads: usize,
        follow_ras: bool,
        key: &Key,
        seen: Option<&Assessment>,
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
            reports: seen.and_then(|a| about.reports(&a.features)),
            looked_at: seen.and_then(|a| a.looked_at),
            approved: None,
        })
    }

    /// What the engine says about this plan: for the chosen solver, then for each of them.
    pub(super) fn solvers(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if self.engine.is_none() {
            // Whoever runs plans with HEC-RAS needs none, and the button at the top names HEC-RAS.
            if !self.hec_ras {
                ui.label("The Fast Unsteady Engine was not found. Press “Engine not found” at the top to choose it.");
            }
            return;
        }
        if let Some(Err(e)) = self.about.as_ref().and_then(Job::ready) {
            look::says(ui, Tone::Bad, e);
            return;
        }
        let Some(key) = self.key() else { return };
        let about = self.description().cloned();
        // The engine is not asked about a solver that is known not to apply.
        let [gone, _] = self.gone();
        // None is marked while HEC-RAS is what runs plans.
        let marked = !self.hec_ras && gone.is_none();
        let unfit = gone.or_else(|| self.unfit(self.solver, self.plan()));
        let answer = unfit.map(Err);
        let answer = answer.or_else(|| self.answer(&key, self.solver).cloned());
        self.answer_detail(ui, &key, answer.as_ref(), ctx);
        let mut picked = None;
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
                        let unfit = self.unfit(s, self.plan());
                        ui.add_enabled_ui(unfit.is_none(), |ui| {
                            let item = ui
                                .radio(marked && self.solver == s, s.label())
                                .on_hover_text(s.about())
                                .on_disabled_hover_text(unfit.as_deref().unwrap_or_default());
                            if item.clicked() {
                                picked = Some(Chosen::Solver(s));
                            }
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
                                    look::says(ui, Tone::Bad, "Could not be checked");
                                }
                                Some(Ok(a)) if a.supported => {
                                    look::says(ui, Tone::Good, "Can run this plan");
                                }
                                Some(Ok(a)) => match &a.opt_in {
                                    Some(o) => {
                                        look::says(ui, Tone::Warn, "Needs your permission")
                                            .on_hover_text(o.names().join("\n"));
                                    }
                                    None => {
                                        look::says(ui, Tone::Bad, "Cannot run this plan");
                                    }
                                },
                            }
                        }
                        ui.end_row();
                    }
                });
        });
        if let Some(choice) = picked {
            self.choose(choice, ctx);
        }
    }

    /// Why the chosen solver cannot simply run the plan, and what a run leaves out.
    fn answer_detail(
        &mut self,
        ui: &mut Ui,
        key: &Key,
        answer: Option<&Said>,
        ctx: &egui::Context,
    ) {
        let Some(said) = answer else { return };
        if !said.as_ref().is_ok_and(|a| a.supported) {
            why(ui, &[], &[(String::new(), String::new(), said)]);
        }
        let old = self.plan().is_some_and(|p| self.preprocessed_by_another(p));
        if !old && self.none_runs(key) {
            self.other_ways(ui, true, ctx);
        }
        let Ok(a) = said else { return };
        for f in &a.not_compared {
            let what = refusals::in_words(std::slice::from_ref(&f.key));
            let text = format!("{what} Results with this: {}.", f.detail);
            look::says(ui, Tone::Warn, text).on_hover_text(&f.key);
        }
        left_out(ui, "Will be left out", &a.omitted);
        ui.collapsing(format!("All {} features checked", a.features.len()), |ui| {
            egui::Grid::new("features")
                .num_columns(3)
                .striped(true)
                .show(ui, |ui| {
                    for f in &a.features {
                        let tone = match f.support == "refused" {
                            true => Tone::Bad,
                            false => Tone::Good,
                        };
                        look::says(ui, tone, &f.support);
                        ui.label(RichText::new(&f.key).monospace());
                        ui.label(&f.detail);
                        ui.end_row();
                    }
                });
        });
    }

    /// Offers HEC-RAS for the selected plan when no solver can run it. `look` is whether it also
    /// offers to look for HEC-RAS again, which the offer to prepare the plan does too.
    pub(super) fn other_ways(&mut self, ui: &mut Ui, look: bool, ctx: &egui::Context) {
        let leads = self.plan().is_some_and(|p| self.lead(p) == Lead::Another);
        let hec_ras = self.tools(ctx).map(|t| t.problem(Task::Compute));
        ui.horizontal_wrapped(|ui| match hec_ras {
            Some(None) if !self.hec_ras => {
                ui.label(match self.native_problem() {
                    // The button leads to the list of the versions.
                    Some(gone) => format!("Only HEC-RAS can run it. {gone}."),
                    None => "HEC-RAS can run it.".into(),
                });
                if button(ui, true, "Use HEC-RAS", leads).clicked() {
                    self.choose(Chosen::HecRas, ctx);
                }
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
}

/// What stops a plan, or needs a permission, in sentences. The engine's own words are in the
/// details.
pub(super) fn refusal_list(ui: &mut Ui, a: &Assessment) {
    for reason in refusals::reasons(&a.blocking) {
        ui.label(format!("• {reason}"));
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
            look::says(ui, Tone::Warn, text)
        };
        if !o.detail.is_empty() {
            label.on_hover_text(&o.detail);
        }
    }
}

/// What the engine said, in its own words.
pub(super) fn details(ui: &mut Ui, said: &[&Feature]) {
    ui.collapsing("Why?", |ui| {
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
    /// Hash of the engine executable bytes when this look ran.
    pub(super) engine_hash: Arc<OnceLock<Option<u64>>>,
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
            engine_hash: Arc::new(OnceLock::new()),
        }
    }

    /// One that is over.
    pub(super) fn done(answer: T, asked: usize) -> Self {
        Self {
            job: Job::Ready(answer),
            _wanted: Arc::default(),
            asked,
            engine_hash: Arc::new(OnceLock::new()),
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
    /// The unqualified features an agent asks to have allowed. The person allows them in the question
    /// before a run, for that run only.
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

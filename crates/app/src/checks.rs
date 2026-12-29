//! What the engine says about plans: which solvers can run them, and what stops them.

use super::*;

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
            allowed: self.allowed.get(path).cloned().unwrap_or_default(),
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

    /// Asks the engine what it can do, then about the selected plan. Each is asked once.
    pub(super) fn check_selected(&mut self, ctx: &egui::Context) {
        if let Some(key) = self.key() {
            self.check(key, ctx);
        }
    }

    pub(super) fn check(&mut self, key: Key, ctx: &egui::Context) {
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
    pub(super) fn look<T: Send + 'static>(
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

    pub(super) fn answers(&self, key: &Key) -> Option<&Answers> {
        self.checks.get(key)?.ready()
    }

    pub(super) fn answer(&self, key: &Key, solver: Solver) -> Option<&Result<Assessment, String>> {
        let mut answers = self.answers(key)?.iter();
        answers.find(|(s, _)| *s == solver).map(|(_, a)| a)
    }

    /// The solvers that can run the selected plan as things are.
    pub(super) fn able(&self) -> Vec<Solver> {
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

    pub(super) fn one_solver_only(&self) -> bool {
        let answers = self.key().and_then(|k| self.answers(&k));
        let mut answers = answers.into_iter().flatten();
        answers.any(|(_, a)| a.as_ref().is_ok_and(Assessment::one_solver_only))
    }

    /// A run with the version and permissions of `key`, which are the ones that were looked at.
    pub(super) fn request(
        &self,
        plan: usize,
        solver: Solver,
        threads: usize,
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
        let answer = self.answer(&key, self.solver).cloned();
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
        if let Some(solver) = solver {
            self.solver = solver;
            self.hec_ras = false;
        }
    }

    /// Why the chosen solver can or cannot run the plan, and the permission that would admit it.
    pub(super) fn answer_detail(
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
}

/// What the engine is asked about.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Key {
    pub(super) input: PathBuf,
    /// The unqualified features allowed for it.
    pub(super) allowed: OptIn,
    /// The HEC-RAS version to run it as.
    pub(super) version: Option<Version>,
}

/// Each solver's answer about an input.
pub(super) type Answers = Vec<(Solver, Result<Assessment, String>)>;

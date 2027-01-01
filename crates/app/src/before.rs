//! Has the engine look at every plan before a run starts, so none is started only to be refused, and
//! asks what is to run those the chosen solver does not take.

use super::checks::{OFFERED, STOPPED, Said, solver_text, unfit_answer, why};
use super::checks::{consequence, group, helps, names, needs, of_version, runs};
use super::look::{self, Tone, primary};
use super::{App, Job, Key, Look, Notice};
use eframe::egui::{self, Ui};
use ras_gui_core::engine::{Assessment, Request, Solver, Version};
use ras_gui_core::native::{NativeRun, Task, Texts};
use ras_gui_core::project::{Companions, Input, PlanRow};
use ras_gui_core::stage::contents;
use ras_gui_core::turns;

/// What the engine says of a plan: with the chosen solver, and with others when that one does not
/// simply run it.
pub(super) type Answer = Vec<(Solver, Said)>;

/// What runs a plan in place of the chosen solver.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum With {
    Solver(Solver),
    HecRas,
}

/// What becomes of a plan when the question's button is pressed.
enum Way<'a> {
    /// With what the engine said of it. Where that asks for a permission, the button gives it.
    Run(Solver, &'a Assessment),
    /// Preprocessed first, and then looked at again.
    Preprocess,
    HecRas,
}

/// One plan to be run with one solver. Both stay what they were when the run was asked for, and so
/// does the version in `key`.
struct Row {
    plan: String,
    title: String,
    written_by: String,
    solver: Solver,
    key: Option<Key>,
    version: Option<Version>,
    companions: Companions,
    /// Why the solver does not fit the plan, so that the engine is not asked about it.
    unfit: Option<String>,
    /// What was said before of it with the solver, when that one simply runs it.
    known: Option<Assessment>,
    look: Option<Look<(Answer, Texts)>>,
    answer: Option<Answer>,
    /// What it comes from in the model, as it was when the engine looked at it.
    texts: Texts,
    /// Whether that was changed after the person had said yes.
    changed: bool,
    /// Why it could not be preprocessed just now.
    stopped: Option<String>,
    /// The default for this plan when the question offers Pre-compute.
    prepare: Option<Version>,
    /// An alternative to the page's release, or a choice in the list, must be used exactly.
    exact: Option<Version>,
    /// The release that was to preprocess it, when that is not installed.
    absent: Option<Version>,
}

impl Row {
    fn said(&self, solver: Solver) -> Option<&Said> {
        let mut all = self.answer.iter().flatten();
        all.find(|(s, _)| *s == solver).map(|(_, said)| said)
    }

    fn ready(&self) -> bool {
        let said = self.said(self.solver);
        said.is_some_and(|s| s.as_ref().is_ok_and(|a| a.supported))
    }

    /// What the engine says of it with a solver that runs it, if need be with a permission.
    fn runs(&self, solver: Solver) -> Option<&Assessment> {
        self.said(solver).and_then(runs)
    }

    /// Whether another HEC-RAS version has to preprocess it before a solver takes it.
    fn old(&self) -> bool {
        let said = self.answer.iter().flatten().map(|(_, said)| said);
        let again = self.stopped.is_none() || self.absent.is_some();
        again && (self.key.is_none() || of_version(&self.written_by, said))
    }

    /// Has the engine look at it again.
    fn look_again(&mut self) {
        (self.look, self.answer) = (None, None);
    }

    /// How it stands with the solver it is to be run with.
    fn state(&self, several: bool) -> String {
        if let Some(release) = self.absent.filter(|_| !self.ready()) {
            return format!("HEC-RAS {} is not installed", release.release());
        }
        if let Some(why) = self.stopped.as_ref().filter(|_| !self.ready()) {
            return format!("Pre-compute stopped: {}", first_reason(why));
        }
        if self.key.is_none() {
            return "not prepared yet".into();
        }
        if self.old() {
            return format!("preprocessed with {}", self.written_by);
        }
        // Among several solvers of one plan the line begins with their names.
        let with = match several {
            true => String::new(),
            false => format!(" with {}", self.solver.in_words()),
        };
        match self.said(self.solver) {
            Some(Err(_)) | None => format!("could not be checked{with}"),
            Some(Ok(a)) if a.supported => format!("ready{with}{}", self.version()),
            Some(Ok(a)) if needs(a).is_some() => format!("needs your permission{with}"),
            Some(Ok(_)) if several || !self.refused() => format!("can't run{with}"),
            Some(Ok(_)) => "can't run with any solver".into(),
        }
    }

    fn version(&self) -> String {
        let version = self.version.map(|v| format!(" as {}", v.release()));
        version.unwrap_or_default()
    }

    /// Whether the engine has refused it with each of its solvers. One that could not be checked may
    /// still run it.
    fn refused(&self) -> bool {
        let mut all = self.answer.iter().flatten();
        all.all(|(_, said)| {
            said.as_ref()
                .is_ok_and(|a| !a.supported && needs(a).is_none())
        })
    }
}

pub(super) struct Direct {
    task: Task,
    plans: Vec<String>,
    read: Job<Texts>,
    start_button: super::agent::AllowButton,
}

/// Runs that were asked for and have not started.
pub(super) struct Before {
    direct: Option<Direct>,
    keep_mesh: Option<bool>,
    pub(super) compare: Option<Box<super::validation::Batch>>,
    rows: Vec<Row>,
    threads: usize,
    follow_ras: bool,
    /// Whether the runs are of several solvers, to compare them. None stands in for another then.
    several: bool,
    /// Whether the question is open. The engine has looked at all of them then.
    open: bool,
    /// Whether nothing starts without the question. It was open already, and something is not any
    /// more as it said.
    ask: bool,
    /// Whether the yes to these runs was given with the one to preprocess them.
    agreed: bool,
    /// Whether the model still is what the question was about, once its button was pressed.
    pressed: Option<Job<bool>>,
    /// What the question said when its button was pressed, if the project was read again since.
    approved: Vec<(Answer, Texts)>,
    /// Whether the project is to be read again first, because it is not.
    reread: bool,
    /// What runs the plans that the chosen solver does not take.
    with: With,
    /// Whether HEC-RAS can be used here.
    native: bool,
    /// A version picked in the question overrides the defaults of all plans being prepared.
    version: Option<Version>,
    /// The height of what is below the part that is scrolled.
    below: f32,
}

impl Before {
    /// What the button does with a plan. What the question says is read from here too.
    fn way<'a>(&self, row: &'a Row) -> Option<Way<'a>> {
        if row.ready() || self.several {
            return Some(Way::Run(row.solver, row.runs(row.solver)?));
        }
        if self.preprocessed(row) {
            return Some(Way::Preprocess);
        }
        match self.with {
            With::Solver(s) => row.runs(s).map(|a| Way::Run(s, a)),
            With::HecRas => self.native.then_some(Way::HecRas),
        }
    }

    fn preprocessed(&self, row: &Row) -> bool {
        row.prepare.is_some() && row.old()
    }

    /// The plans that something else than the chosen solver may run.
    fn others(&self) -> impl Iterator<Item = &Row> + Clone {
        let rows = self.rows.iter().filter(|_| !self.several);
        rows.filter(|r| !r.ready() && !self.preprocessed(r))
    }

    /// The solvers to pick from for them, in the order in which they are offered.
    fn offered(&self) -> Vec<Solver> {
        let runs = |s: &Solver| self.others().any(|r| r.runs(*s).is_some());
        OFFERED.into_iter().filter(runs).collect()
    }

    /// The first solver that is a help, or else the chosen one if a permission is all it needs.
    /// HEC-RAS only when no solver is left.
    fn first(&self) -> With {
        let offered = self.offered();
        let help = |s: &&Solver| {
            self.others().any(|r| {
                let its = r.said(**s).filter(|_| **s != r.solver);
                its.is_some_and(|its| helps((r.solver, r.said(r.solver)), (**s, its)))
            })
        };
        let chosen = |s: &&Solver| self.rows.iter().any(|r| r.solver == **s);
        let first = offered.iter().find(help);
        let first = first.or(offered.iter().find(chosen)).or(offered.first());
        first.map_or(With::HecRas, |s| With::Solver(*s))
    }

    /// Whether a plan is run once it is preprocessed.
    pub(super) fn runs_later(&self, plan: &str) -> bool {
        self.agreed && self.contains(plan)
    }

    pub(super) fn contains(&self, plan: &str) -> bool {
        self.rows.iter().any(|r| r.plan == plan)
    }

    /// Whether one of these plans is among it.
    pub(super) fn is_about(&self, plans: &[String]) -> bool {
        self.rows.iter().any(|r| plans.contains(&r.plan))
    }

    /// Whether nothing is known of it before the project is read again.
    pub(super) fn waits_for_project(&self) -> bool {
        self.reread
    }

    /// The same for these plans only.
    fn of(&self, rows: Vec<Row>) -> Self {
        Self {
            rows,
            compare: None,
            direct: None,
            pressed: None,
            approved: Vec::new(),
            ..*self
        }
    }

    fn said(&self) -> Vec<(Answer, Texts)> {
        let said = |r: &Row| Some((r.answer.clone()?, r.texts.clone()));
        self.rows.iter().filter_map(said).collect()
    }

    fn texts(&self) -> Texts {
        Texts::all(self.rows.iter().map(|r| &r.texts))
    }
}

impl App {
    /// Runs plans with each of these solvers, once the engine has said that it can.
    pub(super) fn ask_runs(&mut self, plans: &[usize], solvers: &[Solver], ctx: &egui::Context) {
        self.ask_before(plans, solvers, None, None, ctx);
    }

    pub(super) fn mesh_applies(&self, p: &PlanRow, task: Task, v: Option<Version>) -> bool {
        p.two_d == Some(true) && self.runner(p, task, v).0.is_ok()
    }

    pub(super) fn mesh_problem(&self) -> Option<&str> {
        self.make.tools.as_ref()?.ready()?.mesh_problem.as_deref()
    }

    pub(super) fn mesh_edits(ui: &mut Ui, plans: &[&PlanRow], on: bool) {
        if on
            && plans.iter().any(|p| {
                p.two_d == Some(true)
                    && p.tables
                        .iter()
                        .flat_map(|v| v.iter())
                        .any(|f| f.changed && Some(&f.path) == p.geometry_hdf.as_ref())
            })
        {
            ui.small("Edits since then that reshape the mesh are not used.");
        }
    }

    pub(super) fn mesh_box(
        &self,
        ui: &mut Ui,
        plans: &[&PlanRow],
        rust_first: bool,
        keep: &mut Option<bool>,
    ) {
        let mut areas = plans.iter().filter(|p| p.two_d == Some(true)).peekable();
        if areas.peek().is_none() {
            *keep = None;
            return;
        }
        let prior: Vec<_> = areas
            .filter(|p| p.kept_mesh())
            .map(|p| p.number.as_str())
            .collect();
        let issue = self.mesh_problem();
        let on = keep.get_or_insert(!prior.is_empty());
        *on &= issue.is_none();
        ui.add_enabled(issue.is_none(), egui::Checkbox::new(on, "Keep the 2D mesh"));
        if let Some(why) = issue {
            ui.small(why);
        } else {
            ui.small("HEC-RAS otherwise builds the mesh again when another version stored it.");
            if plans.len() > 1 && !prior.is_empty() {
                ui.small(format!("Already kept for {}.", prior.join(", ")));
            }
            Self::mesh_edits(ui, plans, *on);
            if rust_first {
                ui.small(
                    "This applies only if HEC-RAS runs. Rust Pre-compute does not lock the mesh.",
                );
            }
        }
    }

    pub(super) fn ask_step(
        &mut self,
        plans: &[&PlanRow],
        task: Task,
        retry: bool,
        ctx: &egui::Context,
    ) {
        if !plans.iter().any(|p| self.mesh_applies(p, task, None)) {
            return self.start_step(plans, task, &Texts::default(), false, ctx);
        }
        let Some(project) = self.project.clone() else {
            return;
        };
        let paths: Vec<_> = plans.iter().map(|p| p.path.clone()).collect();
        let read = Job::start(ctx, move || {
            let all: Vec<_> = paths.iter().map(|p| Texts::of(&project.path, p)).collect();
            Texts::all(&all)
        });
        let plans = plans.iter().map(|p| p.number.clone()).collect();
        self.ask_before(
            &[],
            &[],
            None,
            Some(Direct {
                task,
                plans,
                read,
                start_button: super::agent::AllowButton::default(),
            }),
            ctx,
        );
        self.before.as_mut().unwrap().keep_mesh = retry.then_some(true);
    }

    pub(super) fn start_step(
        &mut self,
        plans: &[&PlanRow],
        task: Task,
        texts: &Texts,
        keep: bool,
        ctx: &egui::Context,
    ) {
        if task == Task::Compute {
            self.enqueue([], plans, texts, keep, ctx);
        } else if task == Task::Geometry {
            let mut seen = std::collections::HashSet::new();
            let mut once = plans.to_vec();
            once.retain(|p| seen.insert(p.geometry.to_lowercase()));
            self.order(&once, task, None, texts, keep, ctx);
        } else {
            self.order(plans, task, None, texts, keep, ctx);
        }
    }

    pub(super) fn ask_before(
        &mut self,
        plans: &[usize],
        solvers: &[Solver],
        compare: Option<Box<super::validation::Batch>>,
        direct: Option<Direct>,
        ctx: &egui::Context,
    ) {
        let mut rows = Vec::new();
        for &i in plans {
            let Some(p) = self.project.as_ref().and_then(|p| p.plans.get(i)) else {
                continue;
            };
            let key = self.key_of(p);
            if key.is_none() && !super::make::lacks_files(p) {
                continue;
            }
            for &solver in solvers {
                let known = key.as_ref().and_then(|k| self.answer(k, solver));
                // A refusal is looked at again, for a solver that can run it.
                let known = known.and_then(|a| a.as_ref().ok()).filter(|a| a.supported);
                rows.push(Row {
                    plan: p.number.clone(),
                    title: p.title.clone(),
                    written_by: p.written_by.clone(),
                    solver,
                    key: key.clone(),
                    version: self.version_for(p),
                    companions: companions(p),
                    unfit: self.unfit(solver, [p]),
                    known: known.cloned(),
                    look: None,
                    answer: None,
                    texts: Texts::default(),
                    changed: false,
                    stopped: None,
                    prepare: None,
                    exact: None,
                    absent: None,
                });
            }
        }
        if !rows.is_empty() || compare.is_some() || direct.is_some() {
            self.before = Some(Before {
                open: compare.is_some() || direct.is_some(),
                direct,
                keep_mesh: None,
                compare,
                rows,
                threads: self.threads,
                follow_ras: self.follow_ras,
                several: solvers.len() > 1,
                ask: false,
                agreed: false,
                pressed: None,
                approved: Vec::new(),
                reread: false,
                with: With::HecRas,
                native: false,
                version: None,
                below: 160.0,
            });
            self.poll_before(ctx);
        }
    }

    /// Drops the runs that were asked for and have not started.
    pub(super) fn forget_before(&mut self) {
        self.before = None;
        self.later.clear();
    }

    /// Gives the plans to be run the files they have by now, and has the engine look at those that
    /// have others than it looked at. Whether there is one. A plan without any is not run, and that is
    /// said.
    fn take_new_files(&mut self, rows: &mut Vec<Row>) -> bool {
        let project = self.project.clone();
        let all: Vec<&PlanRow> = project.iter().flat_map(|p| &p.plans).collect();
        let (mut others, mut gone) = (false, Vec::new());
        rows.retain_mut(|row| {
            let p = all.iter().find(|p| p.number == row.plan);
            let Some(p) = p else {
                gone.push(row.plan.clone());
                return false;
            };
            let mut now = self.key_of(p);
            if now.is_none() && (row.key.is_some() || !super::make::lacks_files(p)) {
                gone.push(row.plan.clone());
                return false;
            }
            (row.title, row.written_by) = (p.title.clone(), p.written_by.clone());
            row.unfit = self.unfit(row.solver, [*p]);
            if let Some(k) = &mut now {
                k.version = row.version;
            }
            if now
                .as_ref()
                .zip(row.key.as_ref())
                .is_some_and(|(a, b)| !a.same_files(b))
                || now.is_some() != row.key.is_some()
                || companions(p) != row.companions
            {
                row.key = now;
                row.companions = companions(p);
                row.look_again();
                others = true;
            }
            true
        });
        if !gone.is_empty() {
            gone.dedup();
            let text = format!(
                "Not run: {}. Meanwhile the files that the engine reads are gone or do not fit any \
                 more.",
                names(&gone)
            );
            self.report(Notice::General, text);
        }
        others || !gone.is_empty()
    }

    /// Looks at the plans again when one of them has other files by now. Nothing starts by itself then
    /// if the question was open. An answer to it still holds if the same is found again.
    pub(super) fn look_again_before(&mut self, ctx: &egui::Context) {
        let Some(mut before) = self
            .before
            .take_if(|b| b.compare.is_none() && b.direct.is_none())
        else {
            return;
        };
        if before.pressed.is_some() {
            before.approved = before.said();
        }
        if self.take_new_files(&mut before.rows) {
            before.ask |= before.open || before.pressed.is_some();
            (before.open, before.pressed) = (false, None);
        }
        before.reread = false;
        if !before.rows.is_empty() {
            self.before = Some(before);
            self.poll_before(ctx);
        }
    }

    pub(super) fn poll_before(&mut self, ctx: &egui::Context) {
        let over = |b: &Before| b.rows.iter().all(|r| self.make.over(&r.plan));
        if self.before.is_none()
            && let Some(i) = self.later.iter().position(over)
        {
            // Preprocessed, or not. The yes to the runs was given with the one to that. What HEC-RAS
            // was to run is over, except where it did not begin because the model had changed.
            let mut later = self.later.remove(i);
            for row in &mut later.rows {
                row.changed = self.make.changed.remove(&row.plan);
                if row.changed {
                    row.look_again();
                }
            }
            later.rows.retain(|r| later.agreed || r.changed);
            self.take_new_files(&mut later.rows);
            let tools = self.make.tools.as_ref().and_then(Job::ready);
            let here = |v: &Version| tools.is_some_and(|t| t.has(v.release()));
            for row in &mut later.rows {
                let stopped = self.make.problem_for(&row.plan).cloned();
                let missing = row.exact.filter(|v| !here(v));
                row.absent = missing.filter(|_| stopped.is_some());
                // Another one, also of another window, says nothing about this preparation.
                let job = self.make.jobs.get(&row.plan).map_or("", String::as_str);
                let own = |r: &&NativeRun| r.plan == row.plan && r.is_of(job);
                let mut waits = self.kept_back().filter(own);
                let waits = || Some(waits.next()?.why()?.to_owned());
                row.stopped = stopped.or_else(waits);
            }
            self.before = Some(later).filter(|b| !b.rows.is_empty());
        }
        // What was asked for goes on by itself afterwards.
        if self.being_read().is_some() {
            return;
        }
        let Some(mut before) = self.before.take_if(|b| !b.open && !b.reread) else {
            return;
        };
        if let Some(job) = &mut before.pressed {
            job.poll_or(|| false);
            match job.ready().copied() {
                None => self.before = Some(before),
                Some(true) if before.compare.is_some() => {
                    self.batch = before.compare;
                    self.batch.as_mut().unwrap().verify(ctx, false);
                }
                Some(false) if before.compare.is_some() => {
                    self.report(Notice::General, ras_gui_core::native::CHANGED.into());
                    self.make.more = true;
                }
                Some(true) => {
                    (before.pressed, before.open) = (None, true);
                    self.start_asked(before, ctx);
                }
                Some(false) => {
                    for row in &mut before.rows {
                        row.changed = true;
                        row.look_again();
                    }
                    (before.pressed, before.reread) = (None, true);
                    self.make.more = true;
                    ctx.request_repaint();
                    self.before = Some(before);
                }
            }
            return;
        }
        let mut going = 0;
        for row in before.rows.iter_mut().filter(|r| r.answer.is_none()) {
            if row.look.is_none() && going < turns::LOOKS.at_once {
                row.look = self.look_before(row, !before.several, ctx);
            }
            let Some(look) = &mut row.look else { continue };
            let chosen = row.solver;
            let broken = || (vec![(chosen, Err(STOPPED.into()))], Texts::default());
            look.job.poll_or(broken);
            let Some((answer, texts)) = look.job.ready().cloned() else {
                going += 1;
                continue;
            };
            // The list says it from now on, whatever becomes of the run.
            if let Some(key) = &row.key {
                for (solver, said) in &answer {
                    let look = Look::done(said.clone(), look.asked);
                    self.keep(key.clone(), *solver, look);
                }
            }
            (row.answer, row.texts) = (Some(answer), texts);
        }
        if before.rows.iter().any(|r| r.answer.is_none()) {
            self.before = Some(before);
            return;
        }
        let approved = std::mem::take(&mut before.approved);
        if !approved.is_empty() && approved == before.said() {
            before.open = true;
            return self.start_asked(before, ctx);
        }
        let goes_on = |r: &Row| r.ready() && !r.changed;
        let all_ready = !before.ask && before.rows.iter().all(goes_on);
        if all_ready || before.agreed {
            // What was agreed to goes on, and the question is only about the rest.
            let rows = std::mem::take(&mut before.rows).into_iter();
            let (ready, rest): (Vec<Row>, Vec<Row>) = rows.partition(goes_on);
            before.rows = rest;
            before.agreed = false;
            if !ready.is_empty() {
                self.start_asked(before.of(ready), ctx);
            }
            if before.rows.is_empty() {
                return;
            }
        }
        // What was picked before the plans were looked at again stays if it can.
        let picked = matches!(before.with, With::Solver(s) if before.offered().contains(&s));
        if !picked {
            before.with = before.first();
        }
        before.open = true;
        self.before = Some(before);
    }

    /// Has the engine look at a plan with its solver, if its files hold anything else than when that
    /// was done before, and `or_others` with the others if that one does not simply run it.
    fn look_before(
        &self,
        row: &Row,
        or_others: bool,
        ctx: &egui::Context,
    ) -> Option<Look<(Answer, Texts)>> {
        let (solver, unfit) = (row.solver, row.unfit.clone());
        let project = self.project.as_ref()?;
        let plan = project.plans.iter().find(|p| p.number == row.plan)?;
        let (project, plan) = (project.path.clone(), plan.path.clone());
        let Some(key) = &row.key else {
            return Some(Look::start(ctx, move |_| {
                (vec![], Texts::of(&project, &plan))
            }));
        };
        let mut fit = self.fitting(key);
        fit.retain(|s| or_others && *s != solver);
        let (known, companions) = (row.known.clone(), row.companions.clone());
        let input = key.input.clone();
        self.look(key, true, ctx, move |ask| {
            let texts = Texts::of(&project, &plan);
            let same = |a: &Assessment| a.looked_at == Some(contents(&input, &companions));
            if let Some(known) = known.filter(same) {
                return (vec![(solver, Ok(known))], texts);
            }
            let first = unfit.map_or_else(|| ask(solver), unfit_answer);
            if first.as_ref().is_ok_and(|a| a.supported) {
                fit.clear();
            }
            let others = fit.into_iter().map(|s| (s, ask(s)));
            let all = std::iter::once((solver, first)).chain(others).collect();
            (all, texts)
        })
    }

    /// Does what the question said, or what was asked for where there was no question.
    fn start_asked(&mut self, mut before: Before, ctx: &egui::Context) {
        // HEC-RAS may have made new files for a plan since the engine looked at it.
        if self.take_new_files(&mut before.rows) {
            before.ask |= before.open;
            before.open = false;
            self.before = Some(before).filter(|b| !b.rows.is_empty());
            return self.poll_before(ctx);
        }
        let project = self.project.clone();
        let plans = project.as_ref().map_or(&[][..], |p| &p.plans);
        let index = |row: &Row| plans.iter().position(|p| p.number == row.plan);
        // Another window may work on one by now.
        let mut not_now = Vec::new();
        before.rows.retain(|row| {
            let why = index(row).and_then(|i| self.not_now(&[&plans[i]]));
            not_now.extend(why.clone());
            why.is_none()
        });
        if !not_now.is_empty() {
            not_now.dedup();
            self.report(Notice::General, format!("Not run: {}", not_now.join("\n")));
        }
        let mut requests: Vec<Request> = Vec::new();
        let (mut natives, mut preprocess) = (Vec::new(), Vec::new());
        for row in &mut before.rows {
            row.changed = false;
        }
        for row in &before.rows {
            let Some(i) = index(row) else { continue };
            match before.way(row) {
                Some(Way::Run(solver, a)) => {
                    let Some(mut key) = row.key.clone() else {
                        continue;
                    };
                    // For this run of these files with this solver and version, and no other.
                    if let Some(need) = needs(a) {
                        key.allowed.add(need);
                    }
                    let (threads, follow) = (before.threads, before.follow_ras);
                    requests.extend(self.request(i, solver, threads, follow, &key, Some(a)));
                }
                Some(Way::Preprocess) => preprocess.push(&plans[i]),
                Some(Way::HecRas) => natives.push(&plans[i]),
                None => {}
            }
        }
        (before.open, before.ask) = (false, false);
        let rows = std::mem::take(&mut before.rows).into_iter();
        let is_of = |plans: &[&PlanRow], r: &Row| plans.iter().any(|p| p.number == r.plan);
        let (mut to_preprocess, rest): (Vec<Row>, Vec<Row>) =
            rows.partition(|r| is_of(&preprocess, r));
        let to_compute: Vec<Row> = rest.into_iter().filter(|r| is_of(&natives, r)).collect();
        let keep = before.keep_mesh == Some(true);
        if !preprocess.is_empty() {
            // Keep the same version for the order, the new assessment and the engine run.
            for row in &mut to_preprocess {
                row.exact = before.version.or(row.exact);
                row.version = row.exact.or(row.prepare.take());
                if let Some(key) = &mut row.key {
                    key.version = row.version;
                }
                row.look_again();
            }
            let mut later = before.of(to_preprocess);
            later.agreed = true;
            let texts = later.texts();
            for exact in std::iter::once(None).chain(Version::ALL.map(Some)) {
                let own = later.rows.iter().filter(|r| r.exact == exact);
                let group: Vec<_> = own.filter_map(|r| index(r).map(|i| &plans[i])).collect();
                if !group.is_empty() {
                    self.order(&group, Task::Prepare, exact, &texts, keep, ctx);
                }
            }
            self.later.push(later);
        }
        let later = before.of(to_compute);
        self.enqueue(requests, &natives, &later.texts(), keep, ctx);
        if !natives.is_empty() {
            self.later.push(later);
        }
        self.check_selected(ctx);
    }

    /// What the open question would run the plans with that the chosen solver does not take.
    pub(super) fn question(&self) -> Option<With> {
        self.before.as_ref().filter(|b| b.open).map(|b| b.with)
    }

    /// The looks at the plans to be run that are not over.
    #[cfg(test)]
    pub(super) fn looks_before(&mut self) -> Vec<&mut Job<(Answer, Texts)>> {
        let rows = self.before.iter_mut().flat_map(|b| &mut b.rows);
        let looks = rows.filter_map(|r| r.look.as_mut());
        looks
            .map(|l| &mut l.job)
            .filter(|j| j.ready().is_none())
            .collect()
    }

    /// How far the engine is with looking at the plans.
    pub(super) fn before_bar(&mut self, ui: &mut Ui) {
        let Some(before) = self.before.as_ref().filter(|b| !b.open) else {
            return;
        };
        let all = before.rows.len();
        let done = before.rows.iter().filter(|r| r.answer.is_some()).count();
        let mut cancel = false;
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(if before.reread || before.pressed.is_some() {
                "Reading the model's files again".into()
            } else if all == 1 {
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
        let Some(mut before) = self.before.take_if(|b| b.open) else {
            return;
        };
        let project = self.project.clone();
        if let Some(d) = &mut before.direct {
            let plans: Vec<_> = project
                .iter()
                .flat_map(|p| &p.plans)
                .filter(|p| d.plans.contains(&p.number))
                .collect();
            if plans.len() != d.plans.len() || d.read.poll_gone() {
                return;
            }
            let mut start = false;
            let mut cancel = false;
            look::question(ctx, "step").show(ctx, |ui| {
                ui.set_width(440.);
                let title = if d.task == Task::Compute {
                    "Compute with HEC-RAS"
                } else {
                    super::make::work_name(d.task)
                };
                ui.heading(format!("{title}?"));
                ui.label(names(&d.plans));
                let rust = plans.iter().any(|p| self.rust_first(p, d.task, None));
                self.mesh_box(ui, &plans, rust, &mut before.keep_mesh);
                let blocked = self.not_now(&plans);
                let token = blocked
                    .is_none()
                    .then(|| d.read.ready())
                    .flatten()
                    .map(|texts| {
                        super::agent::AllowButton::fingerprint((
                            3u8,
                            (
                                &d.plans,
                                d.task,
                                before.keep_mesh,
                                rust,
                                self.mesh_problem(),
                            ),
                            texts,
                        ))
                    });
                ui.horizontal(|ui| {
                    start = d.start_button.show_primary(ui, "Start job", token);
                    cancel = ui.button("Cancel").clicked();
                    if d.read.ready().is_none() {
                        ui.small("Reading inputs…");
                    }
                });
                if let Some(why) = blocked {
                    ui.small(why);
                }
            });
            if start {
                let keep = before.keep_mesh == Some(true);
                self.start_step(&plans, d.task, d.read.ready().unwrap(), keep, ctx);
            } else if !cancel {
                self.before = Some(before);
            }
            return;
        }
        let plans = |before: &Before, of: &dyn Fn(&Row) -> bool| {
            let all = project.iter().flat_map(|p| &p.plans);
            let mine = |p: &&PlanRow| before.rows.iter().any(|r| r.plan == p.number && of(r));
            all.filter(mine).collect::<Vec<_>>()
        };
        let absent = before.rows.iter().any(|r| r.absent.is_some());
        let old = plans(&before, &|r| !before.several && r.old());
        let mut versions = self.preprocesses(absent, ctx);
        let mut prepared_with = std::collections::HashMap::new();
        for row in &mut before.rows {
            let plan = old.iter().find(|p| p.number == row.plan);
            row.exact = None;
            row.prepare = plan.and_then(|p| {
                let fits = |v: &Version| self.not_as(*v, [*p]).is_none();
                if let Some(v) = self.version_for(p).filter(fits)
                    && (row.absent.is_none() || versions.contains(&v))
                {
                    match self.runner(p, Task::Prepare, None).0 {
                        // Preparing with the writer of the refused files would ask the same question again.
                        Ok(h) if row.key.is_some() && h.release.name == row.written_by => {}
                        Ok(h) => {
                            if h.release.name != v.release() {
                                prepared_with
                                    .insert(row.plan.clone(), self.with_step(p, Task::Prepare));
                            }
                            return Some(v);
                        }
                        Err(_) if self.rust_first(p, Task::Prepare, None) => return Some(v),
                        Err(_) => {}
                    }
                }
                row.exact = versions.iter().copied().find(fits);
                row.exact
            });
        }
        versions.retain(|v| self.not_as(*v, old.iter().copied()).is_none());
        before.version = before.version.filter(|v| versions.contains(v));
        let mut own: Vec<_> = before
            .rows
            .iter()
            .filter_map(|r| r.prepare.map(Version::release))
            .collect();
        own.sort_unstable();
        own.dedup();
        let mixed = own.len() > 1 && before.version.is_none();
        let others = plans(&before, &|r| !r.ready() && !before.preprocessed(r));
        let (native, problem) = self.native_name(&others, ctx);
        before.native = problem.is_none();
        let reading = self.being_read();

        let (mut run, mut cancel) = (false, false);
        let screen = ctx.content_rect();
        look::question(ctx, "before").show(ctx, |ui| {
            ui.set_width((screen.width() - 60.0).min(560.0));
            if let Some(b) = &mut before.compare {
                b.explain(ui, self);
                ui.horizontal(|ui| {
                    run = primary(ui, reading.is_none(), "Start runs").clicked();
                    cancel = ui.button("Cancel").on_hover_text("Esc").clicked();
                });
                return;
            }
            let several = before.several;
            let name = |r: &Row| match several {
                true => r.solver.label().to_owned(),
                false => r.plan.clone(),
            };
            let all = before.rows.len();
            ui.heading(match (several, all) {
                (true, _) => format!("Run {} with {all} solvers?", before.rows[0].plan),
                (false, 1) => "Run 1 plan?".into(),
                (false, n) => format!("Run {n} plans?"),
            });
            let above = ui.min_rect().height();
            if before.rows.iter().any(|r| r.changed) {
                look::says(ui, Tone::Warn, "The model was changed meanwhile.");
            }
            let above = ui.min_rect().height() - above;
            // What can be long is scrolled. What is agreed to stays in view.
            let scrolled = egui::ScrollArea::vertical()
                .max_height((screen.height() - 100.0 - above - before.below).max(56.0))
                // Or the bar would stand beside the longest line.
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let mut lines = Vec::new();
                    for r in &before.rows {
                        let mut state = r.state(several);
                        if before.version.is_none()
                            && let Some(v) = r.prepare
                        {
                            let with = prepared_with.get(&r.plan);
                            if mixed || with.is_some() {
                                state.push_str(&format!(", as {}", v.release()));
                            }
                            if let Some(with) = with {
                                state.push_str(&format!(", prepared with {with}"));
                            }
                        }
                        group(&mut lines, state, name(r));
                    }
                    for (text, of) in lines {
                        ui.label(format!("{}: {text}", names(&of)));
                    }
                    for p in &old {
                        if let Some(why) = self.step_warning(p, Task::Prepare) {
                            look::says(ui, Tone::Warn, format!("{}: {why}", p.number));
                        }
                    }
                    let mut titles = Vec::new();
                    let mut said = Vec::new();
                    for r in before.rows.iter().filter(|r| !r.ready()) {
                        titles.push(format!("{}  {}", r.plan, r.title));
                        said.extend(r.said(r.solver).map(|s| (name(r), String::new(), s)));
                        // Why the one that was picked leaves it out.
                        if let With::Solver(s) = before.with
                            && s != r.solver
                            && before.way(r).is_none()
                        {
                            let with = format!("With {}: ", s.in_words());
                            said.extend(r.said(s).map(|s| (name(r), with, s)));
                        }
                    }
                    titles.dedup();
                    if !said.is_empty() {
                        why(ui, &titles, &said);
                    }
                });
            ui.add_space(4.0);
            let others = before.others().count();
            let both = others > 0 && !own.is_empty();
            if others > 0 {
                let offered = before.offered();
                let text = |s: Solver| {
                    let n = before.others().filter(|r| r.runs(s).is_some()).count();
                    match n < others {
                        true => format!("{}, {n} of {others} plans", s.label()),
                        false => s.label().into(),
                    }
                };
                let mut with = before.with;
                ui.horizontal_wrapped(|ui| {
                    let it = if both {
                        names(&before.others().map(|r| r.plan.clone()).collect::<Vec<_>>())
                    } else if others == 1 {
                        "it".into()
                    } else {
                        "them".into()
                    };
                    let what = ui.label(format!("Run {it} with"));
                    egui::ComboBox::from_id_salt("run with")
                        .selected_text(match with {
                            With::Solver(s) => text(s),
                            With::HecRas => native.clone(),
                        })
                        .show_ui(ui, |ui| {
                            for s in offered {
                                let on = With::Solver(s);
                                look::choose(ui, &mut with, on, solver_text(text(s), s))
                                    .on_hover_text(s.about());
                            }
                            ui.add_enabled_ui(problem.is_none(), |ui| {
                                look::choose(ui, &mut with, With::HecRas, native.as_str())
                                    .on_disabled_hover_text(problem.clone().unwrap_or_default());
                            });
                        })
                        .response
                        .labelled_by(what.id);
                    if let With::Solver(s) = with {
                        let run = before.others().filter(|r| r.runs(s).is_some());
                        let mut versions: Vec<String> = run.map(Row::version).collect();
                        versions.sort();
                        versions.dedup();
                        ui.label(versions.join(" or").trim_start());
                    }
                });
                before.with = with;
            }
            if !own.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    let label = if both {
                        let prepared = before.rows.iter().filter(|r| before.preprocessed(r));
                        let plans = names(&prepared.map(|r| r.plan.clone()).collect::<Vec<_>>());
                        format!("Pre-compute and run {plans} as")
                    } else {
                        "Pre-compute and run as".into()
                    };
                    let what = ui.label(label);
                    let defaults = own.join(" and ");
                    let shown = match before.version {
                        Some(v) => v.release(),
                        None => &defaults,
                    };
                    egui::ComboBox::from_id_salt("preprocess as")
                        .width(if mixed { 120.0 } else { 70.0 })
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            if !versions.iter().any(|v| v.release() == defaults) {
                                look::choose(ui, &mut before.version, None, defaults);
                            }
                            for v in versions {
                                look::choose(ui, &mut before.version, Some(v), v.release());
                            }
                        })
                        .response
                        .labelled_by(what.id);
                });
            }

            let mesh = plans(&before, &|r| {
                let Some(p) = self.plan_named(&r.plan) else {
                    return false;
                };
                match before.way(r) {
                    Some(Way::Preprocess) => {
                        self.mesh_applies(p, Task::Prepare, before.version.or(r.exact))
                    }
                    Some(Way::HecRas) => p.two_d == Some(true),
                    _ => false,
                }
            });
            let rust = before.rows.iter().any(|r| {
                matches!(before.way(r), Some(Way::Preprocess))
                    && self.plan_named(&r.plan).is_some_and(|p| {
                        self.rust_first(p, Task::Prepare, before.version.or(r.exact))
                    })
            });
            self.mesh_box(ui, &mesh, rust, &mut before.keep_mesh);
            // Nothing is picked from here on: what is said now is what the button does.
            let (mut n, mut out, mut risks) = (0, Vec::new(), Vec::new());
            for r in &before.rows {
                match (before.way(r), before.with) {
                    (Some(way), _) => {
                        n += 1;
                        if let Way::Run(_, a) = way
                            && needs(a).is_some()
                        {
                            risks.push((name(r), a));
                        }
                    }
                    (None, With::Solver(s)) if !several => {
                        let text = match r.said(s) {
                            Some(Err(_)) => "could not be checked",
                            _ => "can't run",
                        };
                        let text = format!("left out, {text} with {}", s.in_words());
                        group(&mut out, text, name(r));
                    }
                    (None, With::HecRas) if !several => {
                        let why = problem.as_deref().unwrap_or_default();
                        group(&mut out, format!("left out. {why}."), name(r));
                    }
                    (None, _) => {}
                }
            }
            for (text, of) in out {
                ui.label(format!("{}: {text}", names(&of)));
            }
            let mut permissions = Vec::new();
            for (of, a) in risks {
                group(&mut permissions, consequence(a), of);
            }
            for (text, of) in permissions {
                look::says(ui, Tone::Warn, format!("{}: {text}", names(&of)));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let text = match n {
                    0 => "Run".into(),
                    1 => "Run 1 plan".into(),
                    _ if several => format!("Start {n} runs"),
                    _ => format!("Run {n} plans"),
                };
                let button = primary(ui, n > 0 && reading.is_none(), &text);
                run = match reading {
                    Some(why) => button.on_disabled_hover_text(why).clicked(),
                    None => button.clicked(),
                };
                cancel = ui.button("Cancel").on_hover_text("Esc").clicked();
            });
            before.below = ui.min_rect().bottom() - scrolled.inner_rect.bottom();
        });
        if run {
            let texts = before
                .compare
                .as_ref()
                .map_or_else(|| before.texts(), |b| b.model().clone());
            before.open = false;
            before.pressed = Some(Job::start(ctx, move || !texts.changed()));
        }
        if !cancel {
            self.before = Some(before);
        }
    }
}

/// The first thing HEC-RAS had against a plan, out of all that is known of a preparation that failed.
pub(super) fn first_reason(why: &str) -> &str {
    let after = |mark: &str| why.split_once(mark).map(|(_, rest)| rest.trim_start());
    let own = after("\nIt showed: ").or(after("\nHEC-RAS says:\n"));
    own.unwrap_or(why).lines().next().unwrap_or_default()
}

/// The other files the engine reads with a plan's own.
fn companions(plan: &PlanRow) -> Companions {
    match &plan.input {
        Input::Ready { companions, .. } => companions.clone(),
        Input::Missing { .. } => Companions::default(),
    }
}

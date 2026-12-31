//! Has the engine look at every plan before a run starts, so none is started only to be refused, and
//! asks what is to run those the chosen solver does not take.

#[cfg(test)]
use super::Job;
use super::checks::{OFFERED, STOPPED, Said, solver_text, unfit_answer, why};
use super::checks::{consequence, group, helps, names, needs, of_version, runs};
use super::look::{self, Tone, primary};
use super::{App, Key, Look};
use eframe::egui::{self, Ui};
use ras_gui_core::engine::{Assessment, Request, Solver, Version};
use ras_gui_core::native::Task;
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
    key: Key,
    companions: Companions,
    /// Why the solver does not fit the plan, so that the engine is not asked about it.
    unfit: Option<String>,
    /// What was said before of it with the solver, when that one simply runs it.
    known: Option<Assessment>,
    look: Option<Look<Answer>>,
    answer: Option<Answer>,
    /// Why it could not be preprocessed just now.
    stopped: Option<String>,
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
        self.stopped.is_none() && of_version(&self.written_by, said)
    }

    /// How it stands with the solver it is to be run with.
    fn state(&self, several: bool) -> String {
        if let Some(why) = self.stopped.as_ref().filter(|_| !self.ready()) {
            return format!("preprocessing stopped: {}", first_reason(why));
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
        let version = self.key.version.map(|v| format!(" as {}", v.release()));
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

/// Runs that were asked for and have not started.
pub(super) struct Before {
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
    /// What runs the plans that the chosen solver does not take.
    with: With,
    /// Whether HEC-RAS can be used here.
    native: bool,
    /// The version that preprocesses the plans which need that, if one is there.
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
        self.version.is_some() && row.old()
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

    pub(super) fn has(&self, plan: &str) -> bool {
        self.rows.iter().any(|r| r.plan == plan)
    }
}

impl App {
    /// Runs plans with each of these solvers, once the engine has said that it can.
    pub(super) fn ask_runs(&mut self, plans: &[usize], solvers: &[Solver], ctx: &egui::Context) {
        let mut rows = Vec::new();
        for &i in plans {
            let Some(p) = self.project.as_ref().and_then(|p| p.plans.get(i)) else {
                continue;
            };
            let Some(key) = self.key_of(p) else { continue };
            for &solver in solvers {
                let known = self.answer(&key, solver);
                // A refusal is looked at again, for a solver that can run it.
                let known = known.and_then(|a| a.as_ref().ok()).filter(|a| a.supported);
                rows.push(Row {
                    plan: p.number.clone(),
                    title: p.title.clone(),
                    written_by: p.written_by.clone(),
                    solver,
                    key: key.clone(),
                    companions: companions(p),
                    unfit: self.unfit(solver, [p]),
                    known: known.cloned(),
                    look: None,
                    answer: None,
                    stopped: None,
                });
            }
        }
        if !rows.is_empty() {
            self.before = Some(Before {
                rows,
                threads: self.threads,
                follow_ras: self.follow_ras,
                several: solvers.len() > 1,
                open: false,
                ask: false,
                agreed: false,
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
    /// have others than it looked at. Whether there is one.
    fn take_new_files(&self, rows: &mut Vec<Row>) -> bool {
        let all: Vec<&PlanRow> = self.project.iter().flat_map(|p| &p.plans).collect();
        let before = rows.len();
        let mut others = false;
        rows.retain_mut(|row| {
            let p = all.iter().find(|p| p.number == row.plan);
            let Some((p, now)) = p.and_then(|p| Some((p, self.key_of(p)?))) else {
                return false;
            };
            if !now.same_files(&row.key) || companions(p) != row.companions {
                (row.key.input, row.key.read) = (now.input, now.read);
                (row.companions, row.written_by) = (companions(p), p.written_by.clone());
                (row.look, row.answer) = (None, None);
                row.unfit = self.unfit(row.solver, [*p]);
                others = true;
            }
            true
        });
        others || rows.len() != before
    }

    /// Looks at the plans again when one of them has other files by now. Nothing starts by itself then
    /// if the question was open.
    pub(super) fn look_again_before(&mut self, ctx: &egui::Context) {
        let Some(mut before) = self.before.take() else {
            return;
        };
        if self.take_new_files(&mut before.rows) {
            before.ask |= before.open;
            before.open = false;
        }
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
            // Preprocessed, or not. The yes to the runs was given with the one to that.
            let mut later = self.later.remove(i);
            self.take_new_files(&mut later.rows);
            for row in &mut later.rows {
                let stopped = self.make.stopped.get(&row.plan).cloned();
                let mut waits = self.kept_back().filter(|r| r.plan == row.plan);
                let waits = || Some(waits.next()?.why()?.to_owned());
                row.stopped = stopped.or_else(waits);
            }
            self.before = Some(later);
        }
        let Some(mut before) = self.before.take_if(|b| !b.open) else {
            return;
        };
        let mut going = 0;
        for row in before.rows.iter_mut().filter(|r| r.answer.is_none()) {
            if row.look.is_none() && going < turns::LOOKS.at_once {
                row.look = self.look_before(row, !before.several, ctx);
            }
            let Some(look) = &mut row.look else { continue };
            let chosen = row.solver;
            look.job.poll_or(|| vec![(chosen, Err(STOPPED.into()))]);
            let Some(answer) = look.job.ready().cloned() else {
                going += 1;
                continue;
            };
            // The list says it from now on, whatever becomes of the run.
            for (solver, said) in &answer {
                let look = Look::done(said.clone(), look.asked);
                self.keep(row.key.clone(), *solver, look);
            }
            row.answer = Some(answer);
        }
        if before.rows.iter().any(|r| r.answer.is_none()) {
            self.before = Some(before);
            return;
        }
        let all_ready = !before.ask && before.rows.iter().all(Row::ready);
        if all_ready || before.agreed {
            // What was agreed to goes on, and the question is only about the rest.
            let rows = std::mem::take(&mut before.rows).into_iter();
            let (ready, rest): (Vec<Row>, Vec<Row>) = rows.partition(Row::ready);
            before.rows = rest;
            before.agreed = false;
            if !ready.is_empty() {
                let ready = Before {
                    rows: ready,
                    ..before
                };
                self.start_asked(ready, ctx);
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
    fn look_before(&self, row: &Row, or_others: bool, ctx: &egui::Context) -> Option<Look<Answer>> {
        let (solver, unfit) = (row.solver, row.unfit.clone());
        let mut fit = self.fitting(&row.key);
        fit.retain(|s| or_others && *s != solver);
        let (known, companions) = (row.known.clone(), row.companions.clone());
        let input = row.key.input.clone();
        self.look(&row.key, true, ctx, move |ask| {
            let same = |a: &Assessment| a.looked_at == Some(contents(&input, &companions));
            if let Some(known) = known.filter(same) {
                return vec![(solver, Ok(known))];
            }
            let first = unfit.map_or_else(|| ask(solver), unfit_answer);
            if first.as_ref().is_ok_and(|a| a.supported) {
                fit.clear();
            }
            let others = fit.into_iter().map(|s| (s, ask(s)));
            std::iter::once((solver, first)).chain(others).collect()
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
        let mut requests: Vec<Request> = Vec::new();
        let (mut natives, mut preprocess) = (Vec::new(), Vec::new());
        for row in &before.rows {
            let Some(i) = index(row) else { continue };
            match before.way(row) {
                Some(Way::Run(solver, a)) => {
                    let mut key = row.key.clone();
                    // For this run of these files with this solver and version, and no other.
                    if let Some(need) = needs(a) {
                        key.allowed.add(need);
                    }
                    let (threads, follow) = (before.threads, before.follow_ras);
                    let seen = a.looked_at;
                    requests.extend(self.request(i, solver, threads, follow, &key, seen));
                }
                Some(Way::Preprocess) => preprocess.push(&plans[i]),
                Some(Way::HecRas) => natives.push(i),
                None => {}
            }
        }
        if let Some(version) = before.version.filter(|_| !preprocess.is_empty()) {
            self.order(&preprocess, Task::Prepare, Some(version), ctx);
            // They go on from there with the solver that was chosen.
            before.rows.retain(|r| r.old());
            for row in &mut before.rows {
                let known = self.description().map(|d| &d.versions);
                row.key.version = known.and_then(|k| k.contains(&version).then_some(version));
                (row.look, row.answer) = (None, None);
            }
            (before.open, before.ask, before.agreed) = (false, false, true);
            self.later.push(before);
        }
        self.run_in_hec_ras(&natives, ctx);
        self.enqueue(requests, ctx);
        self.check_selected(ctx);
    }

    /// What the open question would run the plans with that the chosen solver does not take.
    pub(super) fn question(&self) -> Option<With> {
        self.before.as_ref().filter(|b| b.open).map(|b| b.with)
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
        let Some(before) = self.before.as_ref().filter(|b| !b.open) else {
            return;
        };
        let all = before.rows.len();
        let done = before.rows.iter().filter(|r| r.answer.is_some()).count();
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
        let Some(mut before) = self.before.take_if(|b| b.open) else {
            return;
        };
        let project = self.project.clone();
        let plans = |of: &dyn Fn(&Row) -> bool| {
            let all = project.iter().flat_map(|p| &p.plans);
            let mine = |p: &&PlanRow| before.rows.iter().any(|r| r.plan == p.number && of(r));
            all.filter(mine).collect::<Vec<_>>()
        };
        let versions = self.preprocesses(&plans(&|r| !before.several && r.old()), ctx);
        let picked = before.version.filter(|v| versions.contains(v));
        before.version = picked.or(versions.first().copied());
        let others = plans(&|r| !r.ready() && !before.preprocessed(r));
        let (native, problem) = self.native_name(&others, ctx);
        before.native = problem.is_none();

        let (mut run, mut cancel) = (false, false);
        let screen = ctx.content_rect();
        look::question(ctx, "before").show(ctx, |ui| {
            ui.set_width((screen.width() - 60.0).min(560.0));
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
            // What can be long is scrolled. What is agreed to stays in view.
            let scrolled = egui::ScrollArea::vertical()
                .max_height((screen.height() - 100.0 - before.below).max(56.0))
                // Or the bar would stand beside the longest line.
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let mut lines = Vec::new();
                    for r in &before.rows {
                        group(&mut lines, r.state(several), name(r));
                    }
                    for (text, of) in lines {
                        ui.label(format!("{}: {text}", names(&of)));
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
                    let it = if others == 1 { "it" } else { "them" };
                    let what = ui.label(format!("Run {it} with"));
                    egui::ComboBox::from_id_salt("run with")
                        .selected_text(match with {
                            With::Solver(s) => text(s),
                            With::HecRas => native.clone(),
                        })
                        .show_ui(ui, |ui| {
                            for s in offered {
                                let on = With::Solver(s);
                                ui.selectable_value(&mut with, on, solver_text(text(s), s))
                                    .on_hover_text(s.about());
                            }
                            ui.add_enabled_ui(problem.is_none(), |ui| {
                                ui.selectable_value(&mut with, With::HecRas, native.as_str())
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
            if let Some(version) = before.version {
                ui.horizontal_wrapped(|ui| {
                    let what = ui.label("Preprocess and run as");
                    egui::ComboBox::from_id_salt("preprocess as")
                        .width(70.0)
                        .selected_text(version.release())
                        .show_ui(ui, |ui| {
                            for v in versions {
                                ui.selectable_value(&mut before.version, Some(v), v.release());
                            }
                        })
                        .response
                        .labelled_by(what.id);
                });
            }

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
            // Of several solvers each has its own, and there are few.
            let mut permissions = Vec::new();
            let all: Vec<&Assessment> = risks.iter().map(|(_, a)| *a).collect();
            for (of, a) in risks {
                let own = [a];
                let needed = if several { &own[..] } else { &all[..] };
                group(&mut permissions, consequence(needed), of);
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
                run = primary(ui, n > 0, &text).clicked();
                cancel = ui.button("Cancel").on_hover_text("Esc").clicked();
            });
            before.below = ui.min_rect().bottom() - scrolled.inner_rect.bottom();
        });
        if run {
            self.start_asked(before, ctx);
        } else if !cancel {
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

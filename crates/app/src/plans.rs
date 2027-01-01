//! The plan list beside the map, the details of the selected plan, and the runs that are going.

use super::checks::{OFFERED, consequence, group, names, needs, solver_text};
use super::choices::Chosen;
use super::look::{self, Tone, primary};
use super::make::lacks_files;
use super::results_panel::{MADE_AGAIN, OLD_RESULTS, hec_ras_status, run_name};
use super::{App, Input, InputKind, Job, path_label};
use eframe::egui::{self, Atom, AtomExt as _, RichText, Ui};
use ras_gui_core::commands::MAX_THREADS;
use ras_gui_core::engine::{self, Record, Request, Running, Solver, Status, Version};
use ras_gui_core::native::{NativeRun, Task, Texts};
use ras_gui_core::progress::{Overall, Stage, Standing, UNREPORTED};
use ras_gui_core::project::{Age, PlanRow};
use ras_gui_core::refusals;
use ras_gui_core::results::{self, Difference};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

/// Comparisons with HEC-RAS that are read at the same time.
const COMPARISONS: usize = 4;

/// Among the solvers, HEC-RAS itself.
pub(super) const HEC_RAS: &str = "HEC-RAS";
pub(super) const ITSELF: &str = "HEC-RAS itself, as installed on this computer";

/// The switch that has runs keep the steps which do not converge.
pub(super) const FOLLOW: &str = "Follow HEC-RAS exactly";
pub(super) const FOLLOW_HINT: &str = "When a time step of a 2D area does not converge, HEC-RAS keeps it and \
     goes on. The engine takes it again in smaller pieces, so its results differ from HEC-RAS there. Turn \
     this on to compare the two. It changes nothing for a plan whose steps all converge.";

const SETTLE_HINT: &str =
    "\nUnder Runs, choose “It isn't running any more” only if you know it has stopped.";

/// What is known about a run of HEC-RAS that nobody in this window can say the end of.
fn unresolved(r: &NativeRun) -> String {
    let hint = if r.other_window { "" } else { SETTLE_HINT };
    r.why().unwrap_or_default().to_owned() + hint
}

/// A run in progress, with what it has said so far.
pub(super) struct Active {
    pub run: Running,
    pub approved: Option<std::sync::Arc<Texts>>,
    pub log: VecDeque<String>,
}

impl Active {
    pub fn bar(&self, ui: &mut Ui, indent: f32) {
        if self.run.stop_denied() {
            look::says(
                ui,
                Tone::Warn,
                "Windows did not allow this solver to stop. It is still running.",
            );
        }
        look::standing(ui, &self.run.standing(), indent);
    }
}

/// How a run's peaks compare with those of HEC-RAS.
pub(super) enum Verdict {
    Working,
    /// The largest difference and its unit.
    Matches(Difference, &'static str),
    Differs(Difference, &'static str),
    /// HEC-RAS has results for the plan, but they could not be compared.
    Not(String),
    /// HEC-RAS has no results for the plan.
    None,
}

/// Where a plan stands, in a word or two for the list.
struct State {
    word: String,
    /// The same for a screen reader, without what changes every second.
    read: String,
    tone: Tone,
    hint: String,
}

pub(super) fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

/// Half the processors, so the computer stays usable and memory is not the limit.
/// The threads that a run may have here.
pub(super) fn most_threads() -> usize {
    cores().min(MAX_THREADS)
}

pub(super) fn default_at_once() -> usize {
    (cores() / 2).clamp(1, 8)
}

fn on_gpu(solver: Solver) -> bool {
    matches!(solver, Solver::GpuAmg | Solver::GpuAmgVram)
}

/// Whether a number that is typed or dragged has come to rest.
fn settled(field: &egui::Response) -> bool {
    field.drag_stopped() || field.changed() && !field.dragged()
}

pub(super) fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

pub(super) fn thread_note(n: u64) -> String {
    match n {
        1 => "This plan runs on one thread with this solver.".into(),
        _ => format!("This plan uses at most {n} threads with this solver."),
    }
}

/// What leads on from a plan's page.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Lead {
    Run,
    /// Making the files the plan lacks.
    Prepare,
    /// HEC-RAS or another version.
    Another,
}

impl App {
    pub(super) fn busy(&self) -> bool {
        !self.running.is_empty() || !self.queue.is_empty()
    }

    /// How far all the runs of the engine are that were asked for together.
    pub(super) fn overall(&self) -> Overall {
        let comparing = Standing {
            stage: Stage::Comparing,
            share: Some(1.0),
            ..Standing::default()
        };
        let comparing = vec![comparing; self.comparing()];
        let going = self.running.iter().map(|a| a.run.standing());
        let going: Vec<_> = going.chain(comparing).collect();
        let done = self.finished - self.comparing();
        let mut all = Overall::of(done, &going, self.queue.len(), self.make.computes());
        // Nobody knows how much was computed of one that did not come to its end.
        let mut ended = self.runs.iter().take(self.finished);
        if ended.any(|r| r.status != Status::Written) {
            all.share = None;
        }
        all
    }

    /// How many of them have ended and are still being compared with HEC-RAS.
    pub(super) fn comparing(&self) -> usize {
        let ended = self.runs.iter().take(self.finished);
        let ended = ended.filter_map(|r| r.output.as_deref());
        ended
            .filter(|o| matches!(self.verdict(o), Verdict::Working))
            .count()
    }

    /// How many comparisons with HEC-RAS go on or wait, whenever the runs were asked for.
    pub(super) fn all_comparing(&self) -> usize {
        let going = self.compared.values().filter(|j| j.ready().is_none());
        going.count() + self.to_compare.len()
    }

    pub(super) fn active(&self, plan: &str) -> Option<&Active> {
        self.running.iter().find(|a| a.run.plan == plan)
    }

    pub(super) fn waiting(&self, plan: &str) -> bool {
        self.queue.iter().any(|r| r.plan == plan)
    }

    pub(super) fn latest(&self, plan: &str) -> Option<&Record> {
        self.runs.iter().find(|r| r.plan == plan)
    }

    /// Whether what is chosen to run plans, the engine or HEC-RAS, has what it needs for this one.
    pub(super) fn can_tick(&self, p: &PlanRow) -> bool {
        can_be_computed(p)
    }

    /// What the choice of a solver is for: the ticked plans, or the selected one.
    pub(super) fn chosen_for<'a>(&self, plans: &'a [PlanRow]) -> Vec<&'a PlanRow> {
        let ticked = plans.iter().filter(|p| self.can_tick(p));
        let ticked: Vec<_> = ticked.filter(|p| self.ticked.contains(&p.number)).collect();
        if ticked.is_empty() {
            plans.get(self.selected).into_iter().collect()
        } else {
            ticked
        }
    }

    /// The plans HEC-RAS can be asked to compute now: the ticked ones and the selected one.
    pub(super) fn startable(&self) -> Vec<&PlanRow> {
        let plans = self.project.iter().flat_map(|p| p.plans.iter().enumerate());
        let ticked = |p: &PlanRow| self.can_tick(p) && self.ticked.contains(&p.number);
        let now = plans.filter(|(i, p)| ticked(p) || *i == self.selected && can_be_computed(p));
        now.map(|(_, p)| p).collect()
    }

    /// Runs plans with the chosen solver, or in HEC-RAS when that is chosen.
    pub(super) fn run_chosen(&mut self, plans: &[usize], ctx: &egui::Context) {
        if self.hec_ras {
            self.run_in_hec_ras(plans, ctx);
        } else {
            self.ask_runs(plans, &[self.solver], ctx);
        }
    }

    /// One action can feed both queues. Count the jobs that will actually start.
    pub(super) fn enqueue(
        &mut self,
        requests: impl IntoIterator<Item = Request>,
        native: &[&PlanRow],
        texts: &Texts,
        keep: bool,
        ctx: &egui::Context,
    ) {
        if !self.busy() {
            self.finished = 0;
        }
        let requests: Vec<_> = requests.into_iter().collect();
        let mut native = native.to_vec();
        native.retain(|p| self.make.stage(&p.number).is_none());
        let keys = requests.iter().map(super::snapshots::key).chain(
            native
                .iter()
                .map(|p| super::snapshots::native_key(&p.number)),
        );
        self.agent.snapshots.group(keys.collect());
        if !native.is_empty() {
            self.order(&native, Task::Compute, None, texts, keep, ctx);
        }
        self.queue.extend(requests);
        self.start_waiting(ctx);
    }

    /// Starts as many waiting runs as may go together.
    pub(super) fn start_waiting(&mut self, ctx: &egui::Context) {
        loop {
            // Together the runs use no more threads than the computer has.
            let threads = self.running.iter().map(|a| a.run.threads).sum::<usize>();
            let free = cores().saturating_sub(threads);
            if self.running.len() >= self.at_once {
                return;
            }
            let ready = |r: &Request| {
                let mut others = self.running.iter().map(|a| &a.run);
                // Two solvers of one plan are run to be compared, so neither slows the other.
                (self.running.is_empty() || r.threads <= free)
                    && !others
                        .any(|o| o.plan == r.plan || (on_gpu(o.solver) && on_gpu(r.choice.solver)))
            };
            let Some(request) = self
                .queue
                .iter()
                .position(ready)
                .and_then(|i| self.queue.remove(i))
            else {
                return;
            };
            if self.make.failed_step.get(&request.plan) != Some(&Task::Geometry) {
                self.make.failed.remove(&request.plan);
            }
            let version = self
                .description()
                .map(|d| d.version.clone())
                .unwrap_or_default();
            self.agent.engine_ms = std::time::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_millis() as u64;
            self.running.push(Active {
                approved: request.approved.clone(),
                run: self.agent.snapshots.engine(request, version, ctx),
                log: VecDeque::new(),
            });
        }
    }

    pub(super) fn stop_all(&mut self) {
        self.stop_batch();
        for r in self.queue.drain(..) {
            self.agent.snapshots.stopped(super::snapshots::key(&r));
        }
        for a in &self.running {
            a.run.cancel();
        }
    }

    /// Takes what the runs have said, and the records of those that ended.
    pub(super) fn poll_runs(&mut self, ctx: &egui::Context) {
        let mut ended = Vec::new();
        self.running.retain_mut(|a| {
            let result = a.run.finished();
            let news = a.run.news();
            a.log.extend(news.lines);
            a.log.drain(..a.log.len().saturating_sub(engine::LOG_LINES));
            let going = result.is_none();
            if let Some(r) = &result
                && let Some(b) = &mut self.batch
                && let Some(id) = &a.approved
            {
                b.ended(id, r);
            }
            ended.extend(result);
            going
        });
        if !ended.is_empty() {
            for record in ended {
                self.finished += 1;
                if let Some(why) = &record.unsaved {
                    self.report(
                        super::Notice::Project,
                        format!("{}: {why}", run_name(&record)),
                    );
                }
                self.compare_with_native(&record);
                self.runs.insert(0, record);
            }
            self.refresh_validation();
            self.start_waiting(ctx);
        }
        for job in self.compared.values_mut() {
            job.poll_doing("Comparing the results with HEC-RAS");
        }
        let mut working = self
            .compared
            .values()
            .filter(|j| j.ready().is_none())
            .count();
        while working < COMPARISONS
            && let Some((run, native)) = self.to_compare.pop_front()
        {
            let file = run.clone();
            let job = Job::start(ctx, move || results::compare(&file, &native));
            self.compared.insert(run, job);
            working += 1;
        }
    }

    /// Compares the runs of these plans again, whose HEC-RAS results are new.
    pub(super) fn compare_again(&mut self, plans: &[String]) {
        let runs = self.runs.iter().filter(|r| plans.contains(&r.plan));
        let runs: Vec<&Path> = runs.filter_map(|r| r.output.as_deref()).collect();
        self.compared
            .retain(|run, _| !runs.contains(&run.as_path()));
        self.to_compare
            .retain(|(run, _)| !runs.contains(&run.as_path()));
        let latest = plans.iter().filter_map(|p| self.latest(p).cloned());
        for record in latest.collect::<Vec<_>>() {
            self.compare_with_native(&record);
        }
    }

    /// Notes a finished run to be compared with the HEC-RAS results of its plan.
    pub(super) fn compare_with_native(&mut self, record: &Record) {
        let mut plans = self.project.iter().flat_map(|p| &p.plans);
        let native = plans
            .find(|p| p.number == record.plan)
            .and_then(|p| p.native_results.clone());
        if let (Some(run), Some(native)) = (record.output.clone(), native) {
            self.to_compare.push_back((run, native));
        }
    }

    /// Compares the latest run of each plan of a project that was just opened.
    pub(super) fn compare_latest(&mut self) {
        let plans = self.project.iter().flat_map(|p| &p.plans);
        let latest: Vec<Record> = plans
            .filter_map(|p| self.latest(&p.number).cloned())
            .collect();
        for record in &latest {
            self.compare_with_native(record);
        }
    }

    pub(super) fn verdict(&self, run: &Path) -> Verdict {
        let Some(job) = self.compared.get(run) else {
            return if self.to_compare.iter().any(|(r, _)| r == run) {
                Verdict::Working
            } else {
                Verdict::None
            };
        };
        match job.ready() {
            None => Verdict::Working,
            Some(Err(e)) => Verdict::Not(format!("Not compared with HEC-RAS: {e}.")),
            Some(Ok(comparison)) => match results::worst(&comparison.rows) {
                None => Verdict::Not(
                    "The HEC-RAS results hold no maximum water surface to compare with.".into(),
                ),
                Some(d) if d.largest <= results::tolerance(comparison.unit) => {
                    Verdict::Matches(d.clone(), comparison.unit)
                }
                Some(d) => Verdict::Differs(d.clone(), comparison.unit),
            },
        }
    }

    /// The comparison in a sentence. It covers peaks only, and says so.
    fn verdict_text(d: &Difference, unit: &str) -> String {
        if d.at.is_empty() {
            return "Maximum water surfaces are the same as in HEC-RAS. Flows and hydrographs are \
                    not compared here."
                .into();
        }
        format!(
            "Maximum water surfaces differ from HEC-RAS by at most {:.4} {unit}, at {} ({}). Flows \
             and hydrographs are not compared here.",
            d.largest, d.at, d.name
        )
    }

    fn state(&self, p: &PlanRow) -> State {
        let state = |word: &str, tone, hint: String| State {
            word: word.into(),
            read: word.into(),
            tone,
            hint,
        };
        let going = |now: &Standing| State {
            read: now.read(),
            ..state(&now.word(), Tone::Going, now.text())
        };
        if let Some(e) = &p.error {
            return state("Unreadable", Tone::Bad, e.clone());
        }
        if let Some(a) = self.active(&p.number) {
            return going(&a.run.standing());
        }
        if self.waiting(&p.number) {
            let why = "It starts when another run ends.";
            return state(Stage::Waiting.words(), Tone::Idle, why.into());
        }
        match self.make.stage(&p.number) {
            Some(true) => {
                if self
                    .make
                    .work
                    .as_ref()
                    .is_some_and(|w| w.task == Task::Compute)
                    && let Some(now) = self.make.standing(&p.number)
                {
                    return going(&now);
                }
                let word = match self.make.work.as_ref().map(|w| w.task) {
                    Some(Task::Compute) => "In HEC-RAS",
                    Some(Task::Geometry) => "Geometry preprocessor",
                    _ => "Pre-compute",
                };
                return state(word, Tone::Going, String::new());
            }
            Some(false) => {
                let why = "Another plan goes first.";
                return state(Stage::Waiting.words(), Tone::Idle, why.into());
            }
            None => {}
        }
        if let Some(why) = self.make.failed.get(&p.number) {
            return state("Failed", Tone::Bad, why.clone());
        }
        if let Some(r) = self.unresolved_in_hec_ras(&p.number) {
            return state("Unknown", Tone::Warn, unresolved(r));
        }
        if let Some(r) = self.without_results_in_hec_ras(p) {
            let (tone, word) = hec_ras_status(r);
            return state(word, tone, r.why().unwrap_or_default().into());
        }
        // A plain fact and no fault of the plan. A run can still come of it.
        let old = !self.hec_ras && self.preprocessed_by_another(p);
        let latest = self.latest(&p.number);
        let latest = latest.filter(|r| !old || r.status != Status::Refused);
        // Why an earlier input was refused or failed does not hold for the present one.
        if let Some(r) = latest.filter(|r| {
            matches!(r.status, Status::Written | Status::Unknown) || p.age_of(r) == Age::Present
        }) {
            let message = || r.message.clone().unwrap_or_default();
            let comparison_notes = || {
                let notes = r
                    .output
                    .as_ref()
                    .and_then(|path| self.compared.get(path))
                    .and_then(Job::ready)
                    .and_then(|result| result.as_ref().ok())
                    .map(|comparison| comparison.notes.join(" "))
                    .unwrap_or_default();
                if notes.is_empty() {
                    notes
                } else {
                    format!(" {notes}")
                }
            };
            return match r.status {
                Status::Unknown | Status::Starting | Status::Running => {
                    let settle = r.unresolved() && !r.other_window;
                    let text = message() + if settle { SETTLE_HINT } else { "" };
                    state("Unknown", Tone::Warn, text)
                }
                Status::Refused => state("Can't run", Tone::Warn, message()),
                Status::Failed => state("Failed", Tone::Bad, message()),
                Status::Cancelled => state("Stopped", Tone::Idle, String::new()),
                Status::Written if r.output.is_some() && p.age_of(r) == Age::Edited => state(
                    "Edited since run",
                    Tone::Warn,
                    "The plan was edited after its last run. Run it again for results of the plan \
                     as it is now."
                        .into(),
                ),
                Status::Written => match r.output.as_deref().map(|o| self.verdict(o)) {
                    Some(Verdict::Working) => {
                        state(Stage::Comparing.words(), Tone::Idle, String::new())
                    }
                    Some(Verdict::Matches(d, unit)) => {
                        let text =
                            Self::verdict_text(&d, unit) + &comparison_notes() + &caveats(p, r);
                        state("Matches", Tone::Good, text)
                    }
                    Some(Verdict::Differs(d, unit)) => {
                        let word = {
                            // As fine as what counts as a match.
                            let places = if unit == "m" { 3 } else { 2 };
                            format!("Differs {:.places$} {unit}", d.largest)
                        };
                        let text =
                            Self::verdict_text(&d, unit) + &comparison_notes() + &caveats(p, r);
                        state(&word, Tone::Warn, text)
                    }
                    Some(Verdict::Not(why)) => {
                        state("Done, not compared", Tone::Warn, why + &caveats(p, r))
                    }
                    Some(Verdict::None) => {
                        let why = "There are no HEC-RAS results of this plan to compare with.";
                        state("Done", Tone::Good, why.to_owned() + &caveats(p, r))
                    }
                    None => state(
                        "Results gone",
                        Tone::Idle,
                        "The results file was removed.".into(),
                    ),
                },
            };
        }
        match &p.input {
            Input::Ready { .. } => {
                let mut hint = match latest {
                    Some(_) => "Not run since its files were made again.".to_owned(),
                    None => "Not run with this engine yet.".to_owned(),
                };
                if p.native_results.is_some() {
                    hint = format!("It has results from HEC-RAS {}. {hint}", p.results_from);
                }
                if old {
                    let word = format!("Preprocessed with {}", p.written_by);
                    return state(&word, Tone::Idle, hint.replace("  ", " "));
                }
                let ready = match self.can_run(p) {
                    Can::No(word, why) => return state(&word, Tone::Warn, format!("{why} {hint}")),
                    Can::Yes => "Ready",
                    Can::Unknown => {
                        let with = self.solver.in_words();
                        let when = "is checked when you select or tick the plan";
                        hint = format!(
                            "{hint} Its files are there. Whether {with} can run it {when}."
                        );
                        "Prepared"
                    }
                };
                let (word, tone) = match (&p.native_results, p.problems.is_empty()) {
                    (_, false) => (format!("{ready}, inputs missing"), Tone::Warn),
                    (Some(_), true) => ("HEC-RAS results".into(), Tone::Good),
                    (None, true) => (ready.into(), Tone::Idle),
                };
                state(&word, tone, hint.replace("  ", " "))
            }
            Input::Missing { reason, .. } if p.flow_kind == "unsteady" => {
                let missing = format!("Missing: {reason}.");
                if let Some(early) = self.early(p) {
                    let why = refusals::reasons(&early.refusals).join(" ");
                    let hint = format!("No solver of the engine can run it. {why}");
                    return state("Can't run", Tone::Warn, hint);
                }
                if p.native_results.is_none() {
                    return state("Not prepared", Tone::Warn, missing);
                }
                let from = format!("It has results from HEC-RAS {}.", p.results_from);
                let hint = format!("{} {missing}", from.replace(" .", "."));
                state("Results, not prepared", Tone::Warn, hint)
            }
            Input::Missing { reason, .. } => {
                let kind = match p.flow_kind {
                    "steady" => "Steady flow",
                    "quasi-unsteady" => "Quasi-unsteady",
                    _ => "No flow file",
                };
                state(kind, Tone::Idle, format!("Not run here: {reason}."))
            }
        }
    }

    /// Whether what is chosen to run plans can run this one, whose files are there. The engine is not
    /// asked here.
    fn can_run(&self, p: &PlanRow) -> Can {
        if self.hec_ras {
            return Can::Yes;
        }
        let solver = self.solver;
        if let Some(why) = self.choose_again() {
            return Can::No("Choose again".into(), format!("{why}."));
        }
        let not_with = || format!("Not with {}", solver.label());
        if let Some(why) = self.unfit(solver, [p]) {
            return Can::No(not_with(), format!("{why}."));
        }
        let Some(key) = self.key_of(p) else {
            return Can::Unknown;
        };
        let assessment = match self.answer(&key, solver) {
            None => return Can::Unknown,
            Some(Err(why)) => return Can::No("Could not be checked".into(), why.clone()),
            Some(Ok(a)) if a.supported => return Can::Yes,
            Some(Ok(a)) => a,
        };
        if needs(assessment).is_some() {
            let means = consequence(assessment);
            return Can::No("Needs permission".into(), format!("With it, {means}"));
        }
        match self.others(p).first() {
            Some((other, a)) => {
                let with = needs(a).map_or("", |_| " with your permission");
                Can::No(
                    not_with(),
                    format!("The {} solver can run it{with}.", other.label()),
                )
            }
            None if self.none_runs(&key) => Can::No(
                "Can't run".into(),
                "No solver of the engine can run it.".into(),
            ),
            None => {
                let others = "The other solvers are asked before it runs.";
                Can::No(not_with(), others.into())
            }
        }
    }

    /// The plans, each with a box to run it, grouped by geometry.
    pub(super) fn plan_list(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let path = std::path::absolute(&project.path).unwrap_or_else(|_| project.path.clone());
        ui.horizontal(|ui| {
            if ui.button("Make a copy…").clicked() {
                self.start_copy(ctx, &project);
            }
            // The project's name is at the top. Copies of it differ in their folder.
            ui.add(egui::Label::new(super::folder_name(&path)).truncate())
                .on_hover_text(path.display().to_string());
        });
        let plans = &project.plans;
        self.run_bar(ui, ctx, plans);
        ui.add_space(4.0);

        let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
        for (i, p) in plans.iter().enumerate() {
            match groups.iter_mut().find(|(g, _)| *g == p.geometry) {
                Some((_, rows)) => rows.push(i),
                None => groups.push((&p.geometry, vec![i])),
            }
        }
        let mut chosen = None;
        let mut visible = Vec::new();
        egui::ScrollArea::vertical()
            .id_salt("plans")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (geometry, rows) in &groups {
                    if groups.len() == 1 {
                        for &i in rows {
                            visible.push(self.plan_row(ui, i, &plans[i], &mut chosen));
                        }
                        continue;
                    }
                    let id = ui.make_persistent_id(("geometry", geometry));
                    let name = match plans[rows[0]].geometry_title.as_str() {
                        "" if geometry.is_empty() => "No geometry",
                        "" => geometry,
                        title => title,
                    };
                    egui::collapsing_header::CollapsingState::load_with_default_open(
                        ui.ctx(),
                        id,
                        true,
                    )
                    .show_header(ui, |ui| self.group_header(ui, name, geometry, plans, rows))
                    .body_unindented(|ui| {
                        for &i in rows {
                            visible.push(self.plan_row(ui, i, &plans[i], &mut chosen));
                        }
                    });
                }
                // In list order, skipping folded groups. Leave keys in every other widget alone.
                if let Some(at) = visible
                    .iter()
                    .position(|(_, row, tick)| row.has_focus() || tick.has_focus())
                {
                    let pressed =
                        |key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
                    let next = if pressed(egui::Key::ArrowDown) {
                        (at + 1).min(visible.len() - 1)
                    } else if pressed(egui::Key::ArrowUp) {
                        at.saturating_sub(1)
                    } else {
                        return;
                    };
                    ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
                    let (i, row, _) = &visible[next];
                    row.request_focus();
                    row.scroll_to_me(None);
                    chosen = Some(*i);
                }
            });
        if let Some(i) = chosen {
            self.select(i, ctx);
        }
    }

    fn group_header(
        &mut self,
        ui: &mut Ui,
        name: &str,
        geometry: &str,
        plans: &[PlanRow],
        rows: &[usize],
    ) {
        let ready = |i: &&usize| self.can_tick(&plans[**i]);
        let numbers: Vec<&String> = rows
            .iter()
            .filter(ready)
            .map(|&i| &plans[i].number)
            .collect();
        let on = numbers.iter().filter(|n| self.ticked.contains(**n)).count();
        let mut all = on > 0 && on == numbers.len();
        let text = RichText::new(name).strong();
        let tick = egui::Checkbox::new(&mut all, text).indeterminate(on > 0 && on < numbers.len());
        let tick = ui
            .add_enabled(!numbers.is_empty(), tick)
            .on_hover_text(format!("{geometry}: {}", count(rows.len(), "plan")));
        if tick.changed() {
            for n in numbers {
                if all {
                    self.ticked.insert(n.clone());
                } else {
                    self.ticked.remove(n);
                }
            }
        }
    }

    fn plan_row(
        &mut self,
        ui: &mut Ui,
        i: usize,
        p: &PlanRow,
        chosen: &mut Option<usize>,
    ) -> (usize, egui::Response, egui::Response) {
        let state = self.state(p);
        let size = egui::vec2(ui.available_width(), look::ROW);
        let across = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(size, across, |ui| {
            let ready = self.can_tick(p);
            let mut on = ready && self.ticked.contains(&p.number);
            let tick = ui
                .add_enabled(ready, egui::Checkbox::without_text(&mut on))
                .on_hover_text("Space to tick or clear");
            tick.widget_info(|| {
                let name = format!("Tick {}", p.title);
                egui::WidgetInfo::selected(egui::Role::CheckBox, ready, on, name)
            });
            if tick.clicked() {
                tick.request_focus();
            }
            let selected = i == self.selected;
            let title = if selected {
                RichText::new(&p.title).strong()
            } else {
                RichText::new(&p.title)
            };
            let status = state.tone.text(ui, &state.word).small();
            let current = if p.current {
                "\nThe project's current plan"
            } else {
                ""
            };
            let mut hint = format!("{}{current}\n{}", p.number, state.hint);
            if !p.problems.is_empty() {
                hint = format!("{}\n{}", hint.trim_end(), problems(p));
            }
            let row = egui::Button::new((title.atom_shrink(true), Atom::grow(), status))
                .truncate()
                .selected(selected)
                .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                .min_size(egui::vec2(ui.available_width(), look::ROW));
            hint.push_str("\nUp and Down to select, Space to tick or clear");
            let name = format!("{} {}", p.title, state.read);
            let row = ui.add(row).on_hover_text(hint).accessible_name(name);
            // egui also counts Space as a click on the focused button.
            let space = row.has_focus()
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space));
            if row.clicked() && !space {
                row.request_focus();
                *chosen = Some(i);
            }
            if ready && space {
                on = !on;
            }
            if tick.changed() || ready && space {
                if on {
                    self.ticked.insert(p.number.clone());
                } else {
                    self.ticked.remove(&p.number);
                }
            }
            (i, row, tick)
        })
        .inner
    }

    fn run_progress(&mut self, ui: &mut Ui) {
        if self.busy() {
            look::card(ui, |ui| {
                let (going, waiting) = (self.running.len(), self.queue.len());
                let all = self.overall();
                ui.horizontal(|ui| {
                    ui.strong(all.counted());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button("Stop")
                            .on_hover_text("Stops the runs that are going and those that wait")
                            .clicked()
                        {
                            self.stop_all();
                        }
                    });
                });
                look::progress(ui, all.share);
                let more = [(self.comparing(), "being compared"), (waiting, "waiting")];
                let more = more.iter().filter(|(n, _)| *n > 0);
                let more: String = more.map(|(n, what)| format!(", {n} {what}")).collect();
                let count = format!("{going} running{more}");
                let far = [count.clone(), all.outlook()].join(", ");
                let far = RichText::new(far.trim_end_matches(", ")).small();
                let far = ui.add(egui::Label::new(far).truncate());
                look::read_as(&far, &count);
            });
        }
        self.make_bar(ui);
        self.before_bar(ui);
    }

    fn ticked_buttons(&mut self, ui: &mut Ui, plans: &[PlanRow], ctx: &egui::Context) {
        let mut left = super::steps::LeftOut::default();
        let mut ticked = Vec::new();
        let mut indices = Vec::new();
        let mut run = Vec::new();
        for (i, p) in plans
            .iter()
            .enumerate()
            .filter(|(_, p)| self.can_tick(p) && self.ticked.contains(&p.number))
        {
            ticked.push(p);
            if !left.skips(self, p, Task::Compute) {
                indices.push(i);
                run.push(p);
            }
        }
        let n = run.len();
        let unfit = if n == 0 && !ticked.is_empty() {
            Some(left.reasons().collect::<Vec<_>>().join("\n"))
        } else {
            self.why_not_now(&run, ctx)
        };
        look::dense(ui);
        ui.spacing_mut().item_spacing.x = 3.;
        ui.spacing_mut().button_padding.x = 4.;
        ui.horizontal_wrapped(|ui| {
            let can = n > 0 && unfit.is_none() && !self.busy();
            let text = match n {
                0 => "Run ticked plans".into(),
                n => format!("Run {}", count(n, "ticked plan")),
            };
            let run = primary(ui, can, &text);
            if run.clicked() {
                self.run_chosen(&indices, ctx);
            } else if let Some(why) = &unfit {
                run.ctx
                    .accesskit_node_builder(run.id, |node| node.set_description(why));
                run.on_disabled_hover_text(why);
            }
            self.step_menu(ui, &ticked, ctx);
            if ui.button("All").clicked() {
                self.ticked = plans
                    .iter()
                    .filter(|p| self.can_tick(p))
                    .map(|p| p.number.clone())
                    .collect();
            }
            if ui.button("None").clicked() {
                self.ticked.clear();
            }
        });
        left.show(ui);
    }

    /// The button that runs the ticked plans, how they run, and how far they are.
    fn run_bar(&mut self, ui: &mut Ui, ctx: &egui::Context, plans: &[PlanRow]) {
        super::frame::steady(ui, "run ticked plans", |ui| {
            self.ticked_buttons(ui, plans, ctx);
        });
        self.run_progress(ui);
        for note in self.project.iter().flat_map(|p| &p.notes) {
            look::says(ui, Tone::Warn, note);
        }
        // The runs that were asked for keep what was chosen then.
        let fixed = self.before.is_some();
        let row = ui.horizontal_wrapped(|ui| {
            if fixed {
                ui.disable();
            }
            let plans = self.chosen_for(plans);
            let choices = OFFERED.map(|s| (s, self.unfit(s, plans.iter().copied())));
            let native = match self.tools(ctx) {
                None => Some("Looking for HEC-RAS".into()),
                Some(tools) => tools.problem(Task::Compute),
            };
            let unknown = self.settings.choices.unknown()[0].map(str::to_owned);
            let shown = if self.hec_ras {
                HEC_RAS
            } else {
                unknown.as_deref().unwrap_or(self.solver.label())
            };
            egui::ComboBox::from_id_salt("solver")
                .width(80.0)
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for (s, why) in choices {
                        ui.add_enabled_ui(why.is_none(), |ui| {
                            let on = shown == s.label();
                            let item = look::choice(ui, on, solver_text(s.label().into(), s))
                                .on_hover_text(s.about())
                                .on_disabled_hover_text(why.unwrap_or_default());
                            if item.clicked() {
                                self.choose(Chosen::Solver(s), ctx);
                            }
                        });
                    }
                    ui.separator();
                    ui.add_enabled_ui(native.is_none(), |ui| {
                        let item = look::choice(ui, self.hec_ras, HEC_RAS)
                            .on_hover_text(ITSELF)
                            .on_disabled_hover_text(native.unwrap_or_default());
                        if item.clicked() {
                            self.choose(Chosen::HecRas, ctx);
                        }
                    });
                })
                .response
                .on_hover_text("What runs the plans");
            if self.hec_ras {
                self.release_choice(ui, ctx, &plans);
                return None;
            }
            self.version_choice(ui, ctx, &plans);
            Some(plans.iter().any(|p| self.can_follow(p)))
        });
        let Some(can_follow) = row.inner else {
            return;
        };
        for why in self.not_used() {
            look::says(ui, Tone::Warn, why);
        }
        // Or a word could stand at the end of a line, and its number at the start of the next.
        ui.horizontal_wrapped(|ui| {
            if fixed {
                ui.disable();
            }
            let label = ui
                .label("At once")
                .on_hover_text("Plans that run at the same time. Large 2D plans need much memory.");
            let field = egui::DragValue::new(&mut self.at_once).range(1..=cores());
            if settled(&ui.add(field).labelled_by(label.id)) {
                self.choose(Chosen::AtOnce(self.at_once), ctx);
            }
            let label = ui
                .add(egui::Label::new("Threads each").extend())
                .on_hover_ui(|ui| self.thread_hint(ui));
            let field = egui::DragValue::new(&mut self.threads).range(1..=most_threads());
            let response = ui
                .add(field)
                .labelled_by(label.id)
                .on_hover_ui(|ui| self.thread_hint(ui));
            if settled(&response) {
                self.choose(Chosen::Threads(self.threads), ctx);
            }
            if can_follow {
                let follow = ui.checkbox(&mut self.follow_ras, FOLLOW);
                if follow.on_hover_text(FOLLOW_HINT).changed() {
                    self.choose(Chosen::Follow(self.follow_ras), ctx);
                }
            }
        });
    }

    fn thread_limit(&self, plan: &PlanRow) -> Option<u64> {
        let key = self.key_of(plan)?;
        let a = self.answer(&key, self.solver)?.as_ref().ok()?;
        a.thread_limit(self.threads)
    }

    fn thread_hint(&self, ui: &mut Ui) {
        ui.label("One is the engine's recommended setting.");
        let mut limits = Vec::new();
        for plan in self.startable() {
            if let Some(n) = self.thread_limit(plan) {
                let limit = match n {
                    1 => "One thread".into(),
                    _ => format!("At most {n} threads"),
                };
                group(&mut limits, limit, plan.number.clone());
            }
        }
        for (limit, plans) in limits {
            ui.label(format!("{limit}: {}", names(&plans)));
        }
    }

    /// The HEC-RAS version the engine solves as.
    fn version_choice(&mut self, ui: &mut Ui, ctx: &egui::Context, plans: &[&PlanRow]) {
        let Some(known) = self.description().map(|d| d.versions.clone()) else {
            return;
        };
        if known.is_empty() && self.gone()[1].is_none() {
            return;
        }
        // What the runs are asked for, when that is one version for all.
        let mut used = plans.iter().map(|p| self.version_for(p));
        let first = used.next().flatten();
        let shown = first.filter(|v| used.all(|n| n == Some(*v)));
        let shown = shown.or(self.version);
        let name = |v: Version| format!("as {}", v.release());
        let [_, unknown] = self.settings.choices.unknown();
        let on = |v| unknown.is_none() && self.version == v;
        let saved = unknown.map(|saved| format!("as {saved}"));
        let shown = saved.or(shown.map(name));
        let shown = shown.unwrap_or_else(|| "as authored".into());
        let mut picked = None;
        egui::ComboBox::from_id_salt("solve as")
            .width(70.0)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                let nearest = "Nearest to each plan's version";
                if look::choice(ui, on(None), nearest).clicked() {
                    picked = Some(Chosen::SolveAs(None));
                }
                for v in known {
                    let why = self.not_as(v, plans.iter().copied());
                    ui.add_enabled_ui(why.is_none(), |ui| {
                        let text = format!("HEC-RAS {}", v.release());
                        let item = look::choice(ui, on(Some(v)), text)
                            .on_disabled_hover_text(why.unwrap_or_default());
                        if item.clicked() {
                            picked = Some(Chosen::SolveAs(Some(v)));
                        }
                    });
                }
            })
            .response
            .on_hover_text(
                "The HEC-RAS version the engine solves as, whatever version wrote the plan",
            );
        if let Some(choice) = picked {
            self.choose(choice, ctx);
        }
    }

    pub(super) fn plan_details(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let Some(p) = self.plan().cloned() else {
            ui.label("This project lists no plans.");
            return;
        };
        egui::ScrollArea::vertical()
            .id_salt("plan details")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(4.0);
                let geometry = if p.geometry_title.is_empty() {
                    &p.geometry
                } else {
                    &p.geometry_title
                };
                let title = RichText::new(format!("{} · {}", p.number, p.title)).strong();
                ui.add(egui::Label::new(title).truncate());
                let info = if p.authored_in.is_empty() {
                    geometry.clone()
                } else {
                    format!("{geometry}  •  HEC-RAS {}", p.authored_in)
                };
                ui.add(egui::Label::new(RichText::new(info).small()).truncate());
                if let Some(e) = &p.error {
                    look::says(ui, Tone::Bad, e);
                    return;
                }
                self.steps(ui, ctx, &p);
                if !p.window.is_empty() {
                    ui.small(&p.window);
                }
                self.plan_status(ui, ctx, &p);
                missing_inputs(ui, &p);
                if let Input::Ready {
                    passed_over: Some(why),
                    path,
                    ..
                } = &p.input
                {
                    let used = path.file_name().unwrap_or_default().to_string_lossy();
                    look::says(ui, Tone::Warn, format!("{why}. {used} is used instead."));
                }
                if let Some(edit) = p.edits() {
                    let why = if self.hec_ras {
                        "HEC-RAS will prepare this again."
                    } else {
                        "The engine does not see those edits until the plan is prepared again."
                    };
                    look::says(ui, Tone::Warn, format!("{edit}. {why}"));
                }
                if self.input().is_some() {
                    self.solvers(ui, ctx);
                }
                what_hec_ras_said(ui, &p);
                ui.collapsing("Files and intervals", |ui| plan_files(ui, &p));
                if !self.hec_ras
                    && let Some(limit) = self.thread_limit(&p)
                {
                    ui.label(thread_note(limit));
                }
            });
    }

    /// The plan's state in full, with the results there are to look at.
    fn plan_status(&mut self, ui: &mut Ui, ctx: &egui::Context, p: &PlanRow) {
        let (mut view, mut show) = (None, None);
        ui.add_space(4.0);
        look::card(ui, |ui| {
            let state = self.state(p);
            let ran_or_ready =
                self.active(&p.number).is_none() && matches!(p.input, Input::Ready { .. });
            // A run says its stage itself.
            if self.make.standing(&p.number).is_none() && self.active(&p.number).is_none() {
                look::state(ui, state.tone, &state.word);
            }
            if let Some(a) = self.active(&p.number) {
                if a.run.standing().reports == Some(false) {
                    ui.small(UNREPORTED);
                }
                if p.native_results.is_some() {
                    ui.small("It is compared with the HEC-RAS results when it is done.");
                }
            } else if let Input::Missing { reason, .. } = &p.input
                && p.flow_kind == "unsteady"
            {
                let useless = self.early_box(ui, p, ctx);
                let failed = self.make.failed.contains_key(&p.number);
                if let Some(why) = self
                    .runner(p, Task::Prepare, None)
                    .0
                    .err()
                    .filter(|_| failed || !self.rust_first(p, Task::Prepare, None))
                {
                    ui.small(why);
                    if (!useless || self.early_other(p).is_some())
                        && ui.button("Look for HEC-RAS again").clicked()
                    {
                        self.make.look_again();
                    }
                }
                ui.small(format!("{reason}."));
            }
            if !p.results_not_read.is_empty() {
                // The same file can be of no use as an input, which is said already.
                let said = match &p.input {
                    Input::Ready { passed_over, .. } => passed_over.as_deref().unwrap_or_default(),
                    Input::Missing { reason, .. } => reason,
                };
                let not_said = p.results_not_read.iter().filter(|why| !said.contains(*why));
                let mut text: String = not_said.map(|why| format!("{why}. ")).collect();
                if p.native_results.is_some() {
                    text += "Older results of HEC-RAS are used instead.";
                }
                if !text.is_empty() {
                    ui.small(text.trim_end());
                }
            }
            let output = self.latest(&p.number).and_then(|r| r.output.clone());
            if output.is_some() || p.native_results.is_some() {
                ui.horizontal_wrapped(|ui| {
                    if let Some(out) = output {
                        if ui.button("View results").clicked() {
                            view = Some(out.clone());
                        }
                        if ui.button("Show on map").clicked() {
                            show = Some(out);
                        }
                    }
                    if let Some(native) = &p.native_results
                        && ui.button("View HEC-RAS results").clicked()
                    {
                        view = Some(native.clone());
                    }
                });
            }
            // Under the buttons, which then stay where they are when the comparison comes in.
            let unresolved = self.latest(&p.number).is_some_and(Record::unresolved)
                || self.unresolved_in_hec_ras(&p.number).is_some()
                || self.without_results_in_hec_ras(p).is_some();
            if (ran_or_ready || unresolved) && !state.hint.is_empty() {
                ui.label(&state.hint);
            }
        });
        if let Some(path) = view {
            self.view_results(path, ctx);
        }
        if let Some(path) = show {
            self.enlarged = false;
            self.load_map(path, ctx);
        }
    }

    /// The one button on a plan's page that leads on, and so stands out. It is none of them where the
    /// person has to decide about a risk or to install something first.
    pub(super) fn lead(&self, p: &PlanRow) -> Lead {
        if self.hec_ras {
            // It prepares the plan by itself.
            return Lead::Run;
        }
        if lacks_files(p) {
            return match self.early(p) {
                Some(_) => Lead::Another,
                None => Lead::Prepare,
            };
        }
        // Where another solver, a permission or another version is all it takes, a question says so.
        let none = self.key_of(p).is_some_and(|key| self.none_runs(&key));
        if none && !self.preprocessed_by_another(p) {
            Lead::Another
        } else {
            Lead::Run
        }
    }

    /// A run of a plan in HEC-RAS that nobody in this window can say the end of.
    fn unresolved_in_hec_ras(&self, plan: &str) -> Option<&NativeRun> {
        let mut runs = self.project.iter().flat_map(|p| &p.hec_ras_runs);
        runs.find(|r| r.plan == plan && r.unresolved())
    }

    /// The runs that HEC-RAS has finished while something is in the way of their files.
    pub(super) fn kept_back(&self) -> impl Iterator<Item = &NativeRun> {
        let runs = self.project.iter().flat_map(|p| &p.hec_ras_runs);
        runs.filter(|r| r.waits)
    }

    /// The last run of a plan in HEC-RAS when it was lost or failed, unless something newer says how the
    /// plan is.
    fn without_results_in_hec_ras(&self, p: &PlanRow) -> Option<&NativeRun> {
        // The newest comes first.
        let mut runs = self.project.iter().flat_map(|p| &p.hec_ras_runs);
        let run = runs.find(|r| r.plan == p.number)?;
        let files = [p.input_ms, p.results_ms].into_iter().flatten().max();
        let solver = self.latest(&p.number).map(|r| r.started_unix * 1000);
        let tables = super::steps::tables(p).filter(|_| run.task == Task::Geometry);
        let last = files.max(solver).max(tables.and_then(|f| f.modified_ms)) < Some(run.started_ms);
        let counts = match run.status() {
            // The files it has are as good as they were before HEC-RAS was to make them again.
            _ if run.task != Task::Compute && matches!(p.input, Input::Ready { .. }) => false,
            Status::Unknown => true,
            _ if run.waits => true,
            Status::Failed => !self.edited_since(run),
            _ => false,
        };
        // A failure seen here already has its own step and reason.
        let said = self.make.failed.contains_key(&p.number);
        (last && counts && !said).then_some(run)
    }

    /// Why nothing can be done with the runs and the plans while a project is being read.
    pub(super) fn being_read(&self) -> Option<&'static str> {
        let project = self.project.as_ref().map(|p| &p.path);
        let opening = self.opening.as_ref().map(|(path, _)| path);
        let again = opening.is_some() && opening == project;
        if again || self.make.refresh.is_some() || self.make.more {
            return Some("Reading the project again");
        }
        opening.map(|_| "A project is being opened")
    }

    /// Why nothing can be started for these plans now, neither the engine nor HEC-RAS. A plan is
    /// worked on in one place at a time: the engine would read what HEC-RAS is about to replace.
    pub(super) fn not_now(&self, plans: &[&PlanRow]) -> Option<String> {
        if let Some(why) = self.being_read() {
            return Some(why.into());
        }
        if let Some(b) = &self.batch
            && plans.iter().any(|p| p.number == b.plan)
        {
            return Some("This plan is waiting for a comparison".into());
        }
        if self.before.is_some() {
            return Some("The engine is looking at the plans".into());
        }
        plans.iter().find_map(|p| {
            let n = &p.number;
            if self.later.iter().any(|b| b.runs_later(n)) {
                return Some(format!("{n} runs after Pre-compute"));
            }
            if let Some(r) = self.unresolved_in_hec_ras(n) {
                return Some(format!("{n}: {}", unresolved(r)));
            }
            if let Some(run) = self.runs.iter().find(|r| r.plan == *n && r.unresolved()) {
                if run.other_window {
                    return Some(format!(
                        "{n} is open in another window and will appear here when it closes."
                    ));
                }
                return Some(format!(
                    "It isn't known whether {n} is still running. If you know it has stopped, \
                     choose “It isn't running any more” under Runs."
                ));
            }
            if self.active(n).is_some() {
                return Some(format!("The engine is running {n}"));
            }
            if self.waiting(n) {
                return Some(format!("{n} already waits to be run"));
            }
            self.make.stage(n).map(|now| match now {
                true => format!("HEC-RAS is working on {n}"),
                false => format!("{n} already waits for HEC-RAS"),
            })
        })
    }

    /// Why these plans cannot be run now, whatever the engine says of them.
    pub(super) fn why_not_now(
        &mut self,
        plans: &[&PlanRow],
        ctx: &egui::Context,
    ) -> Option<String> {
        if let Some(why) = self.not_now(plans) {
            return Some(why);
        }
        if self.hec_ras {
            self.tools(ctx);
            return self.native_problem();
        }
        if self.description().is_none() {
            return Some("The engine is not ready".into());
        }
        if let Some(why) = self.choose_again() {
            return Some(why);
        }
        let not_as = self
            .version
            .and_then(|v| self.not_as(v, plans.iter().copied()));
        not_as.map(Into::into)
    }
}

/// What to know about a run and the HEC-RAS results it is compared with: another HEC-RAS version, or
/// changes of the plan after either.
fn caveats(p: &PlanRow, r: &Record) -> String {
    let mut text = String::new();
    let from = &p.results_from;
    if let Some(v) = r.solved_as().map(Version::release)
        && !from.is_empty()
        && v != from
    {
        text += &format!(" This run was solved as {v} and the HEC-RAS results are from {from}.");
    }
    if let Some(note) = steps_note(r) {
        text += &format!(" {note}");
    }
    if p.age_of(r) == Age::MadeAgain {
        text = format!("{text} {MADE_AGAIN}");
    }
    if p.age_of_results() == Age::Edited {
        text = format!("{text} {OLD_RESULTS}");
    }
    text
}

/// What came of the time steps that did not converge, when there were any.
pub(super) fn steps_note(r: &Record) -> Option<String> {
    let steps = |n: u64| match n {
        1 => "1 time step".to_owned(),
        _ => format!("{n} time steps"),
    };
    let was = |n: u64| if n == 1 { "was" } else { "were" };
    let (redone, kept) = (r.steps_redone(), r.steps_not_converged());
    let mut notes = Vec::new();
    if redone > 0 {
        notes.push(format!(
            "{} did not converge and {} taken again in smaller pieces, which HEC-RAS does not do. \
             To compare with HEC-RAS, run it with \"{FOLLOW}\".",
            steps(redone),
            was(redone)
        ));
    }
    if kept > 0 {
        let how = if redone > 0 {
            "even in the smallest pieces"
        } else {
            "as HEC-RAS does"
        };
        notes.push(format!(
            "{} did not converge and {} kept, {how}. Results can be off there.",
            steps(kept),
            was(kept)
        ));
    }
    (!notes.is_empty()).then(|| notes.join(" "))
}

enum Can {
    Yes,
    /// In a word, and why.
    No(String, String),
    /// The engine has not looked at it yet.
    Unknown,
}

/// Whether it is a plan that HEC-RAS can be asked to compute.
fn can_be_computed(p: &PlanRow) -> bool {
    p.error.is_none() && p.flow_kind == "unsteady"
}

fn problems(p: &PlanRow) -> String {
    let all = p.problems.iter();
    let all: Vec<String> = all.map(|x| format!("{}: {}", x.what, x.detail)).collect();
    all.join("\n")
}

/// What HEC-RAS said and wrote beside the plan's files and results. It can be long, so it is below what
/// can be done with the plan.
fn what_hec_ras_said(ui: &mut Ui, p: &PlanRow) {
    let mut say = |text: String| look::says(ui, Tone::Warn, text);
    if let Some(messages) = &p.input_messages {
        say(format!(
            "While HEC-RAS made the plan's files, it showed this, and nobody saw it:\n{messages}"
        ));
    }
    if let Some(messages) = &p.messages {
        say(format!(
            "While HEC-RAS computed the plan, it showed this, and nobody saw it:\n{messages}"
        ));
    }
    if let Some(files) = &p.not_kept {
        say(format!(
            "HEC-RAS also wrote files that could not be kept with the results:\n{files}"
        ));
    }
    if let Some(folder) = p.also_written.first().and_then(|f| f.parent()) {
        let names = p.also_written.iter().filter_map(|f| f.file_name());
        let names: Vec<_> = names.map(|n| n.to_string_lossy()).collect();
        ui.label(format!(
            "With its results HEC-RAS also wrote {}. It worked on a copy, so files with these names \
             in or beside your project are as they were. The new ones are in",
            names.join(" and ")
        ));
        ui.small(folder.display().to_string());
    }
}

/// What the plan's files name and the project does not have.
fn missing_inputs(ui: &mut Ui, p: &PlanRow) {
    if p.problems.is_empty() {
        return;
    }
    ui.add_space(4.0);
    look::card(ui, |ui| {
        look::says(ui, Tone::Warn, "Missing from this project");
        for x in &p.problems {
            ui.label(format!("{}:", x.what));
            ui.indent(&x.what, |ui| ui.monospace(&x.detail));
        }
        ui.small(if matches!(p.input, Input::Ready { .. }) {
            "The engine reads the input HEC-RAS already prepared, so it can still run this plan. \
             HEC-RAS needs these to prepare or compute it again."
        } else {
            "HEC-RAS needs these to prepare or compute this plan."
        });
    });
}

fn plan_files(ui: &mut Ui, p: &PlanRow) {
    if let Input::Ready { path, kind, .. } = &p.input {
        ui.label(match kind {
            InputKind::PreSolve => "The engine reads the input HEC-RAS prepared:",
            InputKind::Completed => {
                "The engine reads the inputs in the HEC-RAS results file and ignores its results:"
            }
        });
        path_label(ui, path);
    }
    egui::Grid::new("plan")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            let mut row = |k: &str, v: &str| {
                ui.strong(k);
                ui.label(if v.is_empty() { "not stated" } else { v });
                ui.end_row();
            };
            row("Short identifier", &p.short_id);
            row("Flow type", p.flow_kind);
            row("Geometry", &p.geometry);
            row("Flow file", &p.flow);
            for (k, v) in &p.intervals {
                row(k, v);
            }
            row("Program version", &p.program_version);
        });
}

/// A run's results and those of HEC-RAS that they are to be compared with.
pub(super) type Pair = (PathBuf, PathBuf);

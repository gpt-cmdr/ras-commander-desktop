//! The runs, their results and how those compare.

use super::*;
use ras_gui_core::native::{NativeRun, Outcome, Task};
use ras_gui_core::project::Age;
use ras_gui_core::refusals;

impl App {
    /// The number of the plan that a file belongs to, and what of that plan it is. Plans can share
    /// a geometry: it is the selected one's when that has it.
    pub(super) fn what_is(&self, file: &Path) -> Option<(String, String)> {
        let is = |path: Option<&PathBuf>| path.is_some_and(|p| p == file);
        if let Some(run) = self.runs.iter().find(|r| is(r.output.as_ref())) {
            return Some((run.plan.clone(), run_name(run)));
        }
        let what = |p: &PlanRow| {
            let input = match &p.input {
                Input::Ready { path, .. } => Some(path),
                Input::Missing { hdf, .. } => hdf.as_ref(),
            };
            let what = if is(p.native_results.as_ref()) {
                NATIVE
            } else if is(input) {
                "input, not computed"
            } else if is(p.geometry_hdf.as_ref()) {
                "geometry"
            } else {
                return None;
            };
            Some((p.number.clone(), what.to_owned()))
        };
        let before = self.project.iter().flat_map(|p| &p.hec_ras_runs);
        let mut before = before.filter(|r| is(r.output.as_ref()));
        let before = || before.next().map(|r| (r.plan.clone(), hec_ras_run_name(r)));
        let plans = self.project.iter().flat_map(|p| &p.plans);
        let now = self.plan().into_iter().chain(plans).find_map(what);
        now.or_else(before)
    }

    /// What HEC-RAS computed for a plan besides the results that count as the plan's.
    pub(super) fn other_hec_ras_results(&self, plan: &PlanRow) -> Vec<(String, PathBuf)> {
        let runs = self.project.iter().flat_map(|p| &p.hec_ras_runs);
        let runs = runs.filter(|r| r.plan == plan.number && r.output != plan.native_results);
        runs.filter_map(|r| Some((hec_ras_run_name(r), r.output.clone()?)))
            .collect()
    }

    /// A file on the map or in the results by its plan and what it is, with the file itself as a
    /// hint.
    pub(super) fn file_label(&self, ui: &mut Ui, file: &Path) {
        let Some((plan, what)) = self.what_is(file) else {
            path_label(ui, file);
            return;
        };
        let title = self.plan_named(&plan).map_or(&plan, |p| &p.title);
        let words = format!("{title}: {what}");
        let text = match self.of_another_plan(file) {
            true => Tone::Warn.text(ui, &words),
            false => RichText::new(&words),
        };
        let label = ui.add(egui::Label::new(text).truncate());
        look::read_as(&label, &words);
        label.on_hover_text(file.display().to_string());
    }

    /// Whether a file is known to belong to a plan other than the selected one.
    pub(super) fn of_another_plan(&self, file: &Path) -> bool {
        let selected = self.plan().map(|p| &p.number);
        self.what_is(file)
            .is_some_and(|(n, _)| Some(&n) != selected)
    }

    pub(super) fn plan_named(&self, number: &str) -> Option<&PlanRow> {
        let mut plans = self.project.iter().flat_map(|p| &p.plans);
        plans.find(|p| p.number == number)
    }

    /// Shows a run's results on the map, with its plan selected.
    pub(super) fn show_run(&mut self, plan: &str, results: PathBuf, ctx: &egui::Context) {
        if let Ok(i) = self.plan_index(Some(plan)) {
            self.change_plan(i);
            self.check_selected(ctx);
        }
        self.enlarged = false;
        self.load_map(results, ctx);
    }

    /// What has changed in a run's plan since, for a user who would take it for the plan as it is.
    fn changed_since(&self, run: &Record) -> Option<&'static str> {
        match self.plan_named(&run.plan)?.age_of(run) {
            Age::Present => None,
            Age::MadeAgain => Some(MADE_AGAIN),
            Age::Edited => Some(EDITED_SINCE),
        }
    }

    /// Whether a plan was edited since HEC-RAS computed it in this run.
    pub(super) fn edited_since(&self, run: &NativeRun) -> bool {
        let plan = self.plan_named(&run.plan);
        plan.is_some_and(|p| p.edited_ms > Some(run.read_ms))
    }

    /// The same for a results file, whoever computed it.
    fn out_of_date(&self, file: &Path) -> Option<&'static str> {
        let is = |p: &Option<PathBuf>| p.as_deref() == Some(file);
        if let Some(run) = self.runs.iter().find(|r| is(&r.output)) {
            return self.changed_since(run);
        }
        let project = self.project.as_ref()?;
        if let Some(plan) = project.plans.iter().find(|p| is(&p.native_results)) {
            return (plan.age_of_results() == Age::Edited).then_some(OLD_RESULTS);
        }
        let run = project.hec_ras_runs.iter().find(|r| is(&r.output))?;
        self.edited_since(run).then_some(EDITED_SINCE)
    }

    pub(super) fn view_results(&mut self, path: PathBuf, ctx: &egui::Context) {
        let native = self.references(&path).into_iter().next();
        let native = native.filter(|(name, _)| name == NATIVE);
        self.view_against(path, native, ctx);
    }

    /// Reads the results in view again when HEC-RAS has computed their plan anew. `old` are its earlier
    /// results.
    pub(super) fn view_again(&mut self, old: Option<&Path>, ctx: &egui::Context) {
        let Some(v) = self.viewed.take() else { return };
        let native = self.plan().and_then(|p| p.native_results.clone());
        let path = match native {
            Some(new) if Some(v.path.as_path()) == old => new,
            _ => v.path,
        };
        let below = self.below;
        match v.reference {
            Some((name, run)) if name != NATIVE => {
                self.view_against(path, Some((name, run)), ctx);
            }
            _ => self.view_results(path, ctx),
        }
        self.below = below;
    }

    /// Results of the selected plan that `path` can be compared with, HEC-RAS's first.
    pub(super) fn references(&self, path: &Path) -> Vec<(String, PathBuf)> {
        let Some(plan) = self.plan() else {
            return Vec::new();
        };
        let native = plan.native_results.iter();
        let native = native.map(|p| (NATIVE.to_owned(), p.clone()));
        let runs = self.runs.iter().filter(|r| r.plan == plan.number);
        let runs = runs.filter_map(|r| Some((run_name(r), r.output.clone()?)));
        let all = native.chain(runs).chain(self.other_hec_ras_results(plan));
        all.filter(|(_, p)| p != path).collect()
    }

    pub(super) fn view_against(
        &mut self,
        path: PathBuf,
        reference: Option<(String, PathBuf)>,
        ctx: &egui::Context,
    ) {
        let file = path.clone();
        let summary = Job::start(ctx, move || results::summary(&file));
        let comparison = reference.clone().map(|(_, other)| {
            let file = path.clone();
            Job::start(ctx, move || results::compare(&file, &other))
        });
        self.viewed = Some(Viewed {
            path,
            summary,
            reference,
            comparison,
        });
        self.below = Some(Tab::Results);
    }

    pub(super) fn run_list(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let hec_ras = self.project.iter().flat_map(|p| &p.hec_ras_runs);
        let (waiting, hec_ras): (Vec<_>, Vec<_>) = hec_ras.partition(|r| r.waits);
        let mut hec_ras = hec_ras.into_iter().peekable();
        if self.runs.is_empty()
            && self.running.is_empty()
            && waiting.is_empty()
            && hec_ras.peek().is_none()
            && self.make.work.is_none()
        {
            ui.heading("No runs yet");
            ui.label("Tick plans in the list and run them.");
            return;
        }
        let mut view = None;
        let mut show = None;
        let mut stopped = None;
        let (mut settle, mut settle_hec_ras, mut stop) = (None, None, false);
        egui::ScrollArea::vertical().show(ui, |ui| {
            // Their button is only here. What goes on is also above the list of plans.
            for h in waiting {
                self.hec_ras_run(ui, h, &mut view, &mut show, &mut settle_hec_ras);
            }
            for a in &self.running {
                ui.horizontal(|ui| {
                    ui.strong(format!("{} with {}", a.run.plan, a.run.solver.in_words()));
                    if pressed(ui.button("Stop")) {
                        stopped = Some(a.run.plan.clone());
                    }
                });
                ui.scope(|ui| {
                    // The time would stand far from the stage in a wide window.
                    ui.set_max_width(ui.available_width().min(420.0));
                    a.bar(ui, 0.);
                });
                if !a.log.is_empty() {
                    ui.push_id(&a.run.plan, |ui| {
                        ui.collapsing("Engine log", |ui| {
                            let height = ui.text_style_height(&egui::TextStyle::Monospace);
                            let log = egui::ScrollArea::both()
                                .max_height(160.0)
                                .stick_to_bottom(true);
                            // Only the lines in view are laid out.
                            log.show_rows(ui, height, a.log.len(), |ui, rows| {
                                for l in a.log.range(rows) {
                                    let line = egui::Label::new(RichText::new(l).monospace());
                                    ui.add(line.extend());
                                }
                            });
                        });
                    });
                }
            }
            if let Some(work) = &self.make.work {
                let doing = &self.make.doing;
                look::card(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        look::state(ui, Tone::Going, "Running");
                        let rust = doing.who.starts_with("Rust");
                        let who = if rust { "the Rust program" } else { "HEC-RAS" };
                        ui.strong(match &doing.plan {
                            Some(plan) => format!("{plan} in {who}"),
                            None => make::work_name(work.task).into(),
                        });
                        stop = pressed(ui.button("Stop"));
                    });
                    self.make.how_far(ui);
                });
            }
            for r in &self.runs {
                while let Some(h) = hec_ras.next_if(|h| h.started_ms / 1000 >= r.started_unix) {
                    self.hec_ras_run(ui, h, &mut view, &mut show, &mut settle_hec_ras);
                }
                look::card(ui, |ui| {
                    let mut reached = false;
                    ui.horizontal_wrapped(|ui| {
                        let (tone, word) = status(r.status);
                        look::state(ui, tone, word);
                        ui.strong(run_name(r));
                        if r.unresolved() && !r.other_window {
                            let button = self.settle_button(ui, "the solver");
                            reached = button.gained_focus();
                            if button.clicked() {
                                settle = Some(r.clone());
                            }
                        }
                        if let Some(seconds) = r.wall_seconds {
                            ui.label(format!("{seconds:.1} s in total"));
                        }
                        if let Some(took) = r.took() {
                            ui.label(took);
                        }
                        if let Some(what) = r.execution() {
                            let label = ui.label(what);
                            if let Some(note) = r.report["device_note"].as_str() {
                                label.on_hover_text(note);
                            }
                        }
                        if let Some(n) = r.threads() {
                            ui.label(plans::count(n as usize, "thread"));
                        }
                        if let Some(t) = r.accuracy_tier() {
                            let text = format!("accuracy tier: {t}");
                            let tier = match t {
                                "unqualified" => look::says(ui, Tone::Warn, text),
                                _ => ui.label(text),
                            };
                            tier.on_hover_text(
                                "The engine's grade for this kind of plan against HEC-RAS: L1 is \
                                 bitwise, L2 within engineering limits. It is not a check of this \
                                 model.",
                            );
                        }
                    });
                    if !r.unresolved()
                        && let Some(changed) = self.changed_since(r)
                    {
                        look::says(ui, Tone::Warn, changed);
                    }
                    let unqualified = r.unqualified();
                    if !unqualified.is_empty() {
                        let what = refusals::in_words(&unqualified);
                        let text = format!("For testing only, not shown to match HEC-RAS. {what}");
                        look::says(ui, Tone::Warn, text).on_hover_text(unqualified.join("\n"));
                    }
                    if let Some(note) = plans::steps_note(r) {
                        look::says(ui, Tone::Warn, note);
                    }
                    checks::left_out(ui, "Left out", &r.omissions());
                    if let Some(note) = &r.prepared {
                        ui.small(note);
                    }
                    if let Some(m) = &r.message {
                        ui.label(m);
                    }
                    if reached {
                        show_so_far(ui);
                    }
                    if let Some(why) = &r.unsaved {
                        look::says(ui, Tone::Warn, why);
                    }
                    let refused = r.refusals();
                    let warnings = r.warnings();
                    for (what, lines) in &warnings {
                        match lines.len() {
                            1 => look::says(ui, Tone::Warn, *what),
                            n => look::says(ui, Tone::Warn, format!("{what} ({n})")),
                        };
                    }
                    if !refused.is_empty() || !warnings.is_empty() {
                        ui.push_id(&r.folder, |ui| {
                            ui.collapsing("Why?", |ui| {
                                for f in refused {
                                    ui.label(format!("{}: {}", f.key, f.detail));
                                }
                                for detail in warnings.into_iter().flat_map(|(_, lines)| lines) {
                                    ui.label(detail);
                                }
                            });
                        });
                    }
                    results_buttons(ui, &r.plan, r.output.as_deref(), &mut view, &mut show);
                });
            }
            for h in hec_ras {
                self.hec_ras_run(ui, h, &mut view, &mut show, &mut settle_hec_ras);
            }
        });
        if let Some(n) = stopped {
            if self.batch.as_ref().is_some_and(|b| b.plan == n) {
                self.stop_solver(&n);
            } else if let Some(a) = self.active(&n) {
                a.run.cancel();
            }
        }
        if stop {
            self.stop_hec_ras();
        }
        if let Some(record) = settle {
            let notes = self.settings.attempts();
            self.settling = Some(Job::start(ctx, move || vec![record.settle(&notes)]));
        }
        if let Some(run) = settle_hec_ras {
            let notes = self.settings.attempts();
            self.make.settling = Some(Job::start(ctx, move || match run.waits {
                true => run.leave(&notes),
                false => run.settle(&notes),
            }));
        }
        if let Some((plan, out)) = view {
            // A run may be of a plan other than the selected one: compare it with its own.
            if let Ok(i) = self.plan_index(Some(&plan)) {
                self.select(i, ctx);
            }
            self.view_results(out, ctx);
        }
        if let Some((plan, out)) = show {
            self.show_run(&plan, out, ctx);
        }
    }

    /// A plan that HEC-RAS computed or did not get prepared, in the list of runs.
    fn hec_ras_run(
        &self,
        ui: &mut Ui,
        r: &NativeRun,
        view: &mut Pick,
        show: &mut Pick,
        settle: &mut Option<NativeRun>,
    ) {
        look::card(ui, |ui| {
            let mut reached = false;
            ui.horizontal_wrapped(|ui| {
                let (tone, word) = hec_ras_status(r);
                look::state(ui, tone, word);
                ui.strong(hec_ras_run_name(r));
                let button = match r.waits {
                    true => Some(self.leave_button(ui)),
                    false if r.unresolved() && !r.other_window => {
                        Some(self.settle_button(ui, "it"))
                    }
                    false => None,
                };
                if let Some(button) = button {
                    reached = button.gained_focus();
                    if button.clicked() {
                        *settle = Some(r.clone());
                    }
                }
                if let Some(s) = r.seconds {
                    ui.label(format!("{s:.1} s in total"));
                }
            });
            if self
                .plan_named(&r.plan)
                .is_some_and(|p| p.two_d == Some(true))
                && let Some(on) = r.mesh_kept
            {
                ui.small(super::steps::mesh_line(on));
            }
            if r.output.is_some() && self.edited_since(r) {
                look::says(ui, Tone::Warn, EDITED_SINCE);
            }
            if r.status() != Status::Cancelled
                && let Some(why) = r.why()
            {
                ui.label(why);
            }
            if let Some(files) = &r.not_kept {
                look::says(ui, Tone::Warn, files);
            }
            if reached {
                show_so_far(ui);
            }
            if let Some(messages) = &r.messages {
                look::says(ui, Tone::Warn, format!("HEC-RAS showed this:\n{messages}"));
            }
            if let Some(why) = &r.snapshot_error {
                look::says(ui, Tone::Warn, why);
            }
            if let Some(why) = &r.unsaved {
                look::says(ui, Tone::Warn, why);
            }
            results_buttons(ui, &r.plan, r.output.as_deref(), view, show);
        });
    }

    /// The click with which a person settles a run that nobody else can say anything about.
    fn settle_button(&self, ui: &mut Ui, what: &str) -> egui::Response {
        let hint = format!(
            "Confirm only if you know {what} has stopped. The outcome stays unknown, and you can run \
             this plan again."
        );
        self.end_button(ui, "It isn't running any more", &hint)
    }

    /// The click with which a person gives up files that can't be kept.
    fn leave_button(&self, ui: &mut Ui) -> egui::Response {
        let hint = "The files stay in the folder named below until you delete it, and the program \
                    doesn't try again to keep them with the project. Results that are with the project \
                    already are checked again instead.";
        self.end_button(ui, "Leave them there", hint)
    }

    fn end_button(&self, ui: &mut Ui, what: &str, hint: &str) -> egui::Response {
        let reading = self.being_read();
        let free = reading.is_none() && self.settling.is_none() && self.make.settling.is_none();
        let button = ui.add_enabled(free, egui::Button::new(what));
        match reading {
            Some(why) => button.on_disabled_hover_text(why),
            None => button.on_hover_text(hint),
        }
    }

    pub(super) fn results(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let mut open = None;
        let Some(v) = &self.viewed else {
            ui.heading("Choose results");
            if ui.button("Browse runs").clicked() {
                self.below = Some(Tab::Runs);
            }
            if let Some(native) = self.plan().and_then(|p| p.native_results.clone())
                && ui.button("View HEC-RAS results").clicked()
            {
                self.view_results(native, ctx);
            }
            return;
        };
        let unit = self
            .project
            .as_ref()
            .map_or("model units", |p| p.length_unit());
        let references = self.references(&v.path);
        let mut against = None;
        ui.horizontal(|ui| {
            if ui.button("Show on map").clicked() {
                open = Some(v.path.clone());
            }
            self.file_label(ui, &v.path);
        });
        egui::ScrollArea::both().id_salt("results").show(ui, |ui| {
            if let Some(why) = self.out_of_date(&v.path) {
                look::says(ui, Tone::Warn, why);
            }
            if !references.is_empty() {
                let name = v.reference.as_ref().map_or("nothing", |(n, _)| n.as_str());
                ui.horizontal(|ui| {
                    ui.heading("Compared with");
                    egui::ComboBox::from_id_salt("reference")
                        .width(ui.available_width().min(320.0))
                        .truncate()
                        .selected_text(name)
                        .show_ui(ui, |ui| {
                            for r in &references {
                                let on = v.reference.as_ref() == Some(r);
                                if look::choice(ui, on, &r.0).clicked() {
                                    against = Some((v.path.clone(), r.clone()));
                                }
                            }
                        });
                });
            }
            if let Some((name, file)) = &v.reference
                && let Some(why) = self.out_of_date(file)
            {
                let why = match why {
                    OLD_RESULTS => why.to_owned(),
                    _ => format!("{name}: {why}"),
                };
                look::says(ui, Tone::Warn, why);
            }
            if let Some(job) = &v.comparison {
                match job.ready() {
                    None => {
                        ui.spinner();
                    }
                    Some(Err(e)) => {
                        look::says(ui, Tone::Warn, format!("Not compared: {e}"));
                    }
                    Some(Ok(comparison)) => {
                        differences(ui, &comparison.rows, comparison.unit);
                        for note in &comparison.notes {
                            ui.label(note);
                        }
                    }
                }
                ui.add_space(8.0);
            }
            match v.summary.ready() {
                None => {
                    ui.spinner();
                }
                Some(Err(e)) => {
                    look::says(ui, Tone::Bad, e);
                }
                Some(Ok(s)) => summary(ui, s, unit),
            }
        });
        if let Some(path) = open {
            self.enlarged = false;
            self.load_map(path, ctx);
        }
        if let Some((path, reference)) = against {
            self.view_against(path, Some(reference), ctx);
        }
    }
}

/// The name of HEC-RAS's own results among those to compare with.
pub(super) const NATIVE: &str = "HEC-RAS results";

pub(super) const MADE_AGAIN: &str = "The plan's files were made again after this run.";

pub(super) const OLD_RESULTS: &str =
    "The HEC-RAS results are from before the plan was last edited.";

pub(super) fn belongs_to(project: &Project, record: &Record) -> bool {
    let Some(input) = record.input.file_name() else {
        return false;
    };
    let Some(stem) = project.path.file_stem() else {
        return false;
    };
    ["hdf", "tmp.hdf"].iter().any(|suffix| {
        let mut expected = stem.to_owned();
        expected.push(".");
        expected.push(&record.plan);
        expected.push(".");
        expected.push(*suffix);
        input.eq_ignore_ascii_case(&expected)
    })
}

/// A plan and one of its results files, when a button was pressed for them.
type Pick = Option<(String, PathBuf)>;

pub(super) const EDITED_SINCE: &str =
    "The plan was edited after this run. Run it again for results of the plan as it is now.";

fn results_buttons(
    ui: &mut Ui,
    plan: &str,
    output: Option<&Path>,
    view: &mut Pick,
    show: &mut Pick,
) {
    let Some(out) = output else { return };
    ui.horizontal(|ui| {
        if pressed(ui.button("View results")) {
            *view = Some((plan.to_owned(), out.to_owned()));
        }
        if pressed(ui.button("Show on map")) {
            *show = Some((plan.to_owned(), out.to_owned()));
        }
        path_label(ui, out);
    });
}

pub(super) fn status(status: Status) -> (Tone, &'static str) {
    match status {
        Status::Unknown | Status::Starting | Status::Running => (Tone::Warn, "Unknown"),
        Status::Written => (Tone::Good, "Completed"),
        Status::Refused => (Tone::Warn, "Refused"),
        Status::Failed => (Tone::Bad, "Failed"),
        Status::Cancelled => (Tone::Idle, "Cancelled"),
    }
}

/// How HEC-RAS ended with a plan. It did not fail where only its files could not be kept.
pub(super) fn hec_ras_status(r: &NativeRun) -> (Tone, &'static str) {
    match r.outcome() {
        Outcome::NotKeptYet => (Tone::Warn, "Not kept yet"),
        Outcome::NotKept => (Tone::Warn, "Not kept"),
        Outcome::Ended(ended) => status(ended),
    }
}

/// Scrolls to a run as far as it is drawn by now, so that what its button is about comes into sight with
/// the button. Of a run that is higher than the list, that is the beginning.
fn show_so_far(ui: &Ui) {
    let mut run = ui.min_rect();
    let list = ui.clip_rect().height() - 12.0;
    run.set_height(run.height().min(list));
    ui.scroll_to_rect(run, None);
}

/// Whether a button in the list was pressed. The keyboard also reaches those out of sight.
fn pressed(button: egui::Response) -> bool {
    if button.gained_focus() {
        button.scroll_to_me(None);
    }
    button.clicked()
}

pub(super) fn hec_ras_run_name(r: &NativeRun) -> String {
    let hec_ras = format!("HEC-RAS {}", r.hec_ras);
    let what = match r.task {
        Task::Geometry => format!("geometry tables, {hec_ras}"),
        // By the Rust pre-compute program, on a computer without HEC-RAS.
        Task::Prepare if r.hec_ras.is_empty() => "preparing".into(),
        Task::Prepare => format!("preparing, {hec_ras}"),
        Task::Compute => hec_ras,
    };
    format!("{} ({})", r.name(), what.trim_end())
}

pub(super) fn run_name(r: &Record) -> String {
    // One that broke down has none.
    let folder = r.folder.file_name();
    let folder = folder.map_or_else(|| r.plan.as_str().into(), |f| f.to_string_lossy());
    let version = r.solved_as().map(|v| format!(", as {}", v.release()));
    let follows = if r.follows_ras() {
        ", as HEC-RAS steps"
    } else {
        ""
    };
    match r.solver_text() {
        Some(s) => format!("{folder} ({s}{}{follows})", version.unwrap_or_default()),
        None => folder.into_owned(),
    }
}

pub(super) fn differences(ui: &mut Ui, rows: &[Difference], unit: &str) {
    egui::Grid::new("differences")
        .num_columns(4)
        .striped(true)
        .show(ui, |ui| {
            for h in [
                "Where",
                "Elements",
                "Bitwise identical",
                "Largest difference",
            ] {
                ui.strong(h);
            }
            ui.end_row();
            for d in rows {
                ui.label(&d.name);
                ui.label(d.elements.to_string());
                ui.label(d.identical.to_string());
                ui.label(if d.at.is_empty() {
                    "none".into()
                } else {
                    format!("{:.6} {unit} at {}", d.largest, d.at)
                });
                ui.end_row();
            }
        });
    ui.small(format!(
        "Maximum water surface only, in {unit}. This is a quick check, not an equivalence test."
    ));
}

pub(super) fn summary(ui: &mut Ui, s: &Summary, unit: &str) {
    for n in &s.notes {
        look::says(ui, Tone::Warn, n);
    }
    ui.heading(format!("Highest maximum water surface ({unit})"));
    egui::Grid::new("peaks")
        .num_columns(4)
        .striped(true)
        .show(ui, |ui| {
            for h in ["Where", "Elements", "Elevation", "At"] {
                ui.strong(h);
            }
            ui.end_row();
            for p in &s.peaks {
                ui.label(&p.name);
                ui.label(p.elements.to_string());
                ui.label(format!("{:.3}", p.highest_wse));
                ui.label(&p.at);
                ui.end_row();
            }
        });
    ui.add_space(8.0);
    ui.heading("Run summary");
    egui::Grid::new("attributes")
        .num_columns(3)
        .striped(true)
        .show(ui, |ui| {
            for (group, name, value) in &s.attributes {
                ui.label(group);
                ui.strong(name);
                ui.label(value);
                ui.end_row();
            }
        });
}

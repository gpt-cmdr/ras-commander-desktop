//! The runs, their results and how those compare.

use super::*;

impl App {
    pub(super) fn view_results(&mut self, path: PathBuf, ctx: &egui::Context) {
        let native = self.references(&path).into_iter().next();
        let native = native.filter(|(name, _)| name == NATIVE);
        self.view_against(path, native, ctx);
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
        native.chain(runs).filter(|(_, p)| p != path).collect()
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
        if self.runs.is_empty() && self.running.is_empty() {
            ui.heading("No runs yet");
            ui.label("Tick plans in the list and run them.");
            return;
        }
        for a in &self.running {
            ui.horizontal(|ui| {
                ui.strong(format!("{} with {}", a.run.plan, a.run.solver.flag()));
                if ui.button("Cancel").clicked() {
                    a.run.cancel();
                }
                a.bar(ui);
            });
            if !a.log.is_empty() {
                ui.push_id(&a.run.plan, |ui| {
                    ui.collapsing("Engine log", |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(160.0)
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                for l in &a.log {
                                    ui.label(RichText::new(l).monospace());
                                }
                            });
                    });
                });
            }
        }
        let mut view = None;
        let mut show = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for r in &self.runs {
                ui.group(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        let (color, word) = match r.status {
                            Status::Written => (good(ui), "Completed"),
                            Status::Refused => (warn(ui), "Refused"),
                            Status::Failed => (bad(ui), "Failed"),
                            Status::Cancelled => (warn(ui), "Cancelled"),
                        };
                        ui.colored_label(color, word);
                        ui.strong(run_name(r));
                        ui.label(format!("{:.1} s in total", r.wall_seconds));
                        if let Some(s) = r.compute_seconds() {
                            ui.label(format!("{s:.2} s computing"));
                        }
                        if let Some(s) = r.solver_text() {
                            ui.label(format!("solver: {s}"));
                        }
                        if let Some(t) = r.accuracy_tier() {
                            let color = if t == "unqualified" {
                                warn(ui)
                            } else {
                                ui.visuals().text_color()
                            };
                            ui.colored_label(color, format!("accuracy tier: {t}")).on_hover_text(
                                "The engine's grade for this kind of plan against HEC-RAS: L1 is \
                                 bitwise, L2 within engineering limits. It is not a check of this \
                                 model.",
                            );
                        }
                    });
                    let unqualified = r.unqualified();
                    if !unqualified.is_empty() {
                        ui.colored_label(
                            warn(ui),
                            format!("Unqualified, for testing only: {}", unqualified.join(", ")),
                        );
                    }
                    for o in &r.omitted {
                        ui.colored_label(warn(ui), format!("Left out: {o}"));
                    }
                    if let Some(note) = &r.prepared {
                        ui.small(note);
                    }
                    if let Some(m) = &r.message {
                        ui.label(m);
                    }
                    if let Some(out) = &r.output {
                        ui.horizontal(|ui| {
                            if ui.button("View results").clicked() {
                                view = Some((r.plan.clone(), out.clone()));
                            }
                            if ui.button("Show on map").clicked() {
                                show = Some(out.clone());
                            }
                            path_label(ui, out);
                        });
                    }
                });
            }
        });
        if let Some((plan, out)) = view {
            // A run may be of a plan other than the selected one: compare it with its own.
            if let Some(i) = self
                .project
                .as_ref()
                .and_then(|p| p.plans.iter().position(|r| r.number == plan))
            {
                self.select(i, ctx);
            }
            self.view_results(out, ctx);
        }
        if let Some(out) = show {
            self.load_map(out, ctx);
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
            .map_or("model units", Project::length_unit);
        let references = self.references(&v.path);
        let mut against = None;
        ui.horizontal(|ui| {
            if ui.button("Show on map").clicked() {
                open = Some(v.path.clone());
            }
            path_label(ui, &v.path);
        });
        egui::ScrollArea::both().id_salt("results").show(ui, |ui| {
            if !references.is_empty() {
                let name = v.reference.as_ref().map_or("nothing", |(n, _)| n.as_str());
                ui.horizontal(|ui| {
                    ui.heading("Compared with");
                    egui::ComboBox::from_id_salt("reference")
                        .width(320.0)
                        .selected_text(name)
                        .show_ui(ui, |ui| {
                            for r in &references {
                                let on = v.reference.as_ref() == Some(r);
                                if ui.selectable_label(on, &r.0).clicked() {
                                    against = Some((v.path.clone(), r.clone()));
                                }
                            }
                        });
                });
            }
            if let Some(job) = &v.comparison {
                match job.ready() {
                    None => {
                        ui.spinner();
                    }
                    Some(Err(e)) => {
                        ui.colored_label(warn(ui), format!("Not compared: {e}"));
                    }
                    Some(Ok(rows)) => {
                        differences(ui, rows, unit);
                    }
                }
                ui.add_space(8.0);
            }
            match v.summary.ready() {
                None => {
                    ui.spinner();
                }
                Some(Err(e)) => {
                    ui.colored_label(bad(ui), e);
                }
                Some(Ok(s)) => summary(ui, s, unit),
            }
        });
        if let Some(path) = open {
            self.load_map(path, ctx);
        }
        if let Some((path, reference)) = against {
            self.view_against(path, Some(reference), ctx);
        }
    }
}

/// The name of HEC-RAS's own results among those to compare with.
pub(super) const NATIVE: &str = "HEC-RAS results";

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

pub(super) fn run_name(r: &Record) -> String {
    let folder = r.folder.file_name().unwrap_or_default().to_string_lossy();
    let version = r.solved_as().map(|v| format!(", as {}", v.release()));
    match r.solver_text() {
        Some(s) => format!("{folder} ({s}{})", version.unwrap_or_default()),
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
    ui.small(
        "Maximum water surface only, in the model's length units. This is a quick check, not an \
         equivalence test.",
    );
}

pub(super) fn summary(ui: &mut Ui, s: &Summary, unit: &str) {
    for n in &s.notes {
        ui.colored_label(warn(ui), n);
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

//! The choices and report belong to the project as it was when the button was pressed.
use super::*;
use ras_gui_core::copy::{Answer, Finished, Inventory, Request, Work};
use ras_gui_core::native::Tools;

pub(super) struct Dialog {
    project: PathBuf,
    total: usize,
    ticked: Vec<String>,
    all: bool,
    full: bool,
    snapshots: bool,
    folder: String,
    choosing: Option<Job<Option<PathBuf>>>,
    work: Option<Work>,
    inventory: Option<Inventory>,
    done: Option<Finished>,
    error: Option<String>,
    failed_folder: Option<String>,
    changed: bool,
    pub(super) hidden: bool,
}

fn beside(project: &Path) -> PathBuf {
    let folder = project.parent().unwrap_or(project);
    let Some(name) = folder.file_name() else {
        return PathBuf::new();
    };
    let name = name.to_string_lossy();
    let mut next = folder.with_file_name(format!("{name} copy"));
    let mut n = 2;
    while next.try_exists().unwrap_or(false) {
        next = folder.with_file_name(format!("{name} copy {n}"));
        n += 1;
    }
    next
}

impl App {
    pub(super) fn start_copy(&mut self, ctx: &egui::Context, project: &Project) {
        if let Some(d) = &mut self.copy {
            d.hidden = false;
            return;
        }
        let ticked: Vec<_> = project
            .plans
            .iter()
            .filter(|p| self.can_tick(p) && self.ticked.contains(&p.number))
            .map(|p| p.number.clone())
            .collect();
        // Python runs in its own directory, even when Desktop opened a relative path.
        let Ok(path) = std::path::absolute(&project.path) else {
            self.report(
                Notice::General,
                "Couldn't find the project folder. Open the project again.".into(),
            );
            return;
        };
        self.copy = Some(Dialog {
            project: path.clone(),
            total: project.plans.len(),
            all: ticked.is_empty(),
            ticked,
            full: false,
            snapshots: false,
            folder: String::new(),
            choosing: Some(Job::start(ctx, move || Some(beside(&path)))),
            work: None,
            inventory: None,
            done: None,
            error: None,
            failed_folder: None,
            changed: false,
            hidden: false,
        });
        self.poll_copy(ctx);
    }

    pub(super) fn copying(&self) -> bool {
        self.copy
            .as_ref()
            .and_then(|d| d.work.as_ref())
            .is_some_and(|w| w.copying)
    }

    pub(super) fn escape_copy(&mut self) {
        if self.copying() {
            self.copy.as_mut().unwrap().hidden = true;
        } else {
            self.dismiss_copy();
        }
    }

    pub(super) fn dismiss_copy(&mut self) {
        if let Some(w) = self.copy.take().and_then(|d| d.work) {
            w.shutdown();
            self.stopping.push(Stopping::Copy(w));
        }
    }

    pub(super) fn poll_copy(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.copy.take() else {
            return;
        };
        if let Some(job) = &mut d.choosing {
            if job.poll_gone() {
                d.error = Some("Couldn't choose a folder. Type the full path instead.".into());
                d.choosing = None;
            } else if let Some(path) = job.ready() {
                if let Some(path) = path {
                    d.folder = path.display().to_string();
                }
                d.choosing = None;
            }
        }
        if let Some(result) = d.work.as_mut().and_then(Work::finished) {
            if result.is_err() && d.work.as_ref().is_some_and(|w| w.copying) {
                d.failed_folder = Some(d.folder.clone());
            }
            d.work = None;
            d.hidden = false;
            match result {
                Ok(Answer::Inventory(i)) => d.inventory = Some(i),
                Ok(Answer::Changed(i)) => {
                    d.changed = true;
                    d.inventory = Some(i);
                }
                Ok(Answer::Done(done)) => d.done = Some(done),
                Err(e) => d.error = Some(e),
            }
        }
        if d.work.is_none()
            && d.inventory.is_none()
            && d.error.is_none()
            && d.done.is_none()
            && let Some(tools) = self.tools(ctx)
        {
            d.begin(tools, false);
        }
        if d.work.is_some() || d.choosing.is_some() || d.inventory.is_none() && d.error.is_none() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        self.copy = Some(d);
    }

    pub(super) fn copy_window(&mut self, ctx: &egui::Context) {
        let mut d = self.copy.take().unwrap();
        let mut close = false;
        egui::Modal::new(egui::Id::unique("Make a copy")).show(ctx, |ui| {
            ui.set_width(590.0);
            ui.heading(if d.done.is_some() {
                "Copy made"
            } else {
                "Make a copy"
            });
            ui.add(
                egui::Label::new(format!(
                    "From {}  ·  {}",
                    folder_name(&d.project),
                    d.project.file_name().unwrap_or_default().to_string_lossy()
                ))
                .truncate(),
            )
            .on_hover_text(d.project.display().to_string());
            ui.separator();
            if let Some(done) = &d.done {
                let folder = done.project.parent().unwrap_or(&done.project);
                ui.label(format!(
                    "{} changed · {} already missing · {}",
                    plans::count(done.changed.len(), "file"),
                    done.inventory.missing.len(),
                    plans::count(done.inventory.warnings.len(), "warning")
                ));
                ui.add(egui::Label::new(folder.display().to_string()).wrap());
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            self.can_open() && !self.make.working(),
                            primary("Open the copy"),
                        )
                        .clicked()
                    {
                        self.open_project(&done.project, ctx);
                        close = true;
                    }
                    if ui.button("Show in Explorer").clicked()
                        && std::process::Command::new("explorer.exe")
                            .arg(folder)
                            .spawn()
                            .is_err()
                    {
                        d.error = Some(
                            "Couldn't open Explorer. Paste the folder path into Explorer.".into(),
                        );
                    }
                    close |= ui.button("Close").clicked();
                });
                if let Some(e) = &d.error {
                    ui.colored_label(warn(ui), e);
                }
                scroll(ui, 265.0, |ui| {
                    report(ui, &done.inventory, d.full);
                    list(ui, "Files changed", &done.changed);
                    list(ui, "Already missing", &done.inventory.missing);
                    list(ui, "Warnings", &done.inventory.warnings);
                });
            } else if let Some(w) = &d.work
                && w.copying
            {
                ui.horizontal(|ui| {
                    if ui.button("Stop").clicked() {
                        w.cancel();
                    }
                    ui.spinner();
                    ui.add(egui::Label::new(w.doing()).truncate());
                });
                ui.add(egui::Label::new(&d.folder).truncate());
            } else {
                let old = (d.all, d.full);
                d.choices(ui, ctx);
                if d.failed_folder.as_ref().is_some_and(|old| old != &d.folder) {
                    d.failed_folder = None;
                    d.error = None;
                }
                if old != (d.all, d.full) {
                    d.changed = false;
                    d.failed_folder = None;
                    // Each worker owns its answer. A late one can never fill the new list.
                    if let Some(w) = d.work.take() {
                        w.cancel();
                        self.stopping.push(Stopping::Copy(w));
                    }
                    d.inventory = None;
                    d.error = None;
                    ctx.request_repaint();
                }
                ui.separator();
                if d.changed {
                    ui.colored_label(
                        warn(ui),
                        "The list has changed since you saw it. Review it again before copying.",
                    );
                }
                let height = if d.changed { 114.0 } else { 138.0 };
                scroll(ui, height, |ui| {
                    if let Some(e) = &d.error {
                        ui.colored_label(warn(ui), e);
                    } else if let Some(i) = &d.inventory {
                        report(ui, i, d.full);
                        if !i.warnings.is_empty() {
                            list(ui, "Warnings", &i.warnings);
                        }
                    } else {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Checking the plans and files…");
                        });
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if d.error.is_some() {
                        if ui.button("Check again").clicked() {
                            self.make.look_again_if_missing();
                            d.inventory = None;
                            d.error = None;
                            d.failed_folder = None;
                            ctx.request_repaint();
                        }
                    } else if let Some(i) = &d.inventory {
                        let action = if i.blocked.is_empty() {
                            "Copy"
                        } else {
                            "Make it anyway"
                        };
                        if ui
                            .add_enabled(
                                d.choosing.is_none()
                                    && self.opening.is_none()
                                    && !d.folder.trim().is_empty(),
                                primary(action),
                            )
                            .clicked()
                            && let Some(tools) = self.tools(ctx)
                        {
                            d.begin(tools, true);
                        }
                    }
                    close = ui.button("Cancel").clicked();
                });
            }
        });
        self.copy = Some(d);
        if close {
            self.dismiss_copy();
        }
    }
}

impl Dialog {
    fn begin(&mut self, tools: &Tools, copying: bool) {
        let Some(python) = tools.python.clone() else {
            let why = tools.python_unusable();
            let why = why.unwrap_or("Choose a Python with RAS Commander in Engine files".into());
            self.error = Some(format!("{why}."));
            return;
        };
        self.changed = false;
        self.work = Some(Work::including_snapshots(
            python,
            Request {
                project: self.project.clone(),
                plans: (!self.all).then(|| self.ticked.clone()),
                full: self.full,
                destination: copying.then(|| PathBuf::from(self.folder.trim())),
                reviewed: self.inventory.as_ref().map(|i| i.fingerprint.clone()),
                make_anyway: copying
                    && self
                        .inventory
                        .as_ref()
                        .is_some_and(|i| !i.blocked.is_empty()),
            },
            self.snapshots,
        ));
    }

    fn choices(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            ui.strong("Plans");
            ui.radio_value(&mut self.all, true, format!("All plans ({})", self.total));
            ui.add_enabled_ui(!self.ticked.is_empty(), |ui| {
                ui.radio_value(
                    &mut self.all,
                    false,
                    format!("Only the ticked ones ({})", self.ticked.len()),
                );
            });
        });
        ui.horizontal(|ui| {
            ui.strong("Results");
            ui.radio_value(&mut self.full, false, "None");
            ui.allocate_ui(egui::vec2(80.0, 18.0), |ui| {
                if let Some(i) = &self.inventory {
                    ui.label(size(i.sizes.none));
                }
            });
            ui.radio_value(&mut self.full, true, "Full");
            if let Some(i) = &self.inventory {
                ui.label(size(i.sizes.full));
            }
        });
        if let Some(i) = &self.inventory
            && i.snapshot_bytes > 0
        {
            ui.checkbox(
                &mut self.snapshots,
                format!("Include snapshots ({})", size(i.snapshot_bytes)),
            );
        }
        ui.label("HEC-RAS will prepare all plans again.");
        ui.label("With None, you won’t see differences from HEC-RAS until it has run in the copy.");
        ui.horizontal(|ui| {
            ui.strong("Where");
            ui.add_enabled(
                self.choosing.is_none(),
                egui::TextEdit::singleline(&mut self.folder).desired_width(392.0),
            );
            if ui
                .add_enabled(self.choosing.is_none(), egui::Button::new("Choose where…"))
                .clicked()
            {
                let name = destination_name(&self.folder, &self.project);
                self.choosing = Some(Job::start(ctx, move || {
                    rfd::FileDialog::new().pick_folder().map(|p| p.join(name))
                }));
            }
        });
    }
}

fn destination_name(folder: &str, project: &Path) -> std::ffi::OsString {
    Path::new(folder.trim())
        .file_name()
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            let name = project
                .parent()
                .and_then(Path::file_name)
                .or_else(|| project.file_stem())
                .unwrap_or_default();
            format!("{} copy", name.to_string_lossy()).into()
        })
}

fn scroll(ui: &mut Ui, height: f32, show: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical()
        .min_scrolled_height(height)
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !ui.ctx().text_edit_focused() {
                scroll_keys(ui, height);
            }
            show(ui);
        });
}

fn size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1e9)
    } else if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1e6)
    } else if bytes >= 1000 {
        format!("{:.1} kB", bytes as f64 / 1e3)
    } else {
        format!("{bytes} bytes")
    }
}

fn report(ui: &mut Ui, i: &Inventory, full: bool) {
    let bytes = if full { i.sizes.full } else { i.sizes.none };
    ui.label(format!(
        "{} · {} · {} from outside the project folder",
        plans::count(i.files, "file"),
        size(bytes),
        i.outside
    ));
    if i.blocked.is_empty() {
        ui.colored_label(good(ui), &i.answer);
    } else {
        ui.colored_label(warn(ui), &i.answer);
        let numbers = i
            .blocked
            .keys()
            .map(|n| format!("p{n}"))
            .collect::<Vec<_>>()
            .join(", ");
        ui.label(format!("These plans won’t run — {numbers}"));
        for reason in i.blocked.values().flatten() {
            ui.label(reason);
        }
    }
}

fn list(ui: &mut Ui, name: &str, lines: &[String]) {
    ui.strong(format!("{name} ({})", lines.len()));
    for line in lines {
        ui.label(line);
    }
}

#[cfg(test)]
#[path = "copy_tests.rs"]
mod window_tests;

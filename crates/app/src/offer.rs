//! Opening a project by dropping its folder or its `.prj` file on the window.

use super::{App, Job, primary};
use eframe::egui;
use ras_gui_core::find::{self, Found};
use std::path::{Path, PathBuf};

/// The projects found in what was dropped. The user is asked which to open.
pub(super) type Offer = Job<Result<Vec<Found>, String>>;

impl App {
    /// Asks whether to open the projects in these files and folders.
    pub fn offer(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        // In the background: on a network folder that can take seconds.
        self.offer = Some(Job::start(ctx, move || find::projects(&paths)));
    }

    /// Takes what was dropped before RustGIS does: it would add the files to its own map.
    pub(super) fn dropped(&mut self, ctx: &egui::Context) {
        let files = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
        if !files.is_empty() {
            let paths = files.iter().map(|f| f.path().to_path_buf()).collect();
            if self.copying() {
                self.report(super::Notice::General, super::COPYING.into());
            } else {
                self.offer(paths, ctx);
            }
            // The program the files came from is still in front.
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if let Some(job) = &mut self.offer {
            job.poll_doing("Looking for a project in what was dropped");
        }
        if let Some(Job::Ready(Err(e))) = self.offer.take_if(|j| matches!(j, Job::Ready(Err(_)))) {
            self.report(super::Notice::General, e);
        }
    }

    /// Whether the question is on screen. A search that still runs leaves the window usable, and the
    /// questions about the open project come first.
    pub(super) fn offer_is_shown(&self) -> bool {
        let closes = self.closing || self.confirm_close;
        let behind =
            self.copy.is_some() || closes || self.agent.ask.is_some() || self.before.is_some();
        !behind && self.offer.as_ref().is_some_and(|j| j.ready().is_some())
    }

    pub(super) fn offer_question(&mut self, ctx: &egui::Context) {
        if self.copy.is_some() {
            return;
        }
        let Some(Ok(found)) = self.offer.as_ref().and_then(Job::ready) else {
            return;
        };
        // A run belongs to the open project.
        let idle = !self.busy() && !self.make.working() && self.opening.is_none();
        let (mut chosen, mut cancel) = (None, false);
        let modal = egui::Modal::new(egui::Id::unique("open dropped")).show(ctx, |ui| {
            ui.set_max_width(560.0);
            if let [one] = found.as_slice() {
                ui.heading("Open this HEC-RAS project?");
                ui.strong(name(one));
                place(ui, &one.path);
            } else {
                ui.heading("Which HEC-RAS project do you want to open?");
                egui::ScrollArea::vertical()
                    .max_height(ctx.content_rect().height() * 0.65)
                    .show(ui, |ui| {
                        for f in found {
                            ui.add_space(4.0);
                            if ui.add_enabled(idle, egui::Button::new(name(f))).clicked() {
                                chosen = Some(f.path.clone());
                            }
                            place(ui, &f.path);
                        }
                    });
            }
            if !idle {
                ui.label("It can be opened when the work of the open project has ended.");
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if let [one] = found.as_slice()
                    && ui.add_enabled(idle, primary("Open")).clicked()
                {
                    chosen = Some(one.path.clone());
                }
                cancel = ui.button("Cancel").on_hover_text("Esc").clicked();
            });
        });
        if let Some(path) = chosen {
            self.offer = None;
            self.open_project(&path, ctx);
        } else if cancel || modal.backdrop_response.clicked() {
            self.offer = None;
        }
    }
}

/// Says what dropping does, while files are held over the window.
pub(super) fn hint(ctx: &egui::Context) {
    if ctx.input(|i| i.raw.hovered_files.is_empty()) {
        return;
    }
    let area = ctx.content_rect();
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop hint"));
    let painter = ctx.layer_painter(layer);
    painter.rect_filled(area, 0.0, egui::Color32::from_black_alpha(170));
    painter.text(
        area.center(),
        egui::Align2::CENTER_CENTER,
        "Drop a HEC-RAS project folder or .prj file to open it",
        egui::FontId::proportional(24.0),
        egui::Color32::WHITE,
    );
}

/// The file and its folder: copies of a project have the same title and file name.
fn place(ui: &mut egui::Ui, path: &Path) {
    let folder = path.parent().and_then(Path::file_name).unwrap_or_default();
    let short = Path::new(folder).join(path.file_name().unwrap_or_default());
    ui.weak(short.display().to_string())
        .on_hover_text(path.display().to_string());
}

fn name(found: &Found) -> &str {
    if found.title.is_empty() {
        "(untitled project)"
    } else {
        &found.title
    }
}

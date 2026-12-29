//! The map with its legend, and the list of its layers.

use super::*;

impl App {
    /// The file whose layers the map shows for the selected plan. A plan the engine cannot run can
    /// still have results or a geometry to look at.
    pub(super) fn map_source(&self) -> Option<PathBuf> {
        let plan = self.plan()?;
        let drawable = match &plan.input {
            Input::Ready { path, .. } => Some(path.clone()),
            Input::Missing { hdf, .. } => hdf.clone(),
        };
        drawable
            .or_else(|| plan.native_results.clone())
            .or_else(|| plan.geometry_hdf.clone())
    }

    pub(super) fn load_map(&mut self, path: PathBuf, ctx: &egui::Context) {
        let file = path.clone();
        let project = self.project.as_ref().map(|p| p.path.clone());
        let unit = self.project.as_ref().map_or("", |p| p.length_unit());
        let wish = self.map.wish(&self.crs, unit);
        let read = move || {
            let mapper = project.map(|p| mapper::read(&p)).unwrap_or_default();
            map::make(layers::read(&file)?, mapper, wish)
        };
        self.map_job = Some((path, Job::start(ctx, read)));
    }

    /// Shows the selected plan on the map.
    pub(super) fn map_selected(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.map_source() {
            self.load_map(path, ctx);
            return;
        }
        self.map_job = None;
        if let Err(e) = self.map.clear() {
            self.error = Some(e);
        }
    }

    pub(super) fn map_view(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let mut result = Ok(());
        let source = self.map_source();
        ui.horizontal(|ui| {
            if let Some(path) = &source
                && self.map.shown.as_ref() != Some(path)
                && ui
                    .add_enabled(self.map_job.is_none(), egui::Button::new("Show this plan"))
                    .clicked()
            {
                self.load_map(path.clone(), ctx);
            }
            if self.map_job.is_some() {
                ui.spinner();
                ui.label("Reading layers…");
            } else if let Some(p) = self.map.pictures.iter().find(|p| p.busy()) {
                ui.spinner();
                ui.label(format!("Reading {}…", p.raster.name));
            }
            let Some(shown) = self.map.shown.clone() else {
                return;
            };
            if ui.button("Full extent").clicked() {
                result = self.map.zoom_full();
            }
            self.file_label(ui, &shown);
        });
        if let Err(e) = result {
            self.error = Some(e);
        }
        for n in &self.map.notes {
            ui.colored_label(warn(ui), n);
        }
        if self.map.shown.is_none() {
            if self.map_job.is_some() {
                return;
            }
            if let Some(e) = &self.map_error {
                ui.colored_label(bad(ui), format!("This plan could not be drawn: {e}"));
            } else {
                ui.label("This plan has no HDF to draw yet.");
                if let Some(p) = self.plan().filter(|p| make::lacks_files(p)).cloned() {
                    ui.label("HEC-RAS can create the files that hold its geometry and inputs.");
                    self.make_box(ui, &p, ctx);
                }
            }
            return;
        }
        // Also after a system was typed in, so that a wrong one can be corrected.
        if !self.map.placed || !self.crs.is_empty() {
            ui.horizontal(|ui| {
                let label = ui.label("Coordinate system if missing");
                ui.add(egui::TextEdit::singleline(&mut self.crs).hint_text("EPSG:2965"))
                    .labelled_by(label.id);
                let idle = self.map_job.is_none() && !self.crs.trim().is_empty();
                if ui.add_enabled(idle, egui::Button::new("Apply")).clicked()
                    && let Some(shown) = self.map.shown.clone()
                {
                    self.load_map(shown, ctx);
                }
            });
        }
        let unit = self.project.as_ref().map_or("", |p| p.length_unit());
        self.legend(ui, unit);
        let rect = ui.available_rect_before_wrap();
        self.map.view(ui);
        let shown = self.map.shown.as_ref();
        if self.map_job.is_some() && shown.is_some_and(|f| self.of_another_plan(f)) {
            // The map of the plan before stays until this one's is read, but does not pass for it.
            let veil = ui.visuals().panel_fill.gamma_multiply(0.7);
            ui.painter().rect_filled(rect, 0.0, veil);
        }
    }

    /// The map's layers, grouped as in RAS Mapper, each with a box to turn it on or off.
    pub(super) fn layer_list(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        egui::ScrollArea::vertical()
            .id_salt("layers")
            .auto_shrink([false, false])
            .show(ui, |ui| self.layer_rows(ui, ctx));
    }

    pub(super) fn layer_rows(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let mut result = Ok(());
        if self.map.shown.is_none() {
            ui.small("The map's layers are listed here.");
            return;
        }
        ui.strong("Geometry and results");
        // The list reads from the top of the map down.
        for i in (0..self.map.vectors.len()).rev() {
            let v = &self.map.vectors[i];
            let mut on = v.on;
            let mut changed = false;
            ui.horizontal(|ui| {
                match v.color {
                    Some(color) => line_sample(ui, color),
                    // The depth classes have a legend above the map.
                    None => ui.add_space(LINE_SAMPLE + ui.spacing().item_spacing.x),
                }
                changed = ui.checkbox(&mut on, &v.name).changed();
                if on && self.map.too_small(i) {
                    ui.weak("zoom in to see");
                }
            });
            if changed {
                result = self.map.show_vector(i, on);
            }
        }
        let mut heading = "";
        let mut change = None;
        for (i, p) in self.map.pictures.iter().enumerate() {
            let group = if p.raster.is_terrain() {
                "Terrains"
            } else {
                "Map layers"
            };
            if group != heading {
                ui.add_space(8.0);
                ui.strong(group);
                heading = group;
            }
            let mut on = p.on;
            let readable = p.raster.pixels.is_ok();
            let name = if p.used {
                RichText::new(&p.raster.name).strong()
            } else {
                RichText::new(&p.raster.name)
            };
            let mut hint = format!("{}: {}", p.raster.kind, p.raster.path.display());
            if p.used {
                hint.push_str("\nThe geometry on the map was made with this layer.");
            }
            ui.horizontal(|ui| {
                let row = ui.add_enabled(readable, egui::Checkbox::new(&mut on, name));
                if row.on_hover_text(hint).changed() {
                    change = Some((i, on));
                }
                if p.busy() {
                    ui.spinner();
                }
            });
            ui.indent(("layer", i), |ui| {
                if !p.raster.is_terrain() && p.raster.kind != p.raster.name {
                    ui.small(&p.raster.kind);
                }
                if let Some(problem) = &p.problem {
                    ui.colored_label(warn(ui), problem);
                }
                if p.on {
                    for note in &p.notes {
                        ui.small(note);
                    }
                    self.raster_legend(ui, i, p);
                }
            });
        }
        if self.map.pictures.is_empty() {
            ui.add_space(8.0);
            ui.small("The project has no terrain or map layers in RAS Mapper.");
        }
        if self.map.placed {
            ui.add_space(8.0);
            ui.strong("Background");
            let mut streets = self.map.streets;
            let row = ui.checkbox(&mut streets, "Street map").on_hover_text(
                "Downloads tiles from openstreetmap.org, which shows that server the area \
                     you are looking at.",
            );
            if row.changed() {
                result = self.map.set_streets(streets);
                self.settings.no_street_map = !streets;
                self.save_settings();
            }
        }
        if let Some((i, on)) = change {
            self.map.show_picture(i, on, ctx);
        }
        if let Err(e) = result {
            self.error = Some(e);
        }
    }

    pub(super) fn raster_legend(&self, ui: &mut Ui, i: usize, picture: &map::Picture) {
        if let Style::Terrain { colors } = &picture.raster.style {
            let unit = self.project.as_ref().map_or("", |p| p.length_unit());
            for (value, [r, g, b, _]) in colors.iter().rev() {
                swatch(
                    ui,
                    Color32::from_rgb(*r, *g, *b),
                    &format!("{value:.1} {unit}"),
                );
            }
            return;
        }
        let classes = self.map.classes(picture);
        if classes.is_empty() {
            return;
        }
        egui::CollapsingHeader::new(format!("{} classes", classes.len()))
            .id_salt(("classes", i))
            .default_open(classes.len() <= 20)
            .show(ui, |ui| {
                for (color, text) in classes {
                    swatch(ui, color, &text);
                }
            });
    }

    /// The colours of the depth classes.
    pub(super) fn legend(&self, ui: &mut Ui, unit: &str) {
        for (name, classes) in self.map.depth_classes() {
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("{name} ({unit})"));
                for (color, low, high) in classes {
                    color_box(ui, color);
                    ui.label(format!("{low:.2}–{high:.2}"));
                }
            });
        }
    }
}

pub(super) fn color_box(ui: &mut Ui, color: Color32) {
    let size = egui::vec2(14.0, 14.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter()
        .rect_stroke(rect, 2.0, line, egui::StrokeKind::Inside);
}

/// Points.
pub(super) const LINE_SAMPLE: f32 = 16.0;

pub(super) fn line_sample(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(LINE_SAMPLE, 14.0), egui::Sense::hover());
    let middle = egui::pos2(rect.left(), rect.center().y - 1.5);
    let line = egui::Rect::from_min_size(middle, egui::vec2(LINE_SAMPLE, 3.0));
    ui.painter().rect_filled(line, 1.0, color);
}

pub(super) fn swatch(ui: &mut Ui, color: Color32, text: &str) {
    ui.horizontal(|ui| {
        color_box(ui, color);
        ui.add(egui::Label::new(RichText::new(text).small()).wrap());
    });
}

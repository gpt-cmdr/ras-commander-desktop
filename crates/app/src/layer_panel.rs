//! The map with its legend, and the list of its layers.

use super::*;
use crate::legend::Legend;
use crate::map::Move;
use crate::results_panel::run_name;
use crate::tree::{Files, Row};
use egui::{Popup, PopupCloseBehavior};
use ras_gui_core::turns;
use std::sync::Arc;

/// What the user does with a row of the list.
enum Change {
    Turn(bool),
    Fold(bool),
    Zoom,
    SeeThrough(u8),
    Shift(Move),
    OpenFolder,
    Properties,
}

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

    /// The geometries, results and runs of the project, for the list of layers.
    fn map_files(&self, shown: &Path) -> Files {
        let mut files = Files::default();
        let Some(project) = &self.project else {
            return files;
        };
        let folder = project.path.parent().unwrap_or(Path::new("."));
        let number = self.what_is(shown).map(|(number, _)| number);
        let either = |a: &String, b: &String| if a.is_empty() { b.clone() } else { a.clone() };
        for p in &project.plans {
            let geometry = p.geometry.trim_end_matches(" (missing)");
            if !geometry.is_empty() {
                let hdf = || folder.join(format!("{geometry}.hdf"));
                let hdf = p.geometry_hdf.clone().unwrap_or_else(hdf);
                if number.as_ref() == Some(&p.number) {
                    files.geometry = Some(hdf.clone());
                }
                files
                    .geometries
                    .push((either(&p.geometry_title, &p.geometry), hdf));
            }
            let name = either(&p.short_id, &p.title);
            if number.as_ref() == Some(&p.number) {
                files.name = format!("{name} ({})", tree::file_name(shown));
            }
            let native = p.native_results.iter().cloned();
            files.results.extend(native.map(|r| (name.clone(), r)));
            for run in self.runs.iter().filter(|r| r.plan == p.number) {
                let run_name = format!("{name} ({})", run_name(run));
                let output = run.output.iter().cloned();
                files.results.extend(output.map(|o| (run_name.clone(), o)));
            }
            for (what, output) in self.other_hec_ras_results(p) {
                files.results.push((format!("{name} ({what})"), output));
            }
        }
        files
    }

    pub(super) fn load_map(&mut self, path: PathBuf, ctx: &egui::Context) {
        let file = path.clone();
        let project = self.project.as_ref().map(|p| p.path.clone());
        let unit = self.project.as_ref().map_or("", |p| p.length_unit());
        let wish = map::Wish {
            crs: self.crs.trim().into(),
            unit: unit.into(),
            files: self.map_files(&path),
        };
        self.map_wanted = Arc::new(());
        let wanted = Arc::downgrade(&self.map_wanted);
        let read = move || {
            // Nobody sees the answer of one that is given up.
            let _turn = turns::MAPS.turn(false, &wanted).ok_or(layers::GIVEN_UP)?;
            map::read(&file, project, wish, &|| wanted.strong_count() > 0)
        };
        #[cfg(test)]
        if self.hold_maps {
            // Held, not ended: its sender is kept, so it never answers and never closes.
            let (send, receive) = std::sync::mpsc::channel();
            std::mem::forget(send);
            self.map_job = Some((path, Job::Working(receive)));
            return;
        }
        self.map_job = Some((path, Job::start(ctx, read)));
    }

    /// Shows the selected plan on the map. One without a file to draw leaves the project's other
    /// layers.
    pub(super) fn map_selected(&mut self, ctx: &egui::Context) {
        self.load_map(self.map_source().unwrap_or_default(), ctx);
    }

    /// Whether there is no map at all. The project's terrain can be looked at without a plan.
    pub(super) fn nothing_drawn(&self) -> bool {
        self.map.shown.is_none() && self.map.empty()
    }

    /// Why the selected plan is not on the map, when it isn't.
    fn undrawn(&self) -> Vec<String> {
        let source = self.map_source();
        let undrawn = match &self.map.shown {
            None => source.is_none() || self.map_job.is_none(),
            Some(shown) => source.is_none() && self.of_another_plan(shown),
        };
        if !undrawn {
            return Vec::new();
        }
        if let Some(e) = &self.map_error {
            return vec![format!("This plan could not be drawn: {e}")];
        }
        let mut lines = vec!["There is no map for this plan yet.".to_owned()];
        if self.plan().is_some_and(make::lacks_files) {
            lines.push("Pre-compute prepares the inputs for the map.".into());
        }
        lines
    }

    /// What stands above the map: what it shows, what to know about it, and its coordinate system.
    pub(super) fn above_map(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let mut result = Ok(());
        let source = self.map_source();
        let nothing = self.nothing_drawn();
        if source.is_some() || !nothing {
            ui.horizontal(|ui| {
                if let Some(path) = &source
                    && self.map.shown.as_ref() != Some(path)
                    && ui
                        .add_enabled(self.map_job.is_none(), egui::Button::new("Show this plan"))
                        .clicked()
                {
                    self.load_map(path.clone(), ctx);
                }
                if !self.map.empty() && ui.button("Full extent").clicked() {
                    result = self.map.zoom_full();
                }
                if self.map.explained().is_some() {
                    ui.toggle_value(&mut self.map.legend, "Legend")
                        .on_hover_text("What the colours of the top layer mean");
                }
                if let Some(shown) = self.map.shown.clone() {
                    self.file_label(ui, &shown);
                }
            });
        }
        if let Err(e) = result {
            self.report(Notice::Project, e);
        }
        // Where there is no map, there is room for the first of these below.
        let mut notes = if nothing { Vec::new() } else { self.undrawn() };
        let tone = if !notes.is_empty() && self.map_error.is_some() {
            Tone::Bad
        } else {
            Tone::Warn
        };
        notes.extend(self.map.notes.iter().cloned());
        short(ui, &notes, tone);
        // Also after a system was entered, so that a wrong one can be corrected.
        if self.map.waits_for_a_place() || !nothing && !self.map.placed || !self.crs.is_empty() {
            ui.horizontal_wrapped(|ui| self.coordinate_system(ui, ctx));
        }
    }

    pub(super) fn map_view(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if self.nothing_drawn() {
            look::panel(ui).show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for line in self.undrawn() {
                        match self.map_error {
                            Some(_) => look::says(ui, Tone::Bad, line),
                            None => ui.label(line),
                        };
                    }
                });
            });
            return;
        }
        let rect = ui.available_rect_before_wrap();
        let needed = self.floating_notices_height(ui);
        let overlay = if !self.notices.is_empty() && rect.height() >= needed {
            needed
        } else {
            if !self.notices.is_empty() {
                // Map is shorter than the notices: re-run this frame so notices go below.
                ctx.request_discard("notices move below a short map");
                ctx.request_repaint();
            }
            0.0
        };
        // With its own id it is still the same map when a panel appears between two clicks.
        let own = egui::UiBuilder::new().scope_id(egui::Id::unique("map"));
        let clicked = ui
            .scope_builder(own, |ui| self.map.view_with_inset(ui, overlay))
            .inner;
        if let Some(click) = clicked
            && self.map_job.is_none()
        {
            self.click_map(click, ctx);
        }
        let shown = self.map.shown.as_ref();
        if self.map_job.is_some() && shown.is_some_and(|f| self.of_another_plan(f)) {
            // The map of the plan before stays until this one's is read, but does not pass for it.
            let veil = look::of(ui).canvas.gamma_multiply(0.7);
            ui.painter().rect_filled(rect, 0.0, veil);
        }
        if self.map.legend {
            self.legend(ctx, rect, overlay);
        }
        if overlay > 0.0 {
            self.map_notices(ctx, rect);
        }
    }

    /// Asks for the coordinate system of a model that has none.
    fn coordinate_system(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let label = ui.label("Coordinate system");
        let field = egui::TextEdit::singleline(&mut self.crs).hint_text("EPSG:2965");
        let field = ui.add(field.desired_width(95.0)).labelled_by(label.id);
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let idle = self.map_job.is_none() && !self.crs.trim().is_empty();
        let mut apply = ui.add_enabled(idle, egui::Button::new("Apply")).clicked();
        apply |= idle && entered;
        let choose = egui::Button::new("Choose a .prj file…");
        if ui
            .add_enabled(
                self.projection.is_none() && self.pick.is_none() && self.opening.is_none(),
                choose,
            )
            .clicked()
        {
            // Remember what this is asked for; the answer counts only for that.
            let asked = self
                .map_job
                .as_ref()
                .map(|(path, _)| path)
                .or(self.map.shown.as_ref())
                .cloned();
            self.projection_stamp = Some((asked, self.crs.clone()));
            let file = || {
                let dialog = rfd::FileDialog::new().add_filter("Projection file", &["prj"]);
                Some(map::projection(&dialog.pick_file()?))
            };
            self.projection = Some(Job::start(ctx, file));
        }
        if apply {
            // A file that is being read is the one that will be on the map.
            let next = self.map_job.as_ref().map(|(path, _)| path);
            let file = next.or(self.map.shown.as_ref()).cloned();
            self.load_map(file.unwrap_or_default(), ctx);
        }
    }

    /// The map's layers as RAS Mapper lists them.
    pub(super) fn layer_list(&mut self, ui: &mut Ui) {
        ui.label(look::header(ui, "Layers"));
        egui::ScrollArea::vertical()
            .id_salt("layers")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.spacing_mut().interact_size.y = look::TREE;
                self.layer_rows(ui);
            });
    }

    fn layer_rows(&mut self, ui: &mut Ui) {
        if self.map.rows.is_empty() {
            ui.small("The map's layers are listed here.");
            return;
        }
        let mut change = None;
        let mut folded = usize::MAX;
        for (i, row) in self.map.rows.iter().enumerate() {
            if row.level > folded {
                continue;
            }
            folded = if row.open { usize::MAX } else { row.level };
            if let Some(c) = self.layer_row(ui, i, row) {
                change = Some((i, c));
            }
        }
        let mut result = Ok(());
        let ctx = ui.ctx().clone();
        match change {
            Some((i, Change::Turn(on))) => self.map.turn(i, on),
            Some((i, Change::Fold(open))) => self.map.fold(i, open),
            Some((i, Change::Zoom)) => {
                self.enlarged = false;
                result = self.map.zoom(self.map.extent_of(i));
            }
            Some((i, Change::SeeThrough(percent))) => self.map.see_through(i, percent),
            Some((i, Change::Shift(to))) => self.map.shift(i, to),
            Some((i, Change::OpenFolder)) => self.open_layer_folder(i, &ctx),
            Some((i, Change::Properties)) => self.open_properties(i, &ctx),
            None => {}
        }
        if self.map.placed {
            let mut streets = self.map.streets;
            let hint = "Downloads tiles from openstreetmap.org, which shows that server the area \
                        you are looking at.";
            let row = ui.horizontal(|ui| {
                ui.add_space(FOLD + ui.spacing().item_spacing.x);
                ui.vertical(|ui| {
                    let row = ui.checkbox(&mut streets, RichText::new("Street map").strong());
                    ui.small("from openstreetmap.org").on_hover_text(hint);
                    row.on_hover_text(hint)
                })
            });
            if row.inner.inner.changed() {
                self.switch(Consent::StreetMap, streets, &ctx);
            }
        }
        if let Err(e) = result {
            self.report(Notice::Project, e);
        }
    }

    fn layer_row(&self, ui: &mut Ui, i: usize, row: &Row) -> Option<Change> {
        let mut change = None;
        let indent = row.level as f32 * INDENT;
        ui.horizontal(|ui| {
            ui.add_space(indent);
            if tree::end(&self.map.rows, i) == i + 1 {
                ui.add_space(FOLD + ui.spacing().item_spacing.x);
            } else if fold(ui, row).clicked() {
                change = Some(Change::Fold(!row.open));
            }
            let mut on = row.on && !row.dead;
            let name = RichText::new(&row.name);
            let name = if row.level == 0 || row.used {
                name.strong()
            } else {
                name
            };
            let label = ui.add_enabled(!row.dead, egui::Checkbox::new(&mut on, name));
            if label.changed() {
                change = Some(Change::Turn(on));
            }
            let label = if row.hint.is_empty() {
                label
            } else {
                label
                    .on_hover_text(&row.hint)
                    .on_disabled_hover_text(&row.hint)
            };
            if let Some(color) = row.color {
                line_sample(ui, color);
            }
            if let Some(why) = row.problem.as_ref().filter(|_| row.dead) {
                ui.add(egui::Label::new(RichText::new(why).small().weak()).truncate())
                    .on_hover_text(why);
            } else if on && self.map.too_small(i) {
                ui.weak("zoom in to see");
            }
            // A row that cannot be drawn has a turned-off box, which takes no clicks: sense
            // them on it anyway, so its menu can say why and show its Properties.
            let menu = if row.dead {
                ui.interact(label.rect, label.id.with("menu"), egui::Sense::click())
            } else {
                label
            };
            if let Some(c) = self.layer_menu(&menu, i, row) {
                change = Some(c);
            }
        });
        let problem = row.problem.as_ref().filter(|_| !row.dead);
        let problem = problem.map(|why| (Tone::Warn.text(ui, why), why));
        let mut below = |text: RichText| {
            let line = ui.horizontal(|ui| {
                ui.add_space(indent + FOLD + ui.spacing().item_spacing.x);
                ui.add(egui::Label::new(text.small()).wrap())
            });
            line.inner
        };
        if let Some((text, why)) = problem {
            look::read_as(&below(text), why);
        }
        for note in row.notes.iter().filter(|_| row.on) {
            below(RichText::new(note));
        }
        change
    }

    /// The menu of a layer, with RAS Mapper's names for what is in it.
    fn layer_menu(&self, label: &egui::Response, i: usize, row: &Row) -> Option<Change> {
        let mut change = None;
        let (ctx, id) = (&label.ctx, Popup::default_response_id(label));
        let keys = |i: &egui::InputState| {
            i.key_pressed(egui::Key::Menu) || i.modifiers.shift && i.key_pressed(egui::Key::F10)
        };
        if label.has_focus() && ctx.input(keys) {
            Popup::open_id(ctx, id);
        }
        let menu = Popup::context_menu(label);
        // Opened with the keyboard it is below the name, for there it has no place of its own.
        let placed = !Popup::is_id_open(ctx, id) || Popup::position_of_id(ctx, id).is_some();
        let menu = if placed { menu } else { menu.anchor(label) };
        menu
            // The slider is dragged inside it.
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                let read = !self.map.extent_of(i).is_empty();
                let zoom = ui.add_enabled(read, egui::Button::new("Zoom to Layer"));
                if zoom
                    .on_disabled_hover_text(
                        row.problem
                            .as_deref()
                            .unwrap_or("No extent is available yet."),
                    )
                    .clicked()
                {
                    change = Some(Change::Zoom);
                    ui.close();
                }
                let reason = crate::layer_properties::folder_reason(row);
                let host = row
                    .path
                    .as_deref()
                    .and_then(crate::layer_properties::computer);
                let label = |action: &str| match &host {
                    Some(host) => format!(r"{action} on \\{host}"),
                    None => action.to_owned(),
                };
                let open =
                    ui.add_enabled(reason.is_none(), egui::Button::new(label("Open Folder")));
                let open = match &reason {
                    Some(reason) => open.on_disabled_hover_text(reason.as_str()),
                    None => open,
                };
                if open.clicked() {
                    change = Some(Change::OpenFolder);
                    ui.close();
                }
                if row.draws() {
                    let mut percent = row.transparency;
                    let slider = egui::Slider::new(&mut percent, 0..=100).suffix("%");
                    look::slider(ui);
                    if ui.add(slider.text("Transparency")).changed() {
                        change = Some(Change::SeeThrough(percent));
                    }
                }
                if let Some((at, n)) = self.map.place_of(i).filter(|(_, n)| *n > 1) {
                    ui.separator();
                    for (text, to, can) in [
                        ("Move to the Top", Move::Top, at > 0),
                        ("Move Up", Move::Up, at > 0),
                        ("Move Down", Move::Down, at + 1 < n),
                        ("Move to the Bottom", Move::Bottom, at + 1 < n),
                    ] {
                        if ui.add_enabled(can, egui::Button::new(text)).clicked() {
                            change = Some(Change::Shift(to));
                            ui.close();
                        }
                    }
                }
                ui.separator();
                if ui.button(label("Properties…")).clicked() {
                    change = Some(Change::Properties);
                    ui.close();
                }
            });
        change
    }

    /// What the colours of the layer on top mean, in a corner of the map.
    fn legend(&mut self, ctx: &egui::Context, on: egui::Rect, top_inset: f32) {
        let Some(i) = self.map.explained() else {
            return;
        };
        let row = &self.map.rows[i];
        let opacity = 1.0 - f32::from(row.transparency) / 100.0;
        let unit = self.project.as_ref().map_or("", |p| p.length_unit());
        // The plan's name, for one of its maps.
        let plan = row.map.and_then(|_| tree::parent(&self.map.rows, i));
        let plan = plan.map(|k| self.map.rows[k].name.clone());
        let mut range = None;
        let frame = egui::Frame::popup(&ctx.global_style());
        let frame = frame.fill(frame.fill.gamma_multiply(0.92));
        let corner = on.right_top() + egui::vec2(-8.0, top_inset + 8.0);
        egui::Area::new(egui::Id::unique("legend"))
            .order(egui::Order::Middle)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(corner)
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.set_max_width((on.width() * 0.5).clamp(80.0, 260.0));
                    // An area keeps the height of the legend it showed before.
                    ui.set_max_height((on.height() - top_inset - 32.0).max(40.0));
                    let name = |unit: &str| format!("{}, {unit}", row.name);
                    if let Some(plan) = &plan {
                        ui.small(plan);
                    }
                    match (&row.legend, row.map) {
                        (_, Some(map)) => {
                            let ramp = &self.map.ramps[map];
                            let velocity = layers::MAPS[map].0 == "Velocity";
                            let unit = if velocity {
                                format!("{unit}/s")
                            } else {
                                unit.into()
                            };
                            ui.strong(name(&unit));
                            legend::ramp(ui, &ramp.stops(), opacity);
                            range = legend::range(ui, ramp).map(|r| (map, r));
                        }
                        (Some(Legend::Ramp(stops)), _) => {
                            ui.strong(name(unit));
                            legend::ramp(ui, stops, opacity);
                        }
                        (Some(Legend::Classes(classes)), _) => {
                            ui.strong(&row.name);
                            legend::classes(ui, classes, opacity);
                        }
                        (None, None) => {}
                    }
                });
            });
        if let Some((map, range)) = range {
            self.map.choose_range(map, range);
        }
    }
}

/// Points.
const INDENT: f32 = 14.0;
const FOLD: f32 = 14.0;

/// The triangle that shows or hides what is below a row.
fn fold(ui: &mut Ui, row: &Row) -> egui::Response {
    let (_, response) = ui.allocate_exact_size(egui::vec2(FOLD, FOLD), egui::Sense::click());
    let openness = if row.open { 1.0 } else { 0.0 };
    let icon = response.clone().with_new_rect(response.rect.shrink(2.0));
    egui::collapsing_header::paint_default_icon(ui, openness, &icon);
    response.widget_info(|| {
        let label = format!("Layers of {}", row.name);
        egui::WidgetInfo::selected(egui::Role::DisclosureTriangle, true, row.open, label)
    });
    response
}

/// Points.
const LINE_SAMPLE: f32 = 16.0;

fn line_sample(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(LINE_SAMPLE, 14.0), egui::Sense::hover());
    let middle = egui::pos2(rect.left(), rect.center().y - 1.5);
    let line = egui::Rect::from_min_size(middle, egui::vec2(LINE_SAMPLE, 3.0));
    ui.painter().rect_filled(line, 1.0, color);
}

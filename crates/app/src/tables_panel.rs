//! The geometry table and curve of a place that was clicked on the map or found by its name.

use super::*;
use crate::map::{Near, REACH};
use egui::{ComboBox, ScrollArea, Sense, Stroke, vec2};
use ras_gui_core::tables::{self, Catalog, Curve, Kind, Line, Number, Place, Table};
use rustgis_engine::geom::Coord;
use std::collections::BTreeSet;

/// What the tables are asked for.
#[derive(Clone, Default)]
enum Ask {
    /// What places the file has.
    #[default]
    File,
    Place(Place),
    Click(Near),
}

/// The panel, while it is open.
#[derive(Default)]
pub(super) struct Tables {
    /// The file the user chose. Without one it is the first of the plan's.
    file: Option<PathBuf>,
    /// What was typed to find a place.
    typed: String,
    /// Whether the field for that still has to get the keyboard.
    focus: bool,
    /// The column that the curve shows, by its name in the file.
    column: String,
    asked: Ask,
    pub(super) job: Option<Job<Result<Answer, String>>>,
    answer: Option<Result<Answer, String>>,
    /// Looks once a second whether the file is still what it was.
    watch: Option<Job<bool>>,
    changed: bool,
    /// When it was opened, in the window's time.
    opened: f64,
}

pub(super) struct Answer {
    catalog: Arc<Catalog>,
    /// Those that were asked for. More than one is to choose from.
    places: Result<Vec<Place>, String>,
    /// The only place.
    shown: Option<Shown>,
}

struct Shown {
    place: Place,
    table: Result<Table, String>,
    mark: Vec<Vec<Coord>>,
}

/// Where lines in the model's coordinates are on the map.
type Drawing<'a> = &'a dyn Fn(&[Line]) -> Result<Vec<Vec<Coord>>, String>;

fn answer(
    file: &Path,
    known: Option<Arc<Catalog>>,
    asked: Ask,
    drawing: Drawing<'_>,
) -> Result<Answer, String> {
    let known = known.filter(|c| c.path == file && c.check().is_ok());
    let catalog = known.map_or_else(|| tables::open(file).map(Arc::new), Ok)?;
    let places = match asked {
        Ask::File => Ok(Vec::new()),
        Ask::Place(place) => Ok(vec![place]),
        Ask::Click(near) => clicked(&catalog, &near, drawing),
    };
    let shown = match places.as_deref() {
        Ok([place]) => Some(Shown {
            place: place.clone(),
            table: catalog.read(place.clone()),
            // A place without a shape in the file still has its table.
            mark: catalog
                .shape(place.clone())
                .and_then(|lines| drawing(&lines))
                .unwrap_or_default(),
        }),
        _ => None,
    };
    Ok(Answer {
        catalog,
        places,
        shown,
    })
}

/// The one line that is within reach of the click, or else every place there is at it.
fn clicked(catalog: &Catalog, near: &Near, drawing: Drawing<'_>) -> Result<Vec<Place>, String> {
    let (mut lines, mut areas, mut cells) = (Vec::new(), Vec::new(), Vec::new());
    for hit in &near.hits {
        match &hit.place {
            Place::Cell(area, number) => cells.push(((area.as_str(), *number), hit)),
            Place::Storage(_) => areas.extend(hit.inside.then(|| hit.place.clone())),
            _ => lines.push((near.view.distance(&hit.lines), hit.place.clone())),
        }
    }
    lines.retain(|(far, _)| *far <= REACH);
    if near.closer > 1.0 && !cells.is_empty() {
        if lines.is_empty() && areas.is_empty() {
            return Err(format!(
                "The cells are too small to tell apart here. Zoom in, about {:.0} times closer.",
                near.closer.ceil()
            ));
        }
        cells.clear();
    }
    let numbers: Vec<_> = cells.iter().map(|(number, _)| *number).collect();
    for (((area, number), hit), faces) in cells.into_iter().zip(catalog.faces(&numbers)?) {
        let (faces, own): (Vec<_>, Vec<_>) = faces.into_iter().unzip();
        let own = drawing(&own)?;
        let corners = |lines: &[Vec<Coord>]| -> BTreeSet<_> {
            let all = lines.iter().flatten();
            all.map(|p| (p.x.to_bits(), p.y.to_bits())).collect()
        };
        if corners(&hit.lines) != corners(&own) {
            return Err(format!(
                "Cell {number} of {area} has another shape in this file than on the map, so its \
                 numbers may mean other cells."
            ));
        }
        for (face, line) in faces.into_iter().zip(own) {
            let face = Place::Face(area.to_owned(), face);
            let far = near.view.distance(&[line]);
            // The cell on its other side has it too.
            if far <= REACH && !lines.iter().any(|(_, line)| *line == face) {
                lines.push((far, face));
            }
        }
        areas.extend(hit.inside.then(|| hit.place.clone()));
    }
    if lines.is_empty() && areas.is_empty() {
        return Err("Nothing with a table is drawn here.".into());
    }
    if lines.len() == 1 {
        areas.clear();
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(lines
        .into_iter()
        .map(|(_, line)| line)
        .chain(areas)
        .collect())
}

impl App {
    /// The files that can hold tables for the selected plan: the one it would run from first.
    fn table_files(&self) -> Vec<PathBuf> {
        let Some(plan) = self.plan() else {
            return Vec::new();
        };
        let (input, unfinished) = match &plan.input {
            Input::Ready { path, .. } => (Some(path.clone()), None),
            Input::Missing { hdf, .. } => (None, hdf.clone()),
        };
        let runs = self.runs.iter().filter(|r| r.plan == plan.number);
        let runs = runs.filter_map(|r| r.output.clone());
        let others = self.other_hec_ras_results(plan).into_iter().map(|r| r.1);
        let files = input.into_iter().chain(plan.geometry_hdf.clone());
        let files = files.chain(unfinished).chain(plan.native_results.clone());
        let mut seen = HashSet::new();
        let files = files.chain(runs).chain(others);
        files.filter(|f| seen.insert(f.clone())).collect()
    }

    /// Opens the panel to type a place, or closes it.
    pub(super) fn toggle_tables(&mut self, ctx: &egui::Context) {
        if self.tables.is_some() {
            return self.close_tables();
        }
        self.ask_tables(Ask::File, ctx);
        self.tables.iter_mut().for_each(|t| t.focus = true);
    }

    pub(super) fn close_tables(&mut self) {
        if self.tables.take().is_some() {
            self.map.mark.clear();
            self.map.keep_still = !self.plan_panel && !self.layer_panel;
        }
    }

    pub(super) fn click_map(&mut self, at: egui::Pos2, double: bool, ctx: &egui::Context) {
        if double {
            // It zooms the map. The panel that the first of its clicks opened goes again.
            let now = ctx.input(|i| i.time);
            if self.tables.as_ref().is_some_and(|t| now - t.opened < 0.5) {
                self.close_tables();
            }
        } else if let Some(near) = self.map.near(at)
            // A click beside the model opens no panel.
            && (self.tables.is_some() || !near.hits.is_empty())
        {
            self.ask_tables(Ask::Click(near), ctx);
        }
    }

    /// Marks the place again after the map was read again.
    pub(super) fn mark_again(&mut self, ctx: &egui::Context) {
        if let Some(t) = &self.tables {
            let shown = t.answer.iter().flatten().find_map(|a| a.shown.as_ref());
            let place = shown.map(|s| Ask::Place(s.place.clone()));
            self.ask_tables(place.unwrap_or_default(), ctx);
        }
    }

    fn ask_tables(&mut self, asked: Ask, ctx: &egui::Context) {
        let first = self.table_files().into_iter().next();
        if self.tables.is_none() {
            self.map.keep_still = !self.plan_panel && !self.layer_panel;
        }
        let t = self.tables.get_or_insert_with(|| Tables {
            opened: ctx.input(|i| i.time),
            ..Tables::default()
        });
        let known = t.answer.take().and_then(Result::ok).map(|a| a.catalog);
        t.asked = asked.clone();
        t.watch = None;
        t.changed = false;
        self.map.mark.clear();
        let drawing = self.map.drawing_of();
        // What was asked before is dropped with its answer.
        t.job = t.file.clone().or(first).map(|file| {
            let work = move || answer(&file, known, asked, &drawing);
            Job::start(ctx, work)
        });
    }

    pub(super) fn poll_tables(&mut self, ctx: &egui::Context) {
        let Some(t) = &mut self.tables else { return };
        if let Some(job) = &mut t.job {
            job.poll_doing("Reading the tables");
        }
        if let Some(Job::Ready(answer)) = t.job.take_if(|j| matches!(j, Job::Ready(_))) {
            let shown = answer.as_ref().ok().and_then(|a| a.shown.as_ref());
            self.map.mark = shown.map(|s| s.mark.clone()).unwrap_or_default();
            t.answer = Some(answer);
        }
        if let Some(watch) = &mut t.watch {
            watch.poll_or(|| false);
        }
        if let Some(Job::Ready(changed)) = t.watch.take_if(|j| matches!(j, Job::Ready(_))) {
            t.changed = changed;
        }
        if let (Some(Ok(a)), None, false) = (&t.answer, &t.watch, t.changed) {
            let catalog = a.catalog.clone();
            t.watch = Some(Job::start(ctx, move || {
                std::thread::sleep(Duration::from_secs(1));
                catalog.check().is_err()
            }));
        }
    }

    pub(super) fn tables_panel(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let files = self.table_files();
        let Some(mut t) = self.tables.take() else {
            return;
        };
        let mut ask = None;
        let mut close = false;
        let mut zoom = false;
        ScrollArea::vertical()
            .id_salt("tables")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // They belong to the field while something is typed.
                if t.typed.is_empty() {
                    scroll_keys(ui, ui.clip_rect().height());
                }
                ui.horizontal(|ui| {
                    ui.strong("Geometry tables");
                    let left = egui::Layout::right_to_left(egui::Align::Center);
                    ui.with_layout(left, |ui| {
                        close = ui.small_button("Close").on_hover_text("Esc").clicked();
                    });
                });
                t.find(ui, &mut ask);
                if files.is_empty() {
                    ui.label("This plan has no file with a geometry yet.");
                } else {
                    self.table_file(ui, &mut t, &files, &mut ask);
                }
                if t.job.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Reading the tables…");
                    });
                }
                let wrong = match &t.answer {
                    Some(Err(e)) => Some((bad(ui), e.as_str())),
                    _ if t.changed => Some((warn(ui), "Out of date: the file has changed.")),
                    _ => None,
                };
                if let Some((color, why)) = wrong {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(color, why);
                        if ui.button("Read again").clicked() {
                            ask = Some(t.asked.clone());
                        }
                    });
                }
                if let Some(Ok(a)) = &t.answer {
                    zoom = a.show(ui, &mut t.column, &mut ask);
                }
            });
        self.tables = Some(t);
        if zoom && let Err(e) = self.map.zoom_to_mark() {
            self.report(Notice::Project, e);
        }
        if let Some(asked) = ask {
            self.ask_tables(asked, ctx);
        }
        if close {
            self.close_tables();
        }
    }

    /// The file the tables come from, and what stands in it about them.
    fn table_file(&self, ui: &mut Ui, t: &mut Tables, files: &[PathBuf], ask: &mut Option<Ask>) {
        let name = |file: &Path| {
            let what = self.what_is(file).map(|(_, what)| what + ", ");
            what.unwrap_or_default() + &tree::file_name(file)
        };
        // The plan can have got another first file since.
        let now = match &t.answer {
            Some(Ok(a)) => a.catalog.path.clone(),
            _ => t.file.clone().unwrap_or_else(|| files[0].clone()),
        };
        ui.horizontal(|ui| {
            let label = ui.label("Tables of");
            let list = ComboBox::from_id_salt("tables of").width(ui.available_width() - 4.0);
            let list = list.selected_text(name(&now)).truncate();
            let list = list.show_ui(ui, |ui| {
                for file in files {
                    let choice = ui.selectable_label(*file == now, name(file));
                    if choice.on_hover_text(file.display().to_string()).clicked() {
                        t.file = Some(file.clone());
                        *ask = Some(t.asked.clone());
                    }
                }
            });
            let list = list.response.labelled_by(label.id);
            list.on_hover_text(now.display().to_string());
        });
        let Some(Ok(a)) = &t.answer else { return };
        let c = &a.catalog;
        let kind = match c.kind {
            Kind::Geometry => "a geometry file",
            Kind::Prepared => "a prepared plan",
            Kind::Results => "a file with results",
        };
        let area = a.shown.as_ref().and_then(|s| match &s.place {
            Place::Cell(area, _) | Place::Face(area, _) => c.area(area).ok()?.computed.as_ref(),
            _ => None,
        });
        let unknown = "not recorded";
        let made = area.or(c.computed.as_ref()).map_or(unknown, String::as_str);
        let version = c.version.as_ref().map_or(unknown.into(), |version| {
            format!("{version}, which is no proof of what made them")
        });
        ui.small(format!(
            "As found: {kind}. Tables made: {made}. Version in the file: {version}."
        ));
    }
}

impl Tables {
    /// The places it shows, or what it says in place of them.
    #[cfg(test)]
    pub(super) fn found(&self) -> Vec<String> {
        match self.answer.as_ref().map(|a| a.as_ref().map(|a| &a.places)) {
            Some(Ok(Ok(places))) => places.iter().map(ToString::to_string).collect(),
            Some(Ok(Err(why)) | Err(why)) => vec![why.clone()],
            None => Vec::new(),
        }
    }

    /// The field for a place's number or name, and what fits it.
    fn find(&mut self, ui: &mut Ui, ask: &mut Option<Ask>) {
        let entered = ui
            .horizontal(|ui| {
                let label = ui.label("Find");
                let field = egui::TextEdit::singleline(&mut self.typed)
                    .hint_text("cell 12, or a name")
                    .desired_width(ui.available_width());
                let field = ui.add(field).labelled_by(label.id);
                if std::mem::take(&mut self.focus) {
                    field.request_focus();
                }
                field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
            })
            .inner;
        let Some(Ok(a)) = self
            .answer
            .as_ref()
            .filter(|_| !self.typed.trim().is_empty())
        else {
            return;
        };
        let found = a.catalog.find(&self.typed);
        *ask = found
            .first()
            .filter(|_| entered)
            .map(|p| Ask::Place(p.clone()));
        if found.is_empty() {
            ui.label("No place in this file has this number or name.");
        }
        choose(ui, &found[..found.len().min(8)], ask);
        if found.len() > 8 {
            ui.small(format!("and {} more", found.len() - 8));
        }
        if ask.is_some() {
            self.typed.clear();
        }
    }
}

fn choose(ui: &mut Ui, places: &[Place], ask: &mut Option<Ask>) {
    for place in places {
        if ui.button(place.to_string()).clicked() {
            *ask = Some(Ask::Place(place.clone()));
        }
    }
}

impl Answer {
    /// Returns whether the map is to show the place.
    fn show(&self, ui: &mut Ui, column: &mut String, ask: &mut Option<Ask>) -> bool {
        ui.separator();
        let mut zoom = false;
        match (&self.places, &self.shown) {
            (Err(why), _) => {
                ui.label(why);
            }
            (_, Some(shown)) => {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(shown.place.to_string());
                    zoom = !shown.mark.is_empty() && ui.small_button("Zoom to it").clicked();
                    if let Ok(table) = &shown.table {
                        let copy = ui.small_button("Copy");
                        let copy = copy.on_hover_text("With all digits, for a spreadsheet");
                        if copy.clicked() {
                            ui.ctx().copy_text(table.copy());
                        }
                    }
                });
                shown.show(ui, &self.catalog, column);
            }
            (Ok(several), None) if !several.is_empty() => {
                ui.label("There are several places here:");
                choose(ui, several, ask);
            }
            _ => {
                ui.label("Click a cell, a face, a cross section or a storage area on the map.");
                if let Some(why) = self.catalog.no_tables() {
                    ui.colored_label(warn(ui), format!("This file has no tables: {why}."));
                }
            }
        }
        if self.catalog.unassigned > 0 {
            let n = self.catalog.unassigned;
            ui.small(format!("Tables that belong to no cross section: {n}"));
        }
        if !self.catalog.not_shown.is_empty() {
            let names = self.catalog.not_shown.join(", ");
            ui.small(format!("Not shown: not built yet: {names}"));
        }
        zoom
    }
}

/// A number as it fits on the screen. The exact one is there on hovering.
fn number(ui: &mut Ui, before: &str, value: Number, unit: &str) {
    let exact = value.to_string();
    let short = value.short();
    let label = ui.label(format!("{before}{short} {unit}").trim_end());
    if short != exact {
        label.on_hover_text(exact);
    }
}

impl Shown {
    fn show(&self, ui: &mut Ui, catalog: &Catalog, column: &mut String) {
        let table = match &self.table {
            Ok(table) => table,
            Err(why) => {
                ui.label(format!("No table: {why}."));
                return self.meaning(ui, catalog);
            }
        };
        for single in &table.singles {
            let name = format!("{}: ", single.column.name);
            number(ui, &name, single.value, &single.column.unit);
        }
        for name in &table.not_recorded {
            ui.label(format!("{name}: not recorded"));
        }
        self.meaning(ui, catalog);
        let curve = match &table.curve {
            Ok(curve) => curve,
            Err(why) => {
                ui.label(format!("No table: {why}."));
                return;
            }
        };
        let others = || (0..curve.columns.len()).filter(|i| *i != curve.elevation);
        let find = |name: &str| others().find(|i| curve.columns[*i].stored == name);
        let Some(mut shown) = find(column).or_else(|| others().next()) else {
            return;
        };
        if others().count() > 1 {
            ui.horizontal(|ui| {
                let label = ui.label("Curve of");
                let list = ComboBox::from_id_salt("curve of");
                let list = list.selected_text(&curve.columns[shown].name);
                let list = list.show_ui(ui, |ui| {
                    for i in others() {
                        let name = &curve.columns[i].name;
                        if ui.selectable_value(&mut shown, i, name).clicked() {
                            column.clone_from(&curve.columns[i].stored);
                        }
                    }
                });
                list.response.labelled_by(label.id);
            });
        }
        draw(ui, curve, shown);
        if let Some(note) = table.note {
            ui.small(format!("{note}."));
        }
        rows(ui, curve);
    }

    /// What changes the meaning of the numbers.
    fn meaning(&self, ui: &mut Ui, catalog: &Catalog) {
        let mut lines = Vec::new();
        match &self.place {
            Place::Cell(area, _) | Place::Face(area, _) => {
                for (name, value) in catalog.area(area).iter().flat_map(|a| &a.settings) {
                    let name = match name.as_str() {
                        "Composite LC" => "One roughness for the whole cell",
                        "Multiple Face Mann n" => "Roughness changes along a face",
                        other => other,
                    };
                    lines.push(format!("{name}: {value}"));
                }
            }
            Place::Section(river, reach, station) => {
                let same = |x: &&tables::CrossSection| {
                    (&x.river, &x.reach, &x.station) == (river, reach, station)
                };
                if let Some(x) = catalog.sections.iter().find(same) {
                    let friction = x.friction.as_deref().unwrap_or("not recorded");
                    lines.push(format!("Kind of friction: {friction}"));
                    lines.extend(x.changes.iter().map(|(name, _)| match name.as_str() {
                        "Flow Roughness" => "Roughness changes with the flow".into(),
                        _ => "Roughness changes with the season".into(),
                    }));
                }
            }
            Place::Storage(_) => {}
        }
        for line in lines {
            ui.small(line);
        }
    }
}

/// The water surface upwards and the quantity to the right, with straight lines between the rows.
fn draw(ui: &mut Ui, curve: &Curve, column: usize) {
    let (all, response) = ui.allocate_exact_size(vec2(ui.available_width(), 150.0), Sense::hover());
    let rows = || curve.values.chunks(curve.columns.len());
    let (up, right) = (&curve.columns[curve.elevation], &curve.columns[column]);
    response.widget_info(|| {
        let label = format!("{} by {}, {} rows", right.name, up.name, rows().len());
        egui::WidgetInfo::labeled(egui::Role::GraphicsDocument, true, label)
    });
    let ends = |i: usize| {
        let numbers = || rows().map(|r| r[i]).filter(|v| v.value().is_finite());
        let order = |a: &Number, b: &Number| a.value().total_cmp(&b.value());
        numbers().min_by(order).zip(numbers().max_by(order))
    };
    let Some(((low, high), (least, most))) = ends(curve.elevation).zip(ends(column)) else {
        return;
    };
    let line = ui.text_style_height(&egui::TextStyle::Small);
    let mut plot = all.shrink2(vec2(6.0, 0.0));
    plot.min.y += line + 6.0;
    plot.max.y -= 2.0 * line + 6.0;
    let painter = ui.painter_at(all);
    let font = egui::TextStyle::Small.resolve(ui.style());
    let ink = ui.visuals().text_color();
    let text =
        |at, side: egui::Align2, text| painter.text(at, side, text, font.clone(), ink).right();
    use egui::Align2;
    text(all.left_top(), Align2::LEFT_TOP, up.heading());
    text(all.right_bottom(), Align2::RIGHT_BOTTOM, right.heading());
    let top = text(plot.left_top(), Align2::LEFT_TOP, high.short());
    let bottom = text(plot.left_bottom(), Align2::LEFT_BOTTOM, low.short());
    plot.min.x = top.max(bottom) + 6.0;
    let below = vec2(0.0, 4.0);
    text(plot.left_bottom() + below, Align2::LEFT_TOP, least.short());
    text(plot.right_bottom() + below, Align2::RIGHT_TOP, most.short());
    let frame = vec![plot.left_top(), plot.left_bottom(), plot.right_bottom()];
    painter.line(frame, Stroke::new(1.0, ui.visuals().weak_text_color()));
    // A curve with one row is a point in the middle.
    let along = |v: Number, a: Number, b: Number| {
        let part = (v.value() - a.value()) / (b.value() - a.value());
        if part.is_nan() { 0.5 } else { part as f32 }
    };
    let points = rows().map(|row| {
        let x = along(row[column], least, most);
        let y = along(row[curve.elevation], low, high);
        let known = row[column].value().is_finite();
        known.then(|| plot.lerp_inside(vec2(x, 1.0 - y)))
    });
    let points: Vec<_> = points.collect();
    let color = ui.visuals().hyperlink_color;
    for ends in points.windows(2) {
        if let [Some(a), Some(b)] = ends {
            painter.line_segment([*a, *b], Stroke::new(1.5, color));
        }
    }
    for point in points.into_iter().flatten() {
        painter.circle_filled(point, 2.0, color);
    }
}

/// The width of a column of the table, in points.
const WIDTH: f32 = 84.0;

fn rows(ui: &mut Ui, curve: &Curve) {
    use egui::{Align, Layout};
    ScrollArea::horizontal().id_salt("table").show(ui, |ui| {
        ui.horizontal_top(|ui| {
            for column in &curve.columns {
                let right = Layout::top_down(Align::Max);
                ui.allocate_ui_with_layout(vec2(WIDTH, 0.0), right, |ui| {
                    let name = RichText::new(column.heading()).small().strong();
                    ui.add(egui::Label::new(name).wrap());
                });
            }
        });
        let height = ui.text_style_height(&egui::TextStyle::Body);
        for row in curve.values.chunks(curve.columns.len()) {
            let width = (WIDTH + ui.spacing().item_spacing.x) * row.len() as f32;
            let (_, line) = ui.allocate_space(vec2(width, height));
            // A long table would hold up the window.
            if !ui.is_rect_visible(line) {
                continue;
            }
            let left = Layout::left_to_right(Align::Center);
            let mut line = ui.new_child(egui::UiBuilder::new().max_rect(line).layout(left));
            for value in row {
                let right = Layout::right_to_left(Align::Center);
                line.allocate_ui_with_layout(vec2(WIDTH, height), right, |ui| {
                    number(ui, "", *value, "");
                });
            }
        }
    });
}

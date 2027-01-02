//! The geometry table and curve of a place that was clicked on the map or found by its name.

use super::*;
#[path = "tables_compare.rs"]
mod compare;
use crate::checks::Look;
use crate::map::{Click, Near, Outlines, REACH};
use compare::Book;
use egui::accesskit::Role;
use egui::{ComboBox, ScrollArea, Sense, Stroke, UiBuilder, vec2};
use ras_gui_core::tables::{self, Catalog, Curve, Kind, Line, Number, Place, Refusal, Table};
use ras_gui_core::turns;
use rustgis_engine::geom::Coord;
use std::collections::BTreeSet;

/// A place, and its lines in the file when it was chosen. Nobody knows them before it was read, and
/// then it is chosen by its number or name, or on the map that is still shown.
type Chosen = (Place, Option<Vec<Line>>);

/// Lines as the map draws them.
type Drawn = Vec<Vec<Coord>>;

/// What the tables are asked for.
#[derive(Clone, Default)]
pub(super) enum Ask {
    /// What places the file has.
    #[default]
    File,
    Place(Chosen),
    Click(Near),
}

/// The panel, while it is open.
#[derive(Default)]
pub(super) struct Tables {
    /// The file the user chose. Without one it is the first of the plan's.
    file: Option<PathBuf>,
    view: compare::View,
    counting: Option<compare::Progress>,
    #[cfg(test)]
    pub(crate) in_count: Option<crate::tables_tests::DuringCount>,
    /// What was typed to find a place.
    typed: String,
    /// Enter was pressed for it. That counts once the places of the file are known.
    entered: bool,
    /// Whether the field for that still has to get the keyboard.
    focus: bool,
    /// The column that the curve shows, by its name in the file.
    column: String,
    asked: Ask,
    /// What was read last, for the next place in the same file.
    catalog: Option<Book>,
    pub(super) job: Option<Look<Result<Answer, Refusal>>>,
    /// Read, and shown once its file was looked at again.
    late: Option<Answer>,
    answer: Option<Answer>,
    /// Looks once a second whether the file is still what it was.
    watch: Option<Look<Option<Refusal>>>,
    /// Why the file must be read again.
    wrong: Option<Refusal>,
    /// What a click on the map took the place of, if it was one: a double-click brings it back.
    before: Option<Option<Box<Tables>>>,
}

pub(super) struct Answer {
    catalog: Book,
    /// What to ask for to have the same place again.
    asked: Ask,
    /// Those that were asked for. More than one is to choose from.
    places: Result<Vec<Chosen>, String>,
    /// The only place.
    shown: Option<Shown>,
}

struct Shown {
    place: Place,
    /// Or a sentence that says why there is none.
    table: Option<Result<Table, String>>,
    beside: Option<Result<ras_gui_core::table_compare::Beside, String>>,
    /// Where it is, if the map shows it.
    mark: Option<Drawn>,
}

/// What is wrong with the file ends the reading. What is wrong with a place is an answer.
fn told<T>(read: Result<T, Refusal>) -> Result<Result<T, String>, Refusal> {
    match read {
        Err(Refusal::Place(why)) => Ok(Err(why)),
        read => read.map(Ok),
    }
}

/// Reads what was asked for, as long as somebody wants it.
pub(super) fn answer(
    file: &Path,
    known: Option<Book>,
    mut asked: Ask,
    map: &Outlines,
    wanted: &dyn Fn() -> bool,
) -> Result<Answer, Refusal> {
    let go_on = || wanted().then_some(()).ok_or_else(given_up);
    go_on()?;
    let known = known.filter(|c| c.pair().is_some() || c.path == file && c.check().is_ok());
    let catalog = known.map_or_else(|| tables::open(file).map(|c| Book::One(Arc::new(c))), Ok)?;
    go_on()?;
    let places = told(match &asked {
        Ask::File => Ok(Vec::new()),
        Ask::Place(chosen) => Ok(vec![chosen.clone()]),
        Ask::Click(near) => {
            let first = near.hits.first();
            let source = first.map_or(&*catalog, |h| catalog.source(&h.place));
            clicked(source, near, map)
        }
    })?;
    let shown = match places.as_deref() {
        Ok([(place, was)]) => {
            go_on()?;
            let source = catalog.source(place);
            let mut beside = None;
            let (table, mark) = match told(same(source, place, was.as_deref(), map, &go_on))? {
                Ok((again, mark)) => {
                    go_on()?;
                    asked = again;
                    if let Some(c) = catalog.pair() {
                        beside = Some(told(c.place(place, c.limits))?);
                    }
                    let table = if matches!(beside, Some(Ok(_))) {
                        None
                    } else {
                        let read = told(source.read(place.clone()))?;
                        Some(read.map_err(|why| format!("No table: {why}.")))
                    };
                    (table, mark)
                }
                Err(why) => (Some(Err(why)), None),
            };
            Some(Shown {
                place: place.clone(),
                table,
                beside,
                mark,
            })
        }
        _ => None,
    };
    Ok(Answer {
        catalog,
        asked,
        places,
        shown,
    })
}

fn given_up() -> Refusal {
    Refusal::File(ras_gui_core::layers::GIVEN_UP, String::new())
}

/// The sides of a shape, whichever way and in whichever order they are drawn. Those without a length
/// count only if there are no others.
pub(super) fn outline(lines: &[Vec<Coord>]) -> BTreeSet<[(u64, u64); 2]> {
    let ends = lines
        .iter()
        .flat_map(|line| line.iter().zip(line.iter().skip(1).chain(line.last())));
    let sides = ends.map(|(a, b)| {
        let mut ends = [a, b].map(|p| (p.x.to_bits(), p.y.to_bits()));
        ends.sort();
        ends
    });
    let mut sides: BTreeSet<_> = sides.collect();
    if sides.iter().any(|[a, b]| a != b) {
        sides.retain(|[a, b]| a != b);
    }
    sides
}

/// What to ask for to have the place again, and its lines on the map if it is drawn there. The place
/// is refused if it isn't the same in the file and on the map, or if its lines aren't those it had
/// when it was chosen. The map draws no face by itself, so the cells beside it have to be the same.
fn same(
    catalog: &Catalog,
    place: &Place,
    was: Option<&[Line]>,
    map: &Outlines,
    go_on: &dyn Fn() -> Result<(), Refusal>,
) -> Result<(Ask, Option<Drawn>), Refusal> {
    let parts = match place {
        Place::Face(area, i) => match told(catalog.beside(area, *i))? {
            Ok(cells) => {
                let cells = cells.into_iter();
                cells.map(|cell| Place::Cell(area.clone(), cell)).collect()
            }
            Err(why) => {
                return Err(Refusal::Place(format!(
                    "No table: {why}. Choose another file under Tables of, or make this one again."
                )));
            }
        },
        _ => vec![place.clone()],
    };
    let mut shows = false;
    for part in parts {
        let Some(drawn) = map.of(&part) else {
            continue;
        };
        go_on()?;
        let own = told(catalog.shape(part.clone()))?;
        let own = own.map_err(|why| format!("No table: {why}."))?;
        if outline(&drawn) != outline(&map.draw(&own)?) {
            return Err(Refusal::Place(format!(
                "{part} is not the same in this file as on the map, so the table can be that of \
                 another place. Choose another file under Tables of, or reload the map and choose the \
                 place again."
            )));
        }
        shows = true;
    }
    go_on()?;
    let lines = told(catalog.shape(place.clone()))?.unwrap_or_default();
    let sides = |lines: &[Line]| {
        let points = |line: &Line| line.iter().map(|&[x, y]| Coord::new(x, y)).collect();
        outline(&lines.iter().map(points).collect::<Vec<_>>())
    };
    if was.is_some_and(|was| sides(was) != sides(&lines)) {
        return Err(Refusal::Place(format!(
            "{place} is not the same in this file as when it was chosen, so the table can be that of \
             another place. Choose it again on the map or with Find."
        )));
    }
    let drawn = shows.then(|| map.draw(&lines)).transpose()?;
    Ok((Ask::Place((place.clone(), Some(lines))), drawn))
}

/// The one line that is within reach of the click, or else every place there is at it.
fn clicked(catalog: &Catalog, near: &Near, map: &Outlines) -> Result<Vec<Chosen>, Refusal> {
    if near.hits.is_empty() {
        return Err(Refusal::Place(match near.closer {
            closer if closer > 1.0 => format!(
                "The cells are too small to tell apart here. Zoom in, about {:.0} times closer.",
                closer.ceil()
            ),
            _ => "Nothing with a table is drawn here. Click a drawn feature or use Find.".into(),
        }));
    }
    let (mut lines, mut areas, mut cells) = (Vec::new(), Vec::new(), Vec::new());
    for hit in &near.hits {
        match &hit.place {
            Place::Cell(area, number) => cells.push(((area.as_str(), *number), hit)),
            Place::Storage(_) => areas.push((hit.place.clone(), None)),
            _ => lines.push((near.view.distance(&hit.lines), (hit.place.clone(), None))),
        }
    }
    let numbers: Vec<_> = cells.iter().map(|(number, _)| *number).collect();
    for (((area, _), hit), faces) in cells.into_iter().zip(catalog.faces(&numbers)?) {
        let (faces, own): (Vec<_>, Vec<_>) = faces.into_iter().unzip();
        let drawn = map.draw(&own)?;
        if outline(&hit.lines) != outline(&drawn) {
            // The faces of this one are not where the map has them.
            return Ok(vec![(hit.place.clone(), None)]);
        }
        for ((face, line), drawn) in faces.into_iter().zip(&own).zip(drawn) {
            let face = Place::Face(area.to_owned(), face);
            let far = near.view.distance(&[drawn]);
            // The cell on its other side has it too.
            if far <= REACH && !lines.iter().any(|(_, (line, _))| *line == face) {
                lines.push((far, (face, Some(vec![line.clone()]))));
            }
        }
        areas.extend(hit.inside.then(|| (hit.place.clone(), Some(own))));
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
    pub(super) fn table_files(&self) -> Vec<PathBuf> {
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
        let tables = plan.tables.iter().flat_map(|v| v.iter());
        let files = files.chain(tables.map(|f| f.path.clone()));
        let files = files.chain(unfinished).chain(plan.native_results.clone());
        let mut seen = HashSet::new();
        let files = files.chain(runs).chain(others);
        files.filter(|f| seen.insert(f.clone())).collect()
    }

    pub(super) fn show_tables(&mut self, path: &Path, ctx: &egui::Context) {
        self.tables = Some(Tables {
            file: Some(path.to_owned()),
            ..Default::default()
        });
        self.ask_tables(Ask::File, ctx);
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
        if matches!(self.pick, Some((Pick::Tables, _))) {
            self.pick = None;
        }
        if self.tables.take().is_some() {
            turns::TABLES.look_again();
            self.map.mark.clear();
            self.map.keep_still = !self.plan_panel && !self.layer_panel;
        }
    }

    pub(super) fn click_map(&mut self, click: Click, ctx: &egui::Context) {
        let Click::One(near) = click else {
            return self.take_back(ctx);
        };
        // A click beside the model opens no panel.
        if self.tables.is_none() && near.hits.is_empty() && near.closer <= 1.0 {
            return;
        }
        let before = self.tables.as_mut().map(|t| {
            t.counting = None;
            let new = Tables {
                view: t.view.clone(),
                file: t.file.clone(),
                column: t.column.clone(),
                catalog: t.catalog.clone(),
                ..Tables::default()
            };
            Box::new(Tables {
                job: None,
                before: None,
                ..std::mem::replace(t, new)
            })
        });
        self.ask_tables(Ask::Click(near), ctx);
        if let Some(t) = &mut self.tables {
            t.before = Some(before);
        }
    }

    /// A double-click zooms the map. What the first of its clicks changed comes back.
    fn take_back(&mut self, ctx: &egui::Context) {
        match self.tables.as_mut().and_then(|t| t.before.take()) {
            Some(Some(before)) => {
                self.tables = Some(*before);
                self.mark_shown();
                // It was still being read.
                if let Some(t) = &self.tables
                    && t.wrong.is_none()
                    && (t.answer.is_none() || t.catalog.is_none())
                {
                    self.ask_tables(t.asked.clone(), ctx);
                }
            }
            Some(None) => self.close_tables(),
            None => {}
        }
    }

    /// Marks the place that the panel shows.
    fn mark_shown(&mut self) {
        let shown = self
            .tables
            .iter()
            .filter_map(|t| t.answer.as_ref()?.shown.as_ref());
        self.map.mark = shown.filter_map(|s| s.mark.clone()).flatten().collect();
    }

    /// Asks for the place again after the map was read again.
    pub(super) fn mark_again(&mut self, ctx: &egui::Context) {
        let Some(t) = &self.tables else { return };
        let asked = match &t.asked {
            Ask::Place((_, Some(_))) => t.asked.clone(),
            // Where it was on the map before is no longer known.
            _ => Ask::File,
        };
        self.ask_tables(asked, ctx);
    }

    fn ask_tables(&mut self, asked: Ask, ctx: &egui::Context) {
        let first = self.table_files().into_iter().next();
        if self.tables.is_none() {
            self.map.keep_still = !self.plan_panel && !self.layer_panel;
        }
        let map = self.map.outlines();
        let t = self.tables.get_or_insert_default();
        if !t.view.recount {
            t.answer = None;
        }
        (t.late, t.watch, t.wrong, t.before, t.counting) = (None, None, None, None, None);
        t.asked = asked.clone();
        let known = t.catalog.clone();
        let count = t.start_count(ctx);
        // What was asked before is given up.
        t.job = t.file.clone().or(first).map(|file| {
            Look::start(ctx, move |wanted| {
                let _turn = turns::TABLES.turn(false, wanted).ok_or_else(given_up)?;
                let known = count.map(|run| run(&file)).transpose()?.or(known);
                answer(&file, known, asked, &map, &|| wanted.strong_count() > 0)
            })
        });
        turns::TABLES.look_again();
        self.mark_shown();
    }

    pub(super) fn poll_tables(&mut self, ctx: &egui::Context) {
        let Some(t) = &mut self.tables else { return };
        if let Some(look) = &mut t.job {
            let reason = "Reading the tables stopped unexpectedly";
            let why = "The file could not be read";
            look.job.poll_or(|| Err(Refusal::File(why, reason.into())));
        }
        if let Some(look) = t.job.take_if(|l| l.job.ready().is_some())
            && let Job::Ready(read) = look.job
        {
            t.counting = None;
            match read {
                Ok(answer) => {
                    t.catalog = Some(answer.catalog.clone());
                    t.asked = answer.asked.clone();
                    t.late = Some(answer);
                }
                Err(why) => t.wrong = Some(why),
            }
        }
        if let Some(look) = &mut t.watch {
            look.job.poll_or(|| None);
        }
        let mut new = false;
        if let Some(look) = t.watch.take_if(|l| l.job.ready().is_some())
            && let Job::Ready(wrong) = look.job
        {
            t.wrong = wrong;
            new = t.late.is_some();
            t.answer = t.late.take().or(t.answer.take());
        }
        if let Some(a) = t.late.as_ref().or(t.answer.as_ref())
            && t.job.is_none()
            && t.watch.is_none()
            && t.wrong.is_none()
        {
            let catalog = a.catalog.clone();
            let pause = Duration::from_secs(if t.late.is_some() { 0 } else { 1 });
            t.watch = Some(Look::start(ctx, move |wanted| {
                std::thread::sleep(pause);
                let _turn = turns::TABLES.turn(false, wanted)?;
                catalog.check().err()
            }));
        }
        if new {
            self.mark_shown();
        }
    }

    pub(super) fn tables_panel(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        // Rounding a long file label must not widen the panel and move the map.
        ui.set_max_width((ui.available_width() - 1.).floor());
        let files = self.table_files();
        let Some(mut t) = self.tables.take() else {
            return;
        };
        let (mut ask, mut close, mut zoom) = (None, false, false);
        ui.horizontal(|ui| {
            ui.strong("Geometry tables");
            if t.reads() && t.counting.is_none() {
                ui.spinner();
                ui.label("Reading…");
            }
            let left = egui::Layout::right_to_left(egui::Align::Center);
            ui.with_layout(left, |ui| {
                close = ui.button("Close").on_hover_text("Esc").clicked();
            });
        });
        t.field(ui);
        if files.is_empty() {
            ui.label("This plan has no file with a geometry yet.");
        } else {
            self.files(ui, &mut t, &files, &mut ask);
            if !t.view.note.is_empty() {
                ui.small(t.view.note);
            }
        }
        let shown = t.answer.as_ref().and_then(|a| a.shown.as_ref());
        if let Some(a) = &t.answer {
            let fresh = t.wrong.is_none() && !t.reads();
            zoom = t.view.head(ui, a, &mut ask, fresh);
        }
        if let Some(why) = t.wrong.clone() {
            let copy = t.answer.is_some() && t.view.second.is_some()
                || shown.is_some_and(|s| matches!(s.table, Some(Ok(_))));
            ui.horizontal_wrapped(|ui| {
                let tone = if copy { Tone::Warn } else { Tone::Bad };
                look::says(ui, tone, format!("{why}."));
                if copy {
                    ui.label("Copy is off until it is read again.");
                }
                if ui.button("Read again").clicked() {
                    t.catalog = None;
                    ask = Some(t.asked.clone());
                }
            });
            if let Refusal::File(_, reason) = why
                && !reason.is_empty()
            {
                ui.collapsing("Details", |ui| ui.label(reason));
            }
        }
        ui.separator();
        let finds = !t.typed.trim().is_empty();
        let pair = t.view.second.is_some();
        let place = pair && !matches!(t.asked, Ask::File);
        let mode = (pair, place, t.view.editing);
        let page = ("tables", t.answer.is_some(), finds, mode);
        ScrollArea::vertical()
            .id_salt(page)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // They belong to the field while something is typed.
                if t.typed.is_empty() {
                    scroll_keys(ui, ui.clip_rect().height());
                }
                if finds {
                    t.fitting(ui, &mut ask);
                } else if let Some(a) = &t.answer
                    && let Some(c) = a.catalog.pair()
                {
                    t.view.show(self, ui, c, a, &mut t.column, &mut ask);
                } else if let Some(a) = &t.answer {
                    let made = self.made_tables(&a.catalog.path);
                    if let Some(f) = made {
                        ui.small(steps::provenance(f));
                    }
                    a.show(ui, &mut t.column, &mut ask, made.is_none());
                }
            });
        self.tables = Some(t);
        if zoom {
            self.enlarged = false;
            self.map.zoom_to_mark();
        }
        if let Some(asked) = ask {
            self.ask_tables(asked, ctx);
        }
        if close {
            self.close_tables();
        }
    }

    fn made_tables(&self, file: &Path) -> Option<&native::GeometryFile> {
        let files = self.plan()?.tables.as_ref().ok()?;
        files
            .iter()
            .find(|f| f.path == file && f.started_ms.is_some())
    }

    /// The file the tables come from.
    fn files(&mut self, ui: &mut Ui, t: &mut Tables, files: &[PathBuf], ask: &mut Option<Ask>) {
        let name = |file: &Path| {
            if let Some(f) = self.made_tables(file) {
                return format!("Made by {}, {}", steps::origin(f), tree::file_name(file));
            }
            if self.plan().and_then(|p| p.geometry_hdf.as_deref()) == Some(file) {
                return format!("Project, {}", tree::file_name(file));
            }
            let what = self.what_is(file).map(|(_, what)| what + ", ");
            what.unwrap_or_default() + &tree::file_name(file)
        };
        // The plan can have got another first file since.
        let now = match &t.answer {
            Some(a) => a.catalog.path.clone(),
            None => t.file.clone().unwrap_or_else(|| files[0].clone()),
        };
        let mut browse = false;
        for (second, title) in [(false, "Tables of"), (true, "Compared with")] {
            let other = t.view.second.as_deref();
            let current = if second { other } else { Some(&*now) };
            let selected = |p: &Path| self.made_tables(p).map_or_else(|| name(p), steps::origin);
            let selected = current.map(selected).unwrap_or_else(|| "None".into());
            let chosen = ui
                .horizontal(|ui| {
                    let label = ui.label(title);
                    let list = ComboBox::from_id_salt(title).width(ui.available_width() - 4.);
                    let list = list.selected_text(selected).truncate();
                    let list = list.show_ui(ui, |ui| {
                        if second && look::choice(ui, current.is_none(), "None").clicked() {
                            return Some(None);
                        }
                        for file in files.iter().filter(|f| !second || **f != now) {
                            let item = look::choice(ui, current == Some(file), name(file));
                            if item.on_hover_text(file.display().to_string()).clicked() {
                                return Some(Some(file.clone()));
                            }
                        }
                        browse = second && look::choice(ui, false, "Another file…").clicked();
                        None
                    });
                    let r = list.response.labelled_by(label.id);
                    if let Some(p) = current {
                        r.on_hover_text(p.display().to_string());
                    }
                    list.inner.flatten()
                })
                .inner;
            if second && (browse || chosen.is_some()) {
                t.file.get_or_insert(now.clone());
            }
            if let Some(file) = chosen {
                if second {
                    t.view.second = file;
                } else {
                    if t.view.second == file {
                        t.view.second = None;
                    }
                    t.file = file;
                }
                t.new_files();
                *ask = Some(t.asked.clone());
            }
        }
        if browse {
            self.start_pick(Pick::Tables, ui.ctx());
        }
    }
}

impl Tables {
    pub(super) fn reads(&self) -> bool {
        self.job.is_some() || self.late.is_some()
    }

    /// The places it shows, or what it says in place of them.
    #[cfg(test)]
    pub(super) fn found(&self) -> Vec<String> {
        match (&self.answer, &self.wrong) {
            (Some(a), _) => match &a.places {
                Ok(places) => places.iter().map(|(place, _)| place.to_string()).collect(),
                Err(why) => vec![why.clone()],
            },
            (None, why) => why.iter().map(ToString::to_string).collect(),
        }
    }

    /// The field for a place's number or name.
    fn field(&mut self, ui: &mut Ui) {
        let field = ui.horizontal(|ui| {
            let label = ui.label("Find");
            let field = egui::TextEdit::singleline(&mut self.typed)
                .hint_text("cell 12, or a name")
                .desired_width(ui.available_width());
            ui.add(field).labelled_by(label.id)
        });
        let field = field.inner;
        if std::mem::take(&mut self.focus) {
            field.request_focus();
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        // Only for the file that is read now or being read, and not when a person goes on typing.
        self.entered = (self.answer.is_some() || self.reads())
            && !self.typed.trim().is_empty()
            && (enter || self.entered && !field.has_focus());
    }

    /// The places that fit what was typed.
    fn fitting(&mut self, ui: &mut Ui, ask: &mut Option<Ask>) {
        let Some(a) = &self.answer else { return };
        let entered = std::mem::take(&mut self.entered);
        let mut found = a.catalog.find(&self.typed);
        if let Book::Two(c, names) = &a.catalog {
            let extra = c.files[1]
                .find(&self.typed)
                .into_iter()
                .filter(|p| match p {
                    Place::Cell(a, i) => Some(*i) >= c.files[0].area(a).ok().and_then(|a| a.cells),
                    Place::Face(a, i) => Some(*i) >= c.files[0].area(a).ok().and_then(|a| a.faces),
                    _ => !names.contains(p),
                });
            found.extend(extra);
        }
        let found: Vec<_> = found.into_iter().map(|place| (place, None)).collect();
        let mut chosen = None;
        match found.as_slice() {
            [] => {
                ui.label(match a.catalog.no_tables() {
                    Some(why) => format!("This file has no tables: {why}."),
                    None => "No place in this file has this number or name.".into(),
                });
            }
            [only] => chosen = entered.then(|| Ask::Place(only.clone())),
            _ => {
                ui.label("Several places fit. Choose one, or type more of its name.");
                self.focus = entered;
            }
        }
        choose(ui, &found[..found.len().min(8)], &mut chosen);
        if found.len() > 8 {
            ui.small(format!("and {} more", found.len() - 8));
        }
        if chosen.is_some() {
            self.typed.clear();
            *ask = chosen;
        }
    }
}

fn choose(ui: &mut Ui, places: &[Chosen], ask: &mut Option<Ask>) {
    for chosen in places {
        if ui.button(chosen.0.to_string()).clicked() {
            *ask = Some(Ask::Place(chosen.clone()));
        }
    }
}

impl Answer {
    fn show(&self, ui: &mut Ui, column: &mut String, ask: &mut Option<Ask>, as_found: bool) {
        let c = &self.catalog;
        match (&self.places, &self.shown) {
            (Err(why), _) => {
                ui.label(why);
            }
            (_, Some(shown)) => shown.show(ui, c, column),
            (Ok(several), None) if !several.is_empty() => {
                ui.label("There are several places here:");
                choose(ui, several, ask);
            }
            _ => {
                ui.label("Click a cell, a face, a cross section or a storage area on the map.");
                if let Some(why) = c.no_tables() {
                    look::says(ui, Tone::Warn, format!("This file has no tables: {why}."));
                }
            }
        }
        self.origin(ui, c, as_found);
    }

    fn origin(&self, ui: &mut Ui, c: &Catalog, as_found: bool) {
        let kind = match c.kind {
            Kind::Geometry => "a geometry file",
            Kind::Prepared => "a prepared plan",
            Kind::Results => "a file with results",
        };
        let area = self.shown.as_ref().and_then(|s| match &s.place {
            Place::Cell(area, _) | Place::Face(area, _) => c.area(area).ok()?.computed.as_ref(),
            _ => None,
        });
        let unknown = "not recorded";
        let made = area.or(c.computed.as_ref()).map_or(unknown, String::as_str);
        let version = c.version.as_ref().map_or(unknown.into(), |version| {
            format!("{version}, which is no proof of what made them")
        });
        if as_found {
            ui.small(format!(
                "As found: {kind}. Tables made: {made}. Version in the file: {version}."
            ));
        }
        if c.unassigned > 0 {
            let n = c.unassigned;
            ui.small(format!("Tables that belong to no cross section: {n}"));
        }
        if !c.not_shown.is_empty() {
            let names = c.not_shown.join(", ");
            ui.small(format!("{names} aren't available in this version."));
        }
    }
}

/// A number as it fits on the screen. The exact one is there on hovering.
fn number(ui: &mut Ui, before: &str, value: Number, unit: &str) -> egui::Response {
    let exact = value.to_string();
    let short = value.short();
    let label = ui.label(format!("{before}{short} {unit}").trim_end());
    if short == exact {
        return label;
    }
    label.on_hover_text(exact)
}

impl Shown {
    /// What stays in view above the numbers. Returns whether the map is to show the place.
    fn head(&self, ui: &mut Ui, fresh: bool) -> bool {
        let mut zoom = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong(self.place.to_string());
            zoom = self.mark.is_some() && ui.button("Zoom to it").clicked();
            if let Some(Ok(table)) = &self.table {
                let copy = ui.add_enabled(fresh, egui::Button::new("Copy"));
                let copy = copy.on_hover_text("With all digits, for a spreadsheet");
                let copy = copy.on_disabled_hover_text("Read the file again first");
                if copy.clicked() {
                    ui.ctx().copy_text(table.copy());
                }
            }
        });
        if matches!(self.table, Some(Ok(_))) && self.mark.is_none() {
            look::says(ui, Tone::Warn, "The map doesn't show this place.");
        }
        zoom
    }

    fn show(&self, ui: &mut Ui, catalog: &Catalog, column: &mut String) {
        let table = match &self.table {
            None => return,
            Some(Ok(table)) => table,
            Some(Err(why)) => {
                ui.label(why);
                return;
            }
        };
        for single in &table.singles {
            let name = format!("{}: ", single.column.name);
            let unit = &single.column.unit;
            // Words that say why there is no unit.
            let said = unit.contains(' ').then(|| format!("({unit})"));
            number(ui, &name, single.value, said.as_ref().unwrap_or(unit));
        }
        for name in &table.not_recorded {
            ui.label(format!("{name}: not recorded"));
        }
        self.friction(ui, catalog);
        match &table.curve {
            Ok(curve) => show_curve(ui, curve, table.note, column),
            Err(why) => {
                ui.label(format!("No table: {why}."));
            }
        }
        self.settings(ui, catalog);
    }

    /// What changes the meaning of a cross section's numbers.
    fn friction(&self, ui: &mut Ui, catalog: &Catalog) {
        let Place::Section(river, reach, station) = &self.place else {
            return;
        };
        let same =
            |x: &&tables::CrossSection| (&x.river, &x.reach, &x.station) == (river, reach, station);
        if let Some(x) = catalog.sections.iter().find(same) {
            let friction = x.friction.as_deref().unwrap_or("not recorded");
            ui.small(format!("Kind of friction: {friction}"));
            for (name, _) in &x.changes {
                ui.small(match name.as_str() {
                    "Flow Roughness" => "Roughness changes with the flow",
                    _ => "Roughness changes with the season",
                });
            }
        }
    }

    /// What the tables of the whole 2D area were made with.
    fn settings(&self, ui: &mut Ui, catalog: &Catalog) {
        let (Place::Cell(area, _) | Place::Face(area, _)) = &self.place else {
            return;
        };
        let settings = catalog.area(area).map_or(&[][..], |a| &a.settings);
        if settings.is_empty() {
            return;
        }
        ui.collapsing("Settings of the 2D area", |ui| {
            for (name, value) in settings {
                let name = match name.as_str() {
                    "Composite LC" => "One roughness for the whole cell",
                    "Multiple Face Mann n" => "Roughness changes along a face",
                    other => other,
                };
                ui.small(format!("{name}: {value}"));
            }
        });
    }
}

fn curve_column(ui: &mut Ui, column: &mut String, names: &[&str]) -> usize {
    let mut shown = names
        .iter()
        .position(|&name| name == column.as_str())
        .unwrap_or(0);
    if names.len() > 1 {
        ui.horizontal(|ui| {
            let label = ui.label("Curve of");
            let list = ComboBox::from_id_salt("curve of")
                .selected_text(names[shown])
                .truncate();
            list.show_ui(ui, |ui| {
                for (i, &name) in names.iter().enumerate() {
                    if look::choose(ui, &mut shown, i, name).clicked() {
                        *column = name.into();
                    }
                }
            })
            .response
            .labelled_by(label.id);
        });
    }
    shown
}

fn show_curve(ui: &mut Ui, curve: &Curve, note: Option<&str>, column: &mut String) {
    let mut others = (0..curve.columns.len()).filter(|&i| i != curve.elevation);
    let names: Vec<_> = others
        .clone()
        .map(|i| curve.columns[i].name.as_str())
        .collect();
    let index = curve_column(ui, column, &names);
    let Some(shown) = others.nth(index) else {
        return;
    };
    draw(ui, curve, shown, None);
    if let Some(note) = note {
        ui.small(format!("{note}."));
    }
    rows(ui, curve);
}

/// The water surface upwards and the quantity to the right, with straight lines between the rows.
fn draw(ui: &mut Ui, curve: &Curve, column: usize, second: Option<(&Curve, usize)>) {
    let colors = [ui.visuals().hyperlink_color, ui.visuals().text_color()];
    let line_segment = |p: &egui::Painter, i: usize, ends| {
        let stroke = Stroke::new(1.5, colors[i]);
        if i == 0 {
            p.line_segment(ends, stroke);
        } else {
            p.extend(egui::Shape::dashed_line(&ends, stroke, 5., 4.));
        }
    };
    if second.is_some() {
        ui.horizontal(|ui| {
            for i in 0..2 {
                let (_, key) = ui.allocate_space(vec2(32., 12.));
                line_segment(ui.painter(), i, [key.left_center(), key.right_center()]);
                ui.small(ras_gui_core::validate::words::side(i));
            }
        });
    }
    let height = if second.is_some() { 122. } else { 150. };
    let (all, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let curves = || std::iter::once((curve, column)).chain(second);
    let (up, right) = (&curve.columns[curve.elevation], &curve.columns[column]);
    response.widget_info(|| {
        let n = curve.values.len() / curve.columns.len();
        let label = format!("{} by {}, {n} rows", right.name, up.name);
        egui::WidgetInfo::labeled(egui::Role::GraphicsDocument, true, label)
    });
    if !ui.is_rect_visible(all) {
        return;
    }
    let ends = |up: bool| {
        let numbers = || {
            curves()
                .flat_map(|(c, i)| {
                    c.values
                        .chunks(c.columns.len())
                        .map(move |r| r[if up { c.elevation } else { i }])
                })
                .filter(|v| v.value().is_finite())
        };
        let order = |a: &Number, b: &Number| a.value().total_cmp(&b.value());
        numbers().min_by(order).zip(numbers().max_by(order))
    };
    let Some(((low, high), (least, most))) = ends(true).zip(ends(false)) else {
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
    for (i, (curve, column)) in curves().enumerate() {
        let points = curve.values.chunks(curve.columns.len()).map(|row| {
            let x = along(row[column], least, most);
            let y = along(row[curve.elevation], low, high);
            let known = row[column].value().is_finite();
            known.then(|| plot.lerp_inside(vec2(x, 1.0 - y)))
        });
        let points: Vec<_> = points.collect();
        let color = colors[i];
        for ends in points.windows(2) {
            if let [Some(a), Some(b)] = ends {
                line_segment(&painter, i, [*a, *b]);
            }
        }
        for point in points.into_iter().flatten() {
            if i == 0 {
                painter.circle_filled(point, 2., color);
            } else {
                painter.circle_stroke(point, 3., Stroke::new(1., color));
            }
        }
    }
}

/// The width of a column of the table, in points.
const WIDTH: f32 = 84.0;

/// Says to a screen reader what a text in the table is. It doesn't see what stands above it.
fn says(text: &egui::Response, role: Role, name: String) {
    text.ctx.accesskit_node_builder(text.id, |node| {
        node.set_role(role);
        node.set_label(name);
        node.clear_value();
    });
}

fn rows(ui: &mut Ui, curve: &Curve) {
    use egui::{Align, Layout};
    let table = UiBuilder::new()
        // It keeps the keyboard when another place is shown.
        .scope_id(egui::Id::unique("rows of a geometry table"))
        .sense(Sense::focusable_noninteractive())
        .accessibility_role(Role::Table)
        .accessibility_label("Table");
    let table = ui.scope_builder(table, |ui| {
        let mut right = 0.0;
        if ui.response().has_focus() {
            let keys = egui::EventFilter {
                horizontal_arrows: true,
                ..Default::default()
            };
            let id = ui.unique_id();
            ui.memory_mut(|m| m.set_focus_lock_filter(id, keys));
            let pressed = |key| ui.input(|i| i32::from(i.key_pressed(key)) as f32);
            right = pressed(egui::Key::ArrowRight) - pressed(egui::Key::ArrowLeft);
        }
        ScrollArea::horizontal().id_salt("table").show(ui, |ui| {
            if right != 0.0 {
                let none = egui::style::ScrollAnimation::none();
                ui.scroll_with_delta_animation(vec2(-right * WIDTH, 0.0), none);
            }
            let heads = Layout::left_to_right(Align::Min);
            let heads = UiBuilder::new().layout(heads).accessibility_role(Role::Row);
            ui.scope_builder(heads, |ui| {
                for column in &curve.columns {
                    let right = Layout::top_down(Align::Max);
                    ui.allocate_ui_with_layout(vec2(WIDTH, 0.0), right, |ui| {
                        let name = RichText::new(column.heading()).small().strong();
                        let head = ui.add(egui::Label::new(name).wrap());
                        says(&head, Role::ColumnHeader, column.heading());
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
                let line = UiBuilder::new().max_rect(line).layout(left);
                let mut line = ui.new_child(line.accessibility_role(Role::Row));
                for (value, column) in row.iter().zip(&curve.columns) {
                    let right = Layout::right_to_left(Align::Center);
                    line.allocate_ui_with_layout(vec2(WIDTH, height), right, |ui| {
                        let text = number(ui, "", *value, "");
                        says(&text, Role::Cell, format!("{}: {value}", column.heading()));
                    });
                }
            }
        });
    });
    let table = table.response;
    if table.has_focus() {
        let line = ui.visuals().selection.stroke;
        let painter = ui.painter();
        painter.rect_stroke(table.rect, 2.0, line, egui::StrokeKind::Inside);
    }
    if table.gained_focus() {
        table.scroll_to_me(None);
    }
}

//! Two files in Geometry tables. A new choice drops both the receiver and the right to keep counting.
use super::*;
use egui::{Align, Label, Layout, TextStyle};
use ras_gui_core::table_compare::{self as tc, Beside, Comparison, Limits, Row};
use ras_gui_core::validate::{
    Kind, State, Tolerance, Word,
    words::{change, decimal, side, size},
};
use std::sync::atomic::AtomicBool;

#[derive(Clone)]
pub(crate) enum Book {
    One(Arc<Catalog>),
    Two(Arc<Comparison>, Arc<BTreeSet<Place>>),
}

impl std::ops::Deref for Book {
    type Target = Catalog;
    fn deref(&self) -> &Catalog {
        match self {
            Self::One(c) => c,
            Self::Two(c, _) => &c.files[0],
        }
    }
}

impl Book {
    pub(super) fn pair(&self) -> Option<&Comparison> {
        let Self::Two(c, _) = self else { return None };
        Some(c)
    }

    pub(super) fn check(&self) -> Result<(), Refusal> {
        let Some(c) = self.pair() else {
            return Catalog::check(self);
        };
        for (i, file) in c.files.iter().enumerate() {
            file.check().map_err(|e| {
                let why = e.to_string();
                let why = why.trim_start_matches("Out of date: ");
                Refusal::Place(format!("Out of date · {}: {why}", side(i)))
            })?;
        }
        Ok(())
    }

    pub(super) fn source(&self, p: &Place) -> &Catalog {
        self.pair().map_or(&**self, |c| &c.files[source(c, p).0])
    }
}

#[derive(Default)]
pub(super) struct Progress(Arc<AtomicBool>, Arc<AtomicUsize>);

impl Drop for Progress {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Default, Clone)]
pub(super) struct View {
    pub second: Option<PathBuf>,
    pub editing: bool,
    pub recount: bool,
    limits: Option<Limits>,
    draft: Option<Limits>,
    // No count yet, or the last pair's units (possibly unknown).
    unit: Option<Option<&'static str>>,
    pub note: &'static str,
    // Nine amounts or percentages, then the six minima.
    fields: [look::LimitField; 15],
}

impl App {
    pub(crate) fn stop_tables(&mut self) {
        if let Some(t) = &mut self.tables
            && t.counting.take().is_some()
        {
            t.job = None;
            t.wrong = Some(Refusal::Place("Comparison stopped".into()));
            turns::TABLES.look_again();
        }
    }

    pub(crate) fn second_file(&mut self, path: PathBuf, ctx: &egui::Context) {
        if let Some(t) = &mut self.tables {
            if t.file.as_ref().is_some_and(|p| tree::same(p, &path)) {
                t.view.note = "That is already the first file.";
                return;
            }
            t.view.second = Some(path);
            t.new_files();
            let ask = t.asked.clone();
            self.ask_tables(ask, ctx);
        }
    }
}

impl Tables {
    pub(crate) fn progress(&self) -> Option<String> {
        let percent = self.counting.as_ref()?.1.load(Ordering::Relaxed);
        Some(format!("Comparing tables  {percent}%"))
    }

    pub(super) fn new_files(&mut self) {
        self.catalog = None;
        self.view = View {
            second: self.view.second.take(),
            ..Default::default()
        };
    }

    pub(super) fn start_count(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<impl FnOnce(&Path) -> Result<Book, Refusal> + use<>> {
        let second = self.view.second.clone()?;
        let (unit, limits) = (self.view.unit, self.view.limits);
        if std::mem::take(&mut self.view.recount) {
            // The list is no longer current. The open place already has both tables.
            self.catalog = None;
            if let Some(a) = &mut self.answer
                && let Some(c) = a.catalog.pair()
                && let Some(s) = &mut a.shown
                && let Some(Ok(b)) = &mut s.beside
            {
                match c.count(&s.place, &b.tables, limits.unwrap_or(c.limits)) {
                    Ok(columns) => b.columns = columns,
                    Err(why) => s.beside = Some(Err(why.to_string())),
                }
            }
        } else if self.catalog.is_some() {
            return None;
        }
        let prog = self.counting.insert(Progress::default());
        let (cancel, percent, ctx) = (prog.0.clone(), prog.1.clone(), ctx.clone());
        #[cfg(test)]
        let in_count = std::cell::Cell::new(self.in_count.take());
        let previous = self.answer.as_ref().map(|a| a.catalog.clone());
        Some(move |file: &Path| {
            previous.as_ref().map(Book::check).transpose()?;
            let current = |u| limits.filter(|_| unit == Some(u));
            let found = tc::compare_by(file, &second, current, &cancel, &|p| {
                #[cfg(test)]
                crate::tables_tests::pause(&in_count, p, &cancel);
                percent.store((100. * p) as usize, Ordering::Relaxed);
                ctx.request_repaint();
            })
            .map_err(|e| Refusal::Place(e.reason.trim_end_matches('.').into()))?;
            let c = found.ok_or_else(given_up)?;
            // An empty Find gives every named place, without enumerating cells or faces.
            let names = c.files[0].find("").into_iter().collect();
            Ok(Book::Two(Arc::new(c), Arc::new(names)))
        })
    }
}

impl View {
    pub fn head(&mut self, ui: &mut Ui, a: &Answer, ask: &mut Option<Ask>, fresh: bool) -> bool {
        let Some(c) = a.catalog.pair() else {
            return a.shown.as_ref().is_some_and(|s| s.head(ui, fresh));
        };
        if self.unit.replace(c.unit).is_some_and(|u| u != c.unit) {
            self.note = "Units changed. Using the usual tolerances.";
            self.limits = None;
            self.draft = None;
            self.fields = Default::default();
        }
        look::dense(ui);
        ui.spacing_mut().item_spacing.y = 2.;
        let mut zoom = false;
        let shown = a.shown.as_ref();
        if let Some(s) = shown {
            let name = s.place.to_string();
            let r = ui.add(egui::Label::new(RichText::new(&name).strong()).truncate());
            look::read_as(&r, &name);
            r.on_hover_text(name);
        }
        ui.horizontal_wrapped(|ui| {
            if !matches!(a.asked, Ask::File) && ui.button("All differences").clicked() {
                *ask = Some(Ask::File);
            }
            zoom = shown.is_some_and(|s| s.mark.is_some()) && ui.button("Zoom to it").clicked();
            if ui.button("Tolerances").clicked() {
                self.editing = !self.editing;
            }
            if shown.is_none_or(|s| s.beside.is_some())
                && ui.add_enabled(fresh, egui::Button::new("Copy")).clicked()
            {
                ui.ctx().copy_text(copy(c, shown));
            }
        });
        zoom
    }

    pub(super) fn show(
        &mut self,
        app: &App,
        ui: &mut Ui,
        c: &Comparison,
        a: &Answer,
        column: &mut String,
        ask: &mut Option<Ask>,
    ) {
        for (i, file) in c.files.iter().enumerate() {
            let made = app.made_tables(&file.path);
            let origin = made.map(steps::origin).unwrap_or_else(|| "As found".into());
            let text = format!("{} · {origin} · {}", side(i), tree::file_name(&file.path));
            egui::CollapsingHeader::new(&text)
                .id_salt(i)
                .wrap_mode(egui::TextWrapMode::Truncate)
                .show(ui, |ui| {
                    if let Some(f) = made {
                        ui.small(steps::provenance(f));
                    } else {
                        ui.small("Input changes by date only, where recorded.");
                    }
                    a.origin(ui, file, made.is_none());
                    if let Some(s) = &a.shown {
                        s.friction(ui, file);
                        s.settings(ui, file);
                    }
                })
                .header_response
                .on_hover_text(format!("{text}\n{}", file.path.display()));
        }
        ui.small("Second minus first");
        if self.editing {
            self.edit(ui, c, &a.asked, ask);
        }
        if a.shown.is_none() && self.limits.is_some_and(|l| l != c.limits) {
            ui.small("The list still uses the previous tolerances.");
        }
        match (&a.places, &a.shown) {
            (_, Some(s)) => {
                if s.mark.is_none() {
                    ui.small("The map doesn't show this place.");
                }
                match &s.beside {
                    Some(Ok(b)) => place(ui, b, column, c.unit),
                    Some(Err(why)) => {
                        ui.label(format!("Not compared: {}.", why.trim_end_matches('.')));
                        let (i, name) = source(c, &s.place);
                        ui.strong(name);
                        s.show(ui, &c.files[i], column);
                    }
                    None => s.show(ui, &a.catalog, column),
                }
            }
            (Err(why), _) => {
                ui.label(why);
            }
            (Ok(many), _) if !many.is_empty() => choose(ui, many, ask),
            _ => list(ui, c, column, ask),
        }
    }

    fn edit(&mut self, ui: &mut Ui, c: &Comparison, current: &Ask, ask: &mut Option<Ask>) {
        let active = self.limits.unwrap_or(c.limits);
        let l = self.draft.get_or_insert(active);
        let mut done = false;
        if let Some(unit) = c.unit
            && ui.button("Usual tolerances").clicked()
        {
            *l = Limits::of(unit);
            self.fields = Default::default();
            done = true;
        }
        let rows = [
            ("Elevation", "ft", "m", &mut l.elevation),
            ("Roughness", "", "", &mut l.roughness),
            ("Alpha and Beta", "", "", &mut l.coefficient),
            ("Area", "ft²", "m²", &mut l.area),
            ("Length", "ft", "m", &mut l.length),
            ("Cell volume", "ft³", "m³", &mut l.cell_volume),
            ("Storage volume", "acre-feet", "m³", &mut l.storage_volume),
            ("Storage area", "acres", "m²", &mut l.storage_area),
            ("Conveyance", "ft³/s", "m³/s", &mut l.conveyance),
        ];
        ui.small("Percent of the larger absolute value, with a minimum.");
        for (i, (name, feet, metres, t)) in rows.into_iter().enumerate() {
            let unit = match c.unit {
                Some("m") => metres,
                None if !feet.is_empty() => "unit unknown",
                _ => feet,
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                let width = ui.available_width();
                let name_width = if width < 282. { width } else { width - 152. };
                ui.allocate_ui(vec2(name_width, 20.), |ui| {
                    ui.set_width(name_width);
                    ui.label(format!("{name} {unit}"));
                });
                let mut field = |ui: &mut Ui, j: usize, label, x, p| {
                    ui.spacing_mut().text_edit_width = if p { 36. } else { 50. };
                    done |= self.fields[j].show(ui, label, x, p)
                };
                match t {
                    Tolerance::Fixed(x) => field(ui, i, format!("{name} {unit}"), x, false),
                    Tolerance::OfLargest { share, least } => {
                        field(ui, i, format!("{name} (%)"), share, true);
                        ui.small("% at least");
                        field(ui, i + 6, format!("Minimum {name} {unit}"), least, false);
                    }
                }
            });
        }
        if self.fields.iter().any(|f| f.invalid) {
            ui.label("Use a point, such as 0.05. Enter a finite, nonnegative number.");
        } else if *l != active && (done || ui.button("Count again").clicked()) {
            self.note = "";
            self.limits = Some(*l);
            self.recount = true;
            *ask = Some(current.clone());
        }
        ui.separator();
    }
}

fn tolerance(r: &Row) -> String {
    let unit = &r.unit;
    match r.tolerance {
        Some(Tolerance::Fixed(x)) => format!("{} {unit}", decimal(x)),
        Some(Tolerance::OfLargest { share, least }) => {
            let percent = size(share * 100.);
            format!("{percent} %, at least {} {unit}", decimal(least))
        }
        None => String::new(),
    }
}

fn only(group: &[Row]) -> [BTreeSet<&ras_gui_core::validate::Place>; 2] {
    [0, 1].map(|i| group.iter().flat_map(|r| &r.left_out[i]).collect())
}

fn list(ui: &mut Ui, c: &Comparison, column: &mut String, ask: &mut Option<Ask>) {
    let count = |word| c.rows.iter().filter(|r| r.word == word).count();
    let n = count(Word::Differs);
    let verb = if n == 1 { "differs" } else { "differ" };
    let mut totals = vec![format!("{n} {verb}")];
    for word in [Word::WithinTolerance, Word::Identical, Word::NotCompared] {
        let n = count(word);
        if n > 0 {
            totals.push(format!("{n} {}", word.to_string().to_lowercase()));
        }
    }
    ui.small(totals.join(" · "));
    if c.limits != Limits::of(c.unit.unwrap_or("ft")) {
        ui.strong("Tolerances changed");
    }
    for group in c.rows.chunk_by(|a, b| a.kind == b.kind) {
        let kind = &group[0].kind;
        let mut title = kind.to_string();
        title[..1].make_ascii_uppercase();
        ui.separator();
        ui.add(egui::Label::new(look::header(ui, &title)).truncate())
            .on_hover_text(title);
        for r in group.iter().filter(|r| r.word != Word::NotCompared) {
            let height = if r.word == Word::Identical { 20. } else { 37. };
            let size = vec2(ui.available_width(), height);
            let hit = ui.add_sized(size, egui::Button::selectable(false, ""));
            let largest = r.numbers.largest.as_ref();
            let at = r.place().or_else(|| tc::on_map(kind, &largest?.place));
            let title = format!("{} · {}", r.column, r.word);
            let hit = hit.on_hover_cursor(egui::CursorIcon::PointingHand);
            if let Some(p) = at.as_ref().filter(|_| hit.clicked()) {
                column.clone_from(&r.column);
                *ask = Some(Ask::Place((p.clone(), None)));
            }
            if hit.gained_focus() {
                hit.scroll_to_me(None);
            }
            // Reserve the row's child id even when it needs no paint.
            if !ui.is_rect_visible(hit.rect) {
                hit.accessible_name(title);
                ui.skip_ahead_auto_ids(1);
                continue;
            }
            let inner = hit.rect.shrink2(vec2(4., 1.));
            let mut lines = ui.new_child(UiBuilder::new().max_rect(inner));
            let differs = r.word == Word::Differs;
            let word = if differs {
                look::header(ui, "! Differs")
            } else {
                RichText::new(r.word.to_string())
            };
            let mut line = |left: &str, right: RichText| {
                let layout = Layout::right_to_left(Align::Center);
                lines.allocate_ui_with_layout(vec2(inner.width(), 15.), layout, |ui| {
                    ui.label(right);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(Label::new(left).truncate());
                    });
                });
            };
            line(&r.column, word);
            let mut text = String::new();
            if r.word != Word::Identical {
                let p = r.places;
                let all = p.identical + p.within + p.differs + p.not_compared;
                let count = if differs {
                    format!("{} of {all} places differ", p.differs)
                } else {
                    format!("{} of {all} within", p.within)
                };
                let place = match &at {
                    Some(Place::Face(_, i)) => format!("Face {i}"),
                    Some(Place::Cell(_, i)) => format!("Cell {i}"),
                    Some(Place::Storage(name)) => name.clone(),
                    Some(Place::Section(r, h, s)) => format!("{s}, {h}, {r}"),
                    None => String::new(),
                };
                text = if let Some(l) = largest
                    && tc::on_map(kind, &l.place) == at
                {
                    let delta = change(l.difference, l.tolerance);
                    format!("{delta} {}  ·  {place}", r.unit)
                } else {
                    place
                };
                line(&text, RichText::new(&count).weak());
                text += &format!("  {count}");
            }
            let hit = hit.accessible_name(format!("{title}  {text}"));
            hit.on_hover_ui(|ui| {
                ui.strong(title);
                ui.label(text);
                for (key, value) in stats(r).into_iter().skip(4) {
                    if !value.is_empty()
                        && (value != "0" || matches!(key, "First" | "Second" | "Elevation"))
                    {
                        ui.small(format!("{key}  {value}"));
                    }
                }
            });
        }
        let skipped = group.iter().filter(|r| r.word == Word::NotCompared);
        let mut skipped: Vec<_> = skipped.collect();
        skipped.sort_by_key(|r| &r.reason);
        for same in skipped.chunk_by(|a, b| a.reason == b.reason) {
            let names = same.iter().map(|r| r.column.as_str()).collect::<Vec<_>>();
            ui.small(format!("Not compared: {}.", names.join(", ")));
            if let Some(reason) = &same[0].reason {
                ui.small(reason);
            }
        }
        for (i, only) in only(group).iter().enumerate() {
            if let Some(p) = only.first() {
                let name = format!("{} only ({}) · {p}", side(i), only.len());
                let hit = ui.button(name).on_hover_ui(|ui| {
                    for p in only.iter().take(20) {
                        ui.label(p.to_string());
                    }
                    if only.len() > 20 {
                        ui.small(format!("and {} more", only.len() - 20));
                    }
                });
                if hit.gained_focus() {
                    hit.scroll_to_me(None);
                }
                if hit.clicked()
                    && let Some(p) = tc::on_map(kind, p)
                {
                    *ask = Some(Ask::Place((p, None)));
                }
            }
        }
    }
    if !c.not_in_model.is_empty() {
        ui.small(format!("Not in this model: {}", c.not_in_model.join(", ")));
    }
}

fn stats(r: &Row) -> Vec<(&'static str, String)> {
    let (p, n) = (r.places, &r.numbers);
    let l = n.largest.as_ref();
    let num = |x: Option<f64>| x.map(|v| v.to_string()).unwrap_or_default();
    let [first, second] = r.first_missing.each_ref().map(|m| {
        m.as_ref()
            .map_or(String::new(), |(p, w)| format!("{p}: {w}"))
    });
    let place = l.and_then(|v| tc::on_map(&r.kind, &v.place));
    vec![
        ("Where", r.kind.to_string()),
        ("Column", r.column.clone()),
        ("Result", r.word.to_string()),
        ("Unit", r.unit.clone()),
        ("Largest difference", num(l.map(|v| v.difference))),
        ("Place", place.map_or(String::new(), |p| p.to_string())),
        ("Elevation", num(r.elevation)),
        ("First", num(l.map(|v| v.values[0]))),
        ("Second", num(l.map(|v| v.values[1]))),
        ("Tolerance here", num(l.map(|v| v.tolerance))),
        ("Tolerance", tolerance(r)),
        ("Identical", p.identical.to_string()),
        ("Within the tolerance", p.within.to_string()),
        ("Differs", p.differs.to_string()),
        ("Not compared", p.not_compared.to_string()),
        ("Between rows", r.between_rows.to_string()),
        ("Different row counts", r.other_row_count.to_string()),
        ("Rows outside First", r.rows_outside[0].to_string()),
        ("Rows outside Second", r.rows_outside[1].to_string()),
        ("Tables missing First", r.tables_missing[0].to_string()),
        ("Tables missing Second", r.tables_missing[1].to_string()),
        ("First only", r.left_out[0].len().to_string()),
        ("Second only", r.left_out[1].len().to_string()),
        ("Values", n.values.to_string()),
        ("Places", n.places.to_string()),
        ("Equal", n.equal.to_string()),
        ("Inside", n.inside.to_string()),
        ("Outside", n.outside.to_string()),
        ("Missing First", n.missing[0].to_string()),
        ("Missing Second", n.missing[1].to_string()),
        ("Missing both", n.missing_in_both.to_string()),
        ("Mean", num(n.mean)),
        ("99%", num(n.size_99)),
        ("Reason", r.reason.clone().unwrap_or_default()),
        ("Missing from First", first),
        ("Missing from Second", second),
    ]
}

fn copy(c: &Comparison, s: Option<&Shown>) -> String {
    let mut out = String::from("Difference\tSecond minus first");
    for (i, f) in c.files.iter().enumerate() {
        out += &format!("\n{}\t{}", side(i), spreadsheet(tree::file_name(&f.path)));
    }
    let Some(s) = s else {
        for (i, r) in c.rows.iter().enumerate() {
            let (names, values): (Vec<_>, Vec<_>) = stats(r).into_iter().unzip();
            let cells = values.into_iter().map(|s| match s.parse::<f64>() {
                Ok(_) => s,
                Err(_) => spreadsheet(s),
            });
            if i == 0 {
                out += &format!("\n{}", names.join("\t"));
            }
            out += &format!("\n{}", cells.collect::<Vec<_>>().join("\t"));
        }
        for group in c.rows.chunk_by(|a, b| a.kind == b.kind) {
            for (i, names) in only(group).into_iter().enumerate() {
                let kind = spreadsheet(&group[0].kind);
                for name in names {
                    out += &format!("\n{} only\t{kind}\t{}", side(i), spreadsheet(name));
                }
            }
        }
        return out;
    };
    out += &format!("\nPlace\t{}", spreadsheet(&s.place));
    if let Some(Ok(b)) = &s.beside {
        for col in &b.columns {
            let r = &col.row;
            let (name, unit) = (spreadsheet(&r.column), spreadsheet(&r.unit));
            out += &format!("\n{name}\t{unit}\t{}", r.word);
            if col.values.is_empty() {
                let missing = r.first_missing.iter().flatten().map(|(_, w)| w);
                for why in r.reason.iter().chain(missing) {
                    out += &format!("\t{}", spreadsheet(why));
                }
                continue;
            }
            if r.between_rows > 0 {
                out += "\tBetween rows";
            }
            out += "\nElevation\tFirst\tSecond\tDifference";
            for (i, &([a, d], _)) in col.values.iter().enumerate() {
                let z = level(b, r, i).map(|z| z.to_string()).unwrap_or_default();
                out += &format!("\n{z}\t{a}\t{d}\t{}", d - a);
            }
        }
        for (i, t) in b.tables.iter().enumerate() {
            if let Ok(t) = t {
                out += &format!("\n{} as stored\n{}", side(i), t.copy());
            }
        }
    } else {
        if let Some(Err(why)) = &s.beside {
            out += &format!("\nNot compared\t{}", spreadsheet(why));
        }
        if let Some(Ok(t)) = &s.table {
            out += &format!("\n{}\n{}", source(c, &s.place).1, t.copy());
        }
    }
    out
}

// A short table says nothing about whether the mesh has a cell or face.
fn source(c: &Comparison, p: &Place) -> (usize, &'static str) {
    let (kind, at) = tc::as_counted(p);
    let mut rows = c.rows.iter().filter(|r| r.kind == kind);
    let only = match &kind {
        Kind::Cells(area) | Kind::Faces(area) => {
            let [a, b] = c.files.each_ref().map(|f| f.area(area).is_ok());
            (a != b).then_some(usize::from(b))
        }
        _ => rows.find_map(|r| r.left_out.iter().position(|v| v.contains(&at))),
    };
    match only {
        Some(0) => (0, "First only"),
        Some(1) => (1, "Second only"),
        _ => (0, "First"),
    }
}

fn level(b: &Beside, r: &Row, i: usize) -> Option<f64> {
    r.elevation?;
    Some(b.rows.as_ref()?.points.get(i)?.elevation)
}

fn place(ui: &mut Ui, b: &Beside, column: &mut String, unit: Option<&str>) {
    let curves = b
        .tables
        .each_ref()
        .map(|t| t.as_ref().ok()?.curve.as_ref().ok());
    let mut header = true;
    let mut options = Vec::new();
    for col in &b.columns {
        let r = &col.row;
        let at = curves.map(|c| c?.columns.iter().position(|x| x.name == r.column));
        if let [Some(i), Some(j)] = at
            && r.tolerance.is_some()
        {
            options.push((col, i, j));
            continue;
        }
        if let Some(&(v, state)) = col.values.first() {
            if std::mem::take(&mut header) {
                cells(ui, ["", "First", "Second", "Difference"], false);
            }
            values(ui, None, v, state, r);
        } else if let Some(why) = &r.reason {
            ui.small(format!("{} · {why}", r.column));
        } else {
            for (i, t) in b.tables.iter().enumerate() {
                let mut singles = t.iter().flat_map(|t| &t.singles);
                if let Some(s) = singles.find(|s| s.column.name == r.column) {
                    let name = format!("{} only · {}: ", side(i), r.column);
                    number(ui, &name, s.value, &s.column.unit);
                }
            }
        }
    }
    if let [Some(a), Some(d)] = curves
        && !options.is_empty()
    {
        let names: Vec<_> = options.iter().map(|o| o.0.row.column.as_str()).collect();
        let (col, i, j) = options[curve_column(ui, column, &names)];
        let r = &col.row;
        if options.len() == 1 {
            ui.label(look::header(ui, &r.column));
        }
        ui.small(format!("{} · tolerance {}", r.word, tolerance(r)));
        draw(ui, a, i, Some((d, j)));
        if r.between_rows > 0 {
            ui.small(format!(
                "Between rows · rows outside: {} / {}",
                r.rows_outside[0], r.rows_outside[1]
            ));
        }
        if let Some(why) = &r.reason {
            ui.small(why);
        }
        let mut heading = format!("{} {}", r.column, r.unit);
        if r.numbers.outside > 0 {
            heading += " · ! Outside tolerance";
        }
        ui.small(heading);
        let z = unit.map_or_else(|| "Elev.".into(), |u| format!("Elev. ({u})"));
        cells(ui, [&z, "First", "Second", "Difference"], true);
        let step = ui.text_style_height(&egui::TextStyle::Small) + ui.spacing().item_spacing.y;
        let first =
            (((ui.clip_rect().top() - ui.cursor().top()) / step) as usize).min(col.values.len());
        let end = (first + (ui.clip_rect().height() / step) as usize + 2).min(col.values.len());
        ui.add_space(first as f32 * step);
        for k in first..end {
            let (v, state) = col.values[k];
            values(ui, level(b, r, k), v, state, r);
        }
        ui.add_space((col.values.len() - end) as f32 * step);
        if let Some(note) = b.tables[0].as_ref().ok().and_then(|t| t.note) {
            ui.small(note);
        }
    } else {
        for (i, t) in b.tables.iter().enumerate() {
            if let Err(why) = t.as_ref().and_then(|t| t.curve.as_ref()) {
                ui.small(format!("{} · {why}", side(i)));
            }
        }
        for (i, t) in b.tables.iter().enumerate() {
            if let Ok(t) = t
                && let Ok(curve) = &t.curve
            {
                ui.strong(side(i));
                let mut rows = curve.values.chunks_exact(curve.columns.len());
                if let Some(low) = rows.next() {
                    let (z, unit) = (curve.elevation, unit.unwrap_or_default());
                    let high = rows.next_back().unwrap_or(low);
                    number(ui, "Lowest elevation: ", low[z], unit);
                    number(ui, "Highest elevation: ", high[z], unit);
                }
                ui.push_id(i, |ui| show_curve(ui, curve, t.note, column));
            }
        }
    }
}

fn values(ui: &mut Ui, z: Option<f64>, [a, b]: [f64; 2], state: State, r: &Row) {
    let t = r.tolerance.map_or(0., |t| t.at([a, b]));
    let diff = change(b - a, t);
    let diff = diff.strip_suffix(".000").unwrap_or(&diff);
    let marked = match state {
        State::Higher | State::Lower => format!("! {diff}"),
        State::Inside => diff.into(),
        _ => "Missing".into(),
    };
    let number = |x| Number::Double(x).short();
    let name = match z {
        Some(z) => number(z),
        None if r.unit.is_empty() => r.column.clone(),
        None => format!("{} ({})", r.column, r.unit),
    };
    let row = cells(ui, [&name, &number(a), &number(b), &marked], z.is_some());
    let result = format!("{} · tolerance {}", r.word, tolerance(r));
    row.on_hover_text(format!("{result}\nFirst {a} · Second {b}"));
}

fn cells(ui: &mut Ui, values: [&str; 4], curve: bool) -> egui::Response {
    let width = ui.available_width();
    let narrow = !curve && width < 275.;
    if narrow && !values[0].is_empty() {
        ui.label(values[0]);
    }
    let name_width = if narrow { 0. } else { 107. };
    let first = if curve { width * 0.23 } else { name_width };
    let height = ui.text_style_height(&TextStyle::Small);
    let row = ui.allocate_response(vec2(width, height), Sense::hover());
    let mut rect = row.rect;
    for (i, text) in values.into_iter().enumerate().skip(usize::from(narrow)) {
        let left = i == 0 && !curve;
        let align = if left { Align::Min } else { Align::Max };
        let number = (width - first - 8.) / 3.;
        rect.set_width([first, number, number, number + 8.][i]);
        let layout = Layout::top_down(align);
        let cell = UiBuilder::new().max_rect(rect).layout(layout);
        let label = ui.new_child(cell).add(Label::new(text).truncate());
        look::read_as(&label, text);
        rect.min.x = rect.max.x;
    }
    row
}

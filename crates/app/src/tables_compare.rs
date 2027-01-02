//! Two files in Geometry tables. A new choice drops both the receiver and the right to keep counting.
use super::*;
use ras_gui_core::table_compare::{self as tc, Beside, Comparison, Limits, Row};
use ras_gui_core::validate::{
    Kind as Group, State, Tolerance, Word,
    words::{change, decimal, side, size},
};
use std::sync::atomic::AtomicBool;

#[derive(Clone)]
pub(crate) enum Book {
    One(Arc<Catalog>),
    Two(Arc<Comparison>),
}

impl std::ops::Deref for Book {
    type Target = Catalog;
    fn deref(&self) -> &Catalog {
        match self {
            Self::One(c) => c,
            Self::Two(c) => &c.files[0],
        }
    }
}

impl Book {
    pub(super) fn pair(&self) -> Option<&Comparison> {
        let Self::Two(c) = self else { return None };
        Some(c)
    }

    pub(super) fn check(&self) -> Result<(), Refusal> {
        let Some(c) = self.pair() else {
            return Catalog::check(self);
        };
        for (i, file) in c.files.iter().enumerate() {
            file.check().map_err(|e| {
                Refusal::Place(format!(
                    "Out of date · {}: {}",
                    side(i),
                    e.to_string().trim_start_matches("Out of date: ")
                ))
            })?;
        }
        Ok(())
    }

    pub(super) fn source(&self, p: &Place) -> &Catalog {
        if let Some(c) = self.pair()
            && self.row(p).is_err()
        {
            return &c.files[1];
        }
        self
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
        if let Some(t) = &mut self.tables
            && t.file.as_ref() != Some(&path)
        {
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
        if !std::mem::take(&mut self.view.recount)
            && self.catalog.as_ref().is_some_and(|b| b.pair().is_some())
        {
            return None;
        }
        let limits = self.view.limits;
        let prog = self.counting.insert(Progress::default());
        let (cancel, percent, ctx) = (prog.0.clone(), prog.1.clone(), ctx.clone());
        Some(move |file: &Path| {
            let found = tc::compare(file, &second, limits, &cancel, &|p| {
                percent.store((100. * p) as usize, Ordering::Relaxed);
                ctx.request_repaint();
            })
            .map_err(|e| Refusal::Place(e.reason.trim_end_matches('.').into()))?;
            Ok(Book::Two(Arc::new(found.ok_or_else(given_up)?)))
        })
    }
}

fn short_line(ui: &mut Ui, s: &str) {
    let r = ui.add(egui::Label::new(RichText::new(s).small()).truncate());
    look::read_as(&r, s);
    r.on_hover_text(s);
}

impl View {
    pub(super) fn head(
        &mut self,
        ui: &mut Ui,
        c: &Comparison,
        a: &Answer,
        ask: &mut Option<Ask>,
        fresh: bool,
    ) -> bool {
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
        if self.editing {
            self.edit(ui, c, &a.asked, ask);
        }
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
        if self.limits.is_some_and(|l| l != c.limits) {
            ui.small("Numbers still use the tolerances shown beside them.");
        }
        match (&a.places, &a.shown) {
            (_, Some(s)) => {
                if s.mark.is_none() {
                    ui.small("The map doesn't show this place.");
                }
                match &s.beside {
                    Some(Ok(b)) => place(ui, b, column, c.unit.unwrap_or("")),
                    Some(Err(why)) => {
                        ui.label(format!("Not compared: {why}."));
                        let i = usize::from(c.files[0].row(&s.place).is_err());
                        ui.strong(source_name(c, s));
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
        let l = self.limits.get_or_insert(c.limits);
        let mut done = false;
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
            ui.label(format!("{name}  {unit}"));
            ui.horizontal_wrapped(|ui| {
                let mut field = |ui: &mut Ui, j: usize, label, x, p| {
                    done |= self.fields[j].show(ui, label, x, p)
                };
                match t {
                    Tolerance::Fixed(x) => field(ui, i, format!("{name} {unit}"), x, false),
                    Tolerance::OfLargest { share, least } => {
                        field(ui, i, format!("{name} (%)"), share, true);
                        ui.small("%  min");
                        field(ui, i + 6, format!("Minimum {name} {unit}"), least, false);
                    }
                }
            });
        }
        if self.fields.iter().any(|f| f.invalid) {
            ui.label("Use a point, such as 0.05. Enter a finite, nonnegative number.");
        } else if *l != c.limits && (done || ui.button("Count again").clicked()) {
            self.recount = true;
            *ask = Some(current.clone());
        }
        ui.separator();
    }
}

fn tolerance(r: &Row) -> String {
    match r.tolerance {
        Some(Tolerance::Fixed(x)) => format!("{} {}", decimal(x), r.unit),
        Some(Tolerance::OfLargest { share, least }) => format!(
            "{}% (min {} {})",
            size(share * 100.),
            decimal(least),
            r.unit
        ),
        None => String::new(),
    }
}

fn list(ui: &mut Ui, c: &Comparison, column: &mut String, ask: &mut Option<Ask>) {
    for group in c.rows.chunk_by(|a, b| a.kind == b.kind) {
        let kind = &group[0].kind;
        let title = match kind {
            Group::Cells(a) => format!("2D area · {a} · Cells"),
            Group::Faces(a) => format!("2D area · {a} · Faces"),
            Group::CrossSections => "Cross sections".into(),
            Group::StorageAreas => "Storage areas".into(),
            _ => kind.to_string(),
        };
        ui.separator();
        ui.add(egui::Label::new(look::header(ui, &title)).truncate())
            .on_hover_text(title);
        for r in group.iter().filter(|r| r.word != Word::NotCompared) {
            let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 36.));
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let mut line = ui.new_child(UiBuilder::new().max_rect(rect));
            line.spacing_mut().button_padding.x = 0.;
            let largest = r.numbers.largest.as_ref();
            let at = r.place().or_else(|| tc::on_map(kind, &largest?.place));
            let title = format!("{} · {}", r.column, r.word);
            let fields = stats(r);
            let value = |name| fields.iter().find(|(k, _)| *k == name);
            let text = if let Some(l) = largest
                && (l.difference != 0. || r.first_missing.iter().all(Option::is_none))
            {
                let delta = change(l.difference, l.tolerance);
                let place = value("Place").map_or("", |v| &v.1);
                format!("{delta} {}  {place}", r.unit)
            } else {
                at.as_ref().map(ToString::to_string).unwrap_or_default()
            };
            let button = egui::Button::selectable(false, RichText::new(&title).strong()).truncate();
            let b = line.add(button).accessible_name(format!("{title}  {text}"));
            let note = egui::Label::new(RichText::new(&text).small()).truncate();
            let hit = b.union(line.add(note.sense(Sense::click())).accessible_name(&text));
            if hit.clicked()
                && let Some(p) = at
            {
                column.clone_from(&r.column);
                *ask = Some(Ask::Place((p, None)));
            }
            hit.on_hover_ui(|ui| {
                ui.strong(title);
                ui.label(text);
                for (key, value) in fields.into_iter().skip(4) {
                    if !value.is_empty()
                        && (value != "0" || matches!(key, "First" | "Second" | "Elevation"))
                    {
                        ui.small(format!("{key}  {value}"));
                    }
                }
            });
        }
        let mut skipped: Vec<_> = group
            .iter()
            .filter(|r| r.word == Word::NotCompared)
            .collect();
        skipped.sort_by_key(|r| &r.reason);
        for same in skipped.chunk_by(|a, b| a.reason == b.reason) {
            let names = same.iter().map(|r| r.column.as_str()).collect::<Vec<_>>();
            ui.small(format!("Not compared: {}.", names.join(", ")));
            if let Some(reason) = &same[0].reason {
                ui.small(reason);
            }
        }
        for (i, only) in group[0].left_out.iter().enumerate() {
            if let Some(p) = only.first() {
                let name = format!("{} only ({}) · {p}", side(i), only.len());
                if ui.button(name).clicked()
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
    let missing = r.first_missing.each_ref().map(|m| {
        m.as_ref()
            .map(|(p, w)| format!("{p}: {w}"))
            .unwrap_or_default()
    });
    vec![
        ("Where", r.kind.to_string()),
        ("Column", r.column.clone()),
        ("Result", r.word.to_string()),
        ("Unit", r.unit.clone()),
        ("Largest difference", num(l.map(|v| v.difference))),
        (
            "Place",
            l.and_then(|v| tc::on_map(&r.kind, &v.place))
                .map(|p| p.to_string())
                .unwrap_or_default(),
        ),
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
        ("Missing from First", missing[0].clone()),
        ("Missing from Second", missing[1].clone()),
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
            let cell = |s: String| {
                if s.parse::<f64>().is_ok() {
                    s
                } else {
                    spreadsheet(s)
                }
            };
            let values = values.into_iter().map(cell).collect::<Vec<_>>();
            if i == 0 {
                out += &format!("\n{}", names.join("\t"));
            }
            out += &format!("\n{}", values.join("\t"));
        }
        return out;
    };
    out += &format!("\nPlace\t{}", spreadsheet(&s.place));
    if let Some(Ok(b)) = &s.beside {
        for col in &b.columns {
            let r = &col.row;
            out += &format!(
                "\n{}\t{}\t{}\nElevation\tFirst\tSecond\tDifference",
                spreadsheet(&r.column),
                spreadsheet(&r.unit),
                r.word
            );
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
    } else if let Ok(t) = &s.table {
        out += &format!("\n{}\n{}", source_name(c, s), t.copy());
    }
    out
}

fn source_name(c: &Comparison, s: &Shown) -> &'static str {
    match c.files.each_ref().map(|f| f.row(&s.place).is_ok()) {
        [true, false] => "First only",
        [false, true] => "Second only",
        _ => "First",
    }
}

fn level(b: &Beside, r: &Row, i: usize) -> Option<f64> {
    r.elevation?;
    Some(b.rows.as_ref()?.points.get(i)?.elevation)
}

fn place(ui: &mut Ui, b: &Beside, column: &mut String, unit: &str) {
    let curves = b
        .tables
        .each_ref()
        .map(|t| t.as_ref().ok()?.curve.as_ref().ok());
    cells(ui, &["First", "Second", "Difference"]);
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
        short_line(ui, &format!("{} · {}  {}", r.column, r.word, tolerance(r)));
        if let Some(&(v, state)) = col.values.first() {
            values(ui, None, v, state, r);
        } else if let Some(why) = &r.reason {
            ui.small(why);
        }
    }
    if let ([Some(a), Some(d)], Some(first)) = (curves, options.first()) {
        let mut chosen = *options
            .iter()
            .find(|(v, ..)| v.row.column == *column)
            .unwrap_or(first);
        if options.len() > 1 {
            ComboBox::from_id_salt("column")
                .selected_text(&chosen.0.row.column)
                .truncate()
                .show_ui(ui, |ui| {
                    for &opt in &options {
                        let name = &opt.0.row.column;
                        if look::choice(ui, *name == chosen.0.row.column, name).clicked() {
                            chosen = opt;
                            column.clone_from(name);
                        }
                    }
                })
                .response
                .accessible_name("Curve of");
        }
        let (col, i, j) = chosen;
        let r = &col.row;
        short_line(ui, &format!("{} · {}  {}", r.column, r.word, tolerance(r)));
        ui.small("First solid · Second dashed");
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
        let outside = " · ! Outside tolerance";
        let mark = if r.numbers.outside > 0 { outside } else { "" };
        let quantity = format!("{} {}", r.column, r.unit);
        ui.small(format!("Elevation ({unit}) · {quantity}{mark}"));
        cells(ui, &["Elev.", "First", "Second", "Diff."]);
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
            match t {
                Ok(t) if t.curve.is_ok() => {
                    ui.strong(side(i));
                    ui.push_id(i, |ui| {
                        show_curve(ui, t.curve.as_ref().unwrap(), t.note, column)
                    });
                }
                Err(why) => {
                    ui.small(format!("{}: {why}", side(i)));
                }
                _ => {}
            }
        }
    }
}

fn values(ui: &mut Ui, z: Option<f64>, [a, b]: [f64; 2], state: State, r: &Row) {
    let t = r.tolerance.map_or(0., |t| t.at([a, b]));
    let mark = match state {
        State::Higher | State::Lower => "! ",
        State::Inside => "",
        _ => "Missing ",
    };
    let diff = if (b - a).is_finite() {
        change(b - a, t)
    } else {
        String::new()
    };
    let number = |x: f64| if x.is_finite() { size(x) } else { "–".into() };
    let diff = diff.strip_suffix(".000").unwrap_or(&diff);
    let numbers = [
        z.map(size).unwrap_or_default(),
        number(a),
        number(b),
        format!("{mark}{diff}"),
    ];
    cells(ui, &numbers[usize::from(z.is_none())..]);
}

fn cells(ui: &mut Ui, values: &[impl AsRef<str>]) {
    ui.columns(values.len(), |columns| {
        for (ui, s) in columns.iter_mut().zip(values) {
            let text = s.as_ref();
            let label = egui::Label::new(RichText::new(text).small()).halign(egui::Align::Max);
            let r = ui.add(label.truncate());
            look::read_as(&r, text);
            r.on_hover_text(text);
        }
    });
}

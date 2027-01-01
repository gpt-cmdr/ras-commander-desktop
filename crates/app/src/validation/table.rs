use super::*;
pub(super) use v::words::*;

fn group(row: &Row) -> String {
    match &row.kind {
        v::Kind::Area(a) | v::Kind::Cells(a) | v::Kind::Faces(a) => format!("2D area · {a}"),
        k => {
            let mut name = k.to_string();
            name[..1].make_ascii_uppercase();
            name
        }
    }
}

fn short(ui: &mut Ui, text: impl Into<String>) {
    let text = text.into();
    let response = ui.add(egui::Label::new(&text).truncate());
    look::read_as(&response, &text);
    response.on_hover_text(text);
}

pub(super) fn details(ui: &mut Ui, c: &v::Comparison, r: &Row) {
    ui.heading(r.quantity.to_string());
    ui.label(group(r));
    if let Some(n) = r.wet_depth {
        ui.label(format!("Wet above {} {}", decimal(n), c.unit));
    }
    if let Some(Numbers::Differences(d)) = &r.numbers {
        let u = r.unit;
        ui.label(format!(
            "Values  {} · Places  {} · Equal  {}",
            d.values, d.places, d.equal
        ));
        if r.quantity == v::Quantity::HighestVelocity {
            ui.label("Compared by size");
        }
        if let Some(l) = &d.largest {
            ui.label(format!(
                "{}  {}",
                place(r, &l.place),
                when(l.times, ["First", "Second"])
            ));
            if d.outside == 0 && l.difference.abs() > l.tolerance {
                ui.label("Inside because of 32-bit file rounding.");
            }
            ui.label(format!("Largest difference  {} {u}", decimal(l.difference)));
            ui.label(format!(
                "First  {} {u}\nSecond  {} {u}\nTolerance here  {} {u}",
                decimal(l.values[0]),
                decimal(l.values[1]),
                decimal(l.tolerance)
            ));
        }
        for (what, n) in [("Mean", d.mean), ("99%", d.size_99)] {
            if let Some(n) = n {
                ui.label(format!("{what}  {} {u}", size(n)));
            }
        }
    }
    if let Some(Numbers::Volume(pair)) = &r.numbers {
        ui.label(format!("First  {}", volume(&pair[0])));
        ui.label(format!("Second  {}", volume(&pair[1])));
    }
    if let Some(Numbers::Flooded(f)) = &r.numbers {
        for (name, n) in [
            ("Both", f.in_both),
            ("First only", f.in_one[0]),
            ("Second only", f.in_one[1]),
        ] {
            ui.label(format!(
                "{name}  {} · {} {}",
                n.number,
                size(n.area),
                r.unit
            ));
        }
        ui.label(format!("Neither  {}", f.in_neither));
    }
    if let Some(s) = &r.repeats {
        ui.label(format!(
            "HEC-RAS runs apart  {}\n{}  {}",
            with_unit(&size(s.distance), &s.unit),
            s.place.as_ref().map(|p| place(r, p)).unwrap_or_default(),
            when(s.times, ["Low run", "High run"])
        ));
    }
    ui.label(missing(r));
    if r.reason.is_some() {
        ui.label(reason(r));
    }
    for (i, side) in ["First", "Second"].iter().enumerate() {
        let places = &r.left_out.places[i];
        for p in places.iter().take(100) {
            ui.label(format!("{side} only  {}", place(r, p)));
        }
        if places.len() > 100 {
            ui.weak(format!("{} more places", places.len() - 100));
        }
        if r.left_out.times[i] > 0 {
            let times = &c.times_left_out[i];
            if times.len() > 100 {
                ui.weak(format!("{} more times", times.len() - 100));
            }
            for t in times.iter().take(100) {
                ui.label(format!("{side} only  {t}"));
            }
        }
    }
    if let Some(d) = &r.detail {
        ui.collapsing("Details", |ui| ui.label(d));
    }
}

// Fixed widths keep the headings aligned with the scrolling rows. In a narrow
// window the location and repeat span share the line below the five main cells.
struct Columns {
    widths: [f32; 7],
    wide: bool,
    width: f32,
}

impl Columns {
    fn new(ui: &Ui, repeats: bool, details: bool) -> Self {
        let width = (ui.available_width() - 8.).max(300.);
        let span = if repeats { 110. } else { 0. };
        let wide = !details && width >= 780. + span;
        let widths = if wide {
            // Leave extra space where a number meets a left-aligned location.
            let place = width - (145. + 174. + 110. + 90. + 115. + span + 6. * 4. + 10.);
            [145., 174., 110., place, 90., 115., span]
        } else {
            let x = (width - 16.) / 100.;
            [x * 25., x * 24., x * 18., 0., x * 15., x * 18., 0.]
        };
        Self {
            widths,
            wide,
            width,
        }
    }

    fn line(&self, ui: &mut Ui, values: &[String; 7], selected: Option<bool>) -> bool {
        let mut clicked = false;
        ui.horizontal_top(|ui| {
            for (i, (&width, text)) in self.widths.iter().zip(values).enumerate() {
                if width <= 0. {
                    continue;
                }
                if i == 3 {
                    ui.add_space(10.);
                }
                let align = if matches!(i, 2 | 4..=6) {
                    egui::Align::Max
                } else {
                    egui::Align::Min
                };
                ui.allocate_ui_with_layout(
                    egui::vec2(width, 18.),
                    egui::Layout::top_down(align),
                    |ui| {
                        ui.set_min_width(width);
                        if let (0, Some(active)) = (i, selected) {
                            clicked = ui
                                .add(egui::Button::selectable(active, text).wrap())
                                .clicked();
                        } else if i == 3 && selected.is_some() {
                            short(ui, text);
                        } else {
                            let label = egui::RichText::new(text);
                            ui.add(
                                egui::Label::new(if selected.is_none() {
                                    label.strong()
                                } else {
                                    label
                                })
                                .wrap(),
                            );
                        }
                    },
                );
            }
        });
        clicked
    }

    fn row(&self, ui: &mut Ui, c: &v::Comparison, r: &Row, selected: bool) -> bool {
        let mut cells: [String; 7] = Default::default();
        cells[0] = r.quantity.to_string();
        cells[1] = word(r);
        cells[5] = limit(r, c.unit);
        match &r.numbers {
            Some(Numbers::Differences(d)) => {
                if let Some(l) = &d.largest {
                    cells[2] = delta(l.difference, l.tolerance, r.unit);
                    cells[3] = location(r, l);
                }
                cells[4] = format!("{} / {}", d.inside, d.outside);
            }
            Some(Numbers::Flooded(f)) => {
                let only = f.in_one[0].number + f.in_one[1].number;
                cells[4] = format!("{} / {}", f.within, f.outside());
                cells[3] = format!("{} wet in both · {only} wet in one", f.in_both.number);
            }
            Some(Numbers::Volume(pair)) => {
                cells[1] = format!("First {} · Second {}", volume(&pair[0]), volume(&pair[1]));
            }
            None => (),
        }
        if let Some(s) = &r.repeats {
            cells[6] = number(s.distance, &s.unit);
        }
        let row = ui.vertical(|ui| {
            let clicked = self.line(ui, &cells, Some(selected));
            if !self.wide && (!cells[3].is_empty() || !cells[6].is_empty()) {
                ui.horizontal(|ui| {
                    ui.set_width(self.width);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !cells[6].is_empty() {
                            ui.weak(format!("HEC-RAS runs apart  {}", cells[6]));
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(&cells[3]).weak()).truncate(),
                            )
                            .on_hover_text(&cells[3]);
                        });
                    });
                });
            }
            let note = left_out(r, c.unit);
            if !note.is_empty() {
                ui.weak(note);
            }
            clicked
        });
        row.inner
    }
}

fn measures(
    ui: &mut Ui,
    c: &v::Comparison,
    columns: &Columns,
    selected: Option<usize>,
) -> Option<usize> {
    let mut clicked = None;
    let mut rows: Vec<_> = c.rows.iter().enumerate().collect();
    rows.sort_by_cached_key(|(_, r)| group(r));
    for rows in rows.chunk_by(|(_, a), (_, b)| group(a) == group(b)) {
        let name = group(rows[0].1);
        ui.add_space(5.);
        ui.add(egui::Label::new(look::header(ui, &name)).truncate())
            .on_hover_text(&name);
        let mut skipped = Vec::new();
        for &(i, r) in rows {
            if r.numbers.is_none() || r.word == Some(v::Word::NotCompared) {
                let mut why = reason(r);
                let note = left_out(r, c.unit);
                if !note.is_empty() {
                    why += &format!(" {note}");
                }
                skipped.push((i, why));
                continue;
            }
            ui.separator();
            if columns.row(ui, c, r, selected == Some(i)) {
                clicked = Some(i);
            }
        }
        skipped.sort_by(|a, b| a.1.cmp(&b.1));
        for same in skipped.chunk_by(|a, b| a.1 == b.1) {
            ui.horizontal_wrapped(|ui| {
                ui.weak("Not compared:");
                for &(i, _) in same {
                    let r = &c.rows[i];
                    if ui
                        .add(
                            egui::Button::selectable(selected == Some(i), r.quantity.to_string())
                                .small(),
                        )
                        .clicked()
                    {
                        clicked = Some(i);
                    }
                }
                ui.weak(&same[0].1);
            });
        }
    }
    clicked
}

fn lines(ui: &mut Ui, run: &v::Run) {
    for said in origin(run) {
        ui.label(format!("{}  {}", said.name, said.text()));
    }
}

/// The solver can follow another version of HEC-RAS than the one that made the first result.
fn other_version(c: &v::Comparison) -> Option<String> {
    let [first, second] = [0, 1].map(|i| &c.files[i].origin);
    let rules = (second.record.as_ref()).map_or(second.file.rules, |r| r.rules);
    match (&first.file.version, rules) {
        (Known(h), Known(s)) if hec(&c.files[0]) => versions(h, s),
        _ => None,
    }
}

fn origins(ui: &mut Ui, c: &v::Comparison) {
    for (i, f) in c.files.iter().enumerate() {
        let run = &f.origin.file;
        let text = format!("{}  {}", side(i), summary(c, i));
        ui.push_id(i, |ui| {
            egui::CollapsingHeader::new(text)
                .wrap_mode(egui::TextWrapMode::Wrap)
                .show(ui, |ui| {
                    if let Some(Some(w)) = c.windows.get(i) {
                        ui.label(format!("{} to {}", w.start, w.end));
                    }
                    // Only a 2D plan records the choice, even if its result has no cell errors.
                    if hec(f)
                        && let Some(on) = f.origin.record.as_ref().ok().and_then(|r| r.mesh_kept)
                    {
                        ui.label(steps::mesh_line(on));
                    }
                    lines(ui, run);
                    match &f.origin.record {
                        Ok(r) => {
                            ui.strong("Run record");
                            lines(ui, r);
                        }
                        Err(v::RecordIssue::Absent) => {
                            ui.label("Which files it was made from isn't recorded.");
                        }
                        Err(_) => (),
                    }
                })
        });
    }
}

#[derive(Default)]
pub(super) struct Editor {
    text: [Option<String>; 6],
    invalid: [bool; 6],
}

impl Editor {
    pub(super) fn valid(&self) -> bool {
        !self.invalid.contains(&true)
    }

    fn show(&mut self, ui: &mut Ui, s: &mut Limits, u: &str) -> bool {
        let mut amount = |ui: &mut Ui, i: usize, name: String, x: &mut f64| {
            let scale = if i == 3 { 100. } else { 1. };
            let text = self.text[i].get_or_insert_with(|| {
                if i == 3 {
                    size(*x * scale)
                } else {
                    decimal(*x)
                }
            });
            ui.label(&name);
            let field = ui
                .add(
                    egui::TextEdit::singleline(text)
                        .id_salt(("limit", i))
                        .desired_width(72.),
                )
                .accessible_name(name);
            if field.changed() || field.lost_focus() {
                if let Ok(n) = text.trim().parse::<f64>()
                    && n >= 0.
                    && n.is_finite()
                    && (n == 0. || n / scale > 0.)
                {
                    *x = n / scale;
                    self.invalid[i] = false;
                } else {
                    self.invalid[i] = true;
                }
            }
        };
        ui.horizontal_wrapped(|ui| {
            amount(ui, 0, format!("Water surface ({u})"), &mut s.water_surface);
            amount(ui, 1, format!("Velocity ({u}/s)"), &mut s.velocity);
            amount(ui, 2, format!("Wet depth ({u})"), &mut s.wet_depth);
        });
        ui.horizontal_wrapped(|ui| {
            amount(ui, 3, "Flow (%)".into(), &mut s.flow_share);
            amount(
                ui,
                4,
                format!("Minimum flow tolerance ({u}³/s)"),
                &mut s.flow_least,
            );
            let mut fixed = s.highest_flow_time.is_some();
            ui.checkbox(&mut fixed, "Peak time (s)");
            if fixed {
                amount(
                    ui,
                    5,
                    "Seconds".into(),
                    s.highest_flow_time.get_or_insert(0.),
                );
            } else {
                s.highest_flow_time = None;
                ui.weak("One mapping interval");
            }
        });
        if s.highest_flow_time.is_none() {
            self.text[5] = None;
            self.invalid[5] = false;
        }
        let valid = self.valid();
        if !valid {
            ui.label("Use a point, such as 0.05. Enter a finite, nonnegative number.");
        }
        valid
    }
}
impl Page {
    /// What the page calls the files that are compared.
    /// What has changed since the compared results were made.
    fn changes(&self, c: &v::Comparison) -> Vec<String> {
        let compared = |e: &&Entry| c.files.iter().any(|f| f.path == e.path);
        let all = self.entries.iter().filter(compared);
        let of = |e: &Entry| (e.note.as_ref()).map(|note| format!("{} · {note}", e.name));
        all.filter_map(of).collect()
    }

    fn prepared_by_date(&self, c: &v::Comparison) -> Option<&'static str> {
        let prepared = self.missing.prepared.as_ref();
        let found = |f: &v::ResultFile| !hec(f) && prepared != Some(&f.path);
        c.files.iter().any(found).then_some(
            "Whether the solver's prepared files belong to these inputs is known by date only.",
        )
    }

    /// What the page says in different places beside the comparison. A report has it together.
    pub(super) fn notes(&self, c: &v::Comparison) -> Vec<String> {
        let by_date = |e: &Entry| e.by_date && c.files.iter().any(|f| f.path == e.path);
        let by_date = self.entries.iter().any(by_date).then_some(missing::BY_DATE);
        let lines = [by_date, self.prepared_by_date(c)];
        let lines = lines.into_iter().flatten().map(String::from);
        let changes = self.changes(c);
        (other_version(c).into_iter())
            .chain(changes)
            .chain(lines)
            .collect()
    }

    pub(super) fn names(&self) -> Vec<(PathBuf, String)> {
        let mut names = Vec::new();
        for (i, r) in self
            .entries
            .iter()
            .enumerate()
            .filter(|(i, r)| r.repeat || self.pair.contains(i))
        {
            let side = if i == self.pair[0] {
                "First result".into()
            } else if i == self.pair[1] {
                "Second result".into()
            } else {
                format!("{}, {}", r.name, r.when)
            };
            names.push((r.path.clone(), side));
        }
        names
    }

    pub(super) fn why(&self, e: &v::Refused) -> String {
        let names = self.names();
        names.iter().fold(e.reason.clone(), |why, (path, name)| {
            why.replace(&*path.to_string_lossy(), name)
        })
    }

    fn refusal(&self, ui: &mut Ui, e: &v::Refused) {
        look::says(ui, Tone::Warn, self.why(e));
        ui.push_id(&e.reason, |ui| {
            ui.collapsing("Details", |ui| {
                ui.label(e.reason.clone());
                if let Some(d) = &e.detail {
                    ui.label(d);
                }
            })
        });
    }

    pub(super) fn center(&mut self, ui: &mut Ui) {
        let table = self.table.clone();
        let small = self.compact;
        // What is decided by the height stays as it was when this line comes.
        let whole = ui.available_height();
        self.saved_line(ui);
        let height = ui.available_height();
        let against = table.as_ref().is_some_and(|c| hec(&c.files[0]));
        ui.horizontal_wrapped(|ui| {
            ui.heading(if against {
                "Validate against HEC-RAS"
            } else {
                "Validate"
            });
            if let Some(warning) = self.warning() {
                look::says(ui, Tone::Warn, warning);
            }
        });
        if let Some(c) = &table {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Copy").clicked() {
                    ui.ctx().copy_text(self.copy());
                }
                self.save_button(ui);
                let free = self.work.is_none();
                if ui
                    .add_enabled(free, egui::Button::new("Check files"))
                    .clicked()
                {
                    self.start(ui.ctx(), None, true);
                }
                if ui
                    .add_enabled(free, egui::Button::new("Tolerances"))
                    .clicked()
                {
                    self.missing.disarm();
                    self.edit = Editor::default();
                    self.limits = if self.limits.is_some() {
                        None
                    } else {
                        Some(c.settings)
                    };
                }
                // Last, so that the others stay in their places when it comes.
                if small || self.different || self.recount_failed {
                    let enabled = self.can_map();
                    let button = egui::Button::new(if self.diff.expanded && enabled {
                        "Table"
                    } else {
                        "Map"
                    });
                    let why = if self.recount_failed {
                        "Recount failed. Check files or compare again."
                    } else if self.different {
                        "Results changed. Compare again."
                    } else if self.limits.is_some() {
                        "Close Tolerances to see the map."
                    } else {
                        "Comparison in progress."
                    };
                    if ui
                        .add_enabled(enabled, button)
                        .on_disabled_hover_text(why)
                        .clicked()
                    {
                        self.diff.expanded = !self.diff.expanded;
                        ui.ctx().request_discard("map or table");
                    }
                }
            });
        }
        if let Some(notice) = self.notice {
            ui.label(notice);
        }
        if let Some(e) = &self.error {
            self.refusal(ui, e);
        }
        let Some(c) = table else {
            if self.notice.is_none() && self.error.is_none() && self.work.is_none() {
                if let Some(hint) = self.missing.hint {
                    ui.label(hint);
                } else if self.entries.len() < 2 {
                    ui.label("Choose a plan and run what is missing to compare two results.");
                }
            }
            for (i, &index) in self.pair.iter().enumerate() {
                if let Some(e) = self.entries.get(index) {
                    short(ui, format!("{}   {} · {}", CHOICES[i].0, e.name, e.when));
                }
            }
            return;
        };
        if let Some(hint @ (missing::STOPPED | missing::OMITTED)) = self.missing.hint {
            ui.label(hint);
        }
        if let Some(line) = other_version(&c) {
            ui.add_space(4.);
            ui.small(line);
        }
        if let Some(next) = self.next
            && self.work.is_none()
        {
            let wait = next.saturating_duration_since(Instant::now());
            ui.ctx().request_repaint_after(wait);
            if wait.is_zero() && self.automatic.is_none() {
                let table = c.clone();
                let inputs = self.compared_inputs.clone();
                self.next = None;
                self.automatic = Some(Job::start(ui.ctx(), move || {
                    check_files(&table, &inputs, None)
                }));
            }
        }
        look::dense(ui);
        ui.add_enabled_ui(self.work.is_none(), |ui| {
            if c.settings != Limits::of(c.unit) {
                ui.horizontal(|ui| {
                    ui.strong("Tolerances changed");
                    if ui.button("Usual tolerances").clicked() {
                        self.missing.disarm();
                        self.start(ui.ctx(), Some(Limits::of(c.unit)), false);
                    }
                });
            }
            if let Some(s) = &mut self.limits {
                ui.small("Recounting rereads the results.");
                let valid = self.edit.show(ui, s, c.unit);
                let set = *s;
                if ui
                    .add_enabled(valid, egui::Button::new("Count again"))
                    .clicked()
                {
                    self.start(ui.ctx(), Some(set), false);
                }
            }
        });
        let show = self.can_map();
        if !(small && self.diff.expanded && show) {
            egui::ScrollArea::vertical()
                .id_salt("origins")
                .max_height(((ui.available_height() + whole - height) * 0.42).max(90.))
                .show(ui, |ui| {
                    origins(ui, &c);
                    ui.weak("Second minus first");
                    for note in self.changes(&c) {
                        ui.small(note);
                    }
                    for e in &c.excluded {
                        self.refusal(ui, e);
                    }
                });
            if show {
                // Remember the whole header with the table visible. Hiding the details
                // can unwrap the warning, but must not reverse the layout decision.
                self.header_height = height - ui.available_height();
            }
        }
        if show {
            self.compact = whole - self.header_height < 410.;
            if self.compact != small {
                ui.ctx().request_discard("room for the map");
                return;
            }
            if !small || self.diff.expanded {
                self.diff.panel(ui, &c, small);
                if small {
                    return;
                }
            }
        }
        ui.spacing_mut().item_spacing = egui::vec2(4., 2.);
        ui.spacing_mut().button_padding = egui::vec2(3., 1.);
        let cols = Columns::new(
            ui,
            self.entries.iter().any(|e| e.repeat),
            self.row.is_some(),
        );
        ui.add_space(6.);
        cols.line(
            ui,
            &[
                "What",
                "Result",
                "Largest difference",
                "Where and when",
                "Inside / outside",
                "Tolerance",
                "HEC-RAS runs apart",
            ]
            .map(String::from),
            None,
        );
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("measures")
            .show(ui, |ui| {
                if let Some(i) = measures(ui, &c, &cols, self.diff.index.or(self.row)) {
                    self.row = Some(i);
                    self.diff.select(&c, i, small);
                    ui.ctx().request_discard("changed comparison row");
                }
                if let Some(line) = self.prepared_by_date(&c) {
                    ui.small(line);
                }
                if !c.not_in_model.is_empty() {
                    ui.label(format!("Not in this model: {}", c.not_in_model.join(", ")));
                }
                if !c.not_built.is_empty() {
                    ui.label(format!(
                        "Not compared: not built yet · {}",
                        c.not_built.join(", ")
                    ));
                }
            });
    }
}

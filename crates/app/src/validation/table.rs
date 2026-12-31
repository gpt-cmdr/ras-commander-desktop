use super::*;

fn shown<T: ToString>(value: Option<T>) -> String {
    value.map(|v| v.to_string()).unwrap_or_default()
}

fn size(x: f64) -> String {
    if x != 0. && !(0.0001..1e7).contains(&x.abs()) {
        return format!("{x:.4e}");
    }
    format!("{x:.6}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}

fn when([a, b]: [Option<v::Moment>; 2]) -> String {
    if a == b {
        shown(a)
    } else {
        format!("1 {}  2 {}", shown(a), shown(b))
    }
}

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

fn limit(r: &Row, unit: &str) -> String {
    let u = if r.quantity == v::Quantity::FloodedCells {
        unit
    } else {
        r.unit
    };
    match r.tolerance {
        Some(v::Tolerance::Fixed(n)) => number(n, u),
        Some(v::Tolerance::OfLargest { share, least }) => {
            format!("{}% (min {} {u})", size(share * 100.), size(least))
        }
        None => String::new(),
    }
}

fn missing(r: &Row) -> String {
    let (missing, both, dry, shallow, one) = match &r.numbers {
        Some(Numbers::Differences(d)) => (
            d.missing,
            d.missing_in_both,
            d.dry_in_both,
            d.too_shallow,
            d.wet_in_one,
        ),
        Some(Numbers::Flooded(f)) => (f.missing, f.missing_in_both, 0, 0, 0),
        _ => ([0; 2], 0, 0, 0, 0),
    };
    let p = &r.left_out;
    let counts = [
        (missing[0], "missing in first"),
        (missing[1], "missing in second"),
        (both, "missing in both"),
        (dry, "dry in both"),
        (shallow, "too shallow"),
        (one, "wet in one"),
        (p.times.iter().sum::<usize>() as u64, "times left out"),
        (
            p.places.iter().map(Vec::len).sum::<usize>() as u64,
            "places left out",
        ),
    ];
    counts
        .into_iter()
        .filter(|x| x.0 > 0)
        .map(|(n, w)| format!("{n} {w}"))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn short(ui: &mut Ui, text: impl Into<String>) {
    let text = text.into();
    let response = ui.add(egui::Label::new(&text).truncate());
    look::read_as(&response, &text);
    response.on_hover_text(text);
}

fn volume(v: &v::Volume) -> String {
    let value = v.error.map_or_else(
        || "not recorded".into(),
        |e| format!("{} {}", size(e), v.unit),
    );
    format!(
        "{value}{}",
        shown(v.percent.map(|p| format!(" ({}%)", size(p))))
    )
}

pub(super) fn details(ui: &mut Ui, c: &v::Comparison, r: &Row) {
    ui.heading(r.quantity.to_string());
    ui.label(group(r));
    if let Some(n) = r.wet_depth {
        ui.label(format!("Wet above {} {}", size(n), c.unit));
    }
    if let Some(Numbers::Differences(d)) = &r.numbers {
        let u = r.unit;
        ui.label(format!(
            "Values  {} · Places  {} · Equal  {}",
            d.values, d.places, d.equal
        ));
        if r.quantity == v::Quantity::HighestVelocity {
            ui.label(format!("By size · {} reversed", d.other_way));
        }
        if let Some(l) = &d.largest {
            ui.label(format!("{}  {}", l.place, when(l.times)));
            ui.label(format!("Largest difference  {} {u}", l.difference));
            ui.label(format!(
                "First  {} {u}\nSecond  {} {u}\nTolerance here  {} {u}",
                l.values[0], l.values[1], l.tolerance
            ));
        }
        for (what, n) in [("Mean", d.mean), ("99%", d.size_99)] {
            if let Some(n) = n {
                ui.label(format!("{what}  {} {u}", size(n)));
            }
        }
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
            "HEC-RAS runs apart  {} {}\n{}  {}",
            size(s.distance),
            s.unit,
            shown(s.place.as_ref()),
            when(s.times)
        ));
    }
    ui.label(missing(r));
    if r.reason.is_some() {
        ui.label(reason(r));
    }
    for (i, side) in ["First", "Second"].iter().enumerate() {
        for p in &r.left_out.places[i] {
            ui.label(format!("{side} only  {p}"));
        }
        if r.left_out.times[i] > 0 {
            for t in &c.times_left_out[i] {
                ui.label(format!("{side} only  {t}"));
            }
        }
    }
    if let Some(d) = &r.detail {
        ui.collapsing("Details", |ui| ui.label(d));
    }
}

fn word(r: &Row) -> String {
    match r.word {
        Some(v::Word::SameAsRepeats) => "Within HEC-RAS's own repeats".into(),
        _ => shown(r.word),
    }
}

fn reason(r: &Row) -> String {
    let text = r.reason.as_deref().unwrap_or_default();
    // Keep additional explanations (dry cells, short runs, etc.) from the reader.
    if let [a, b] = &r.lacks[..]
        && a.file != b.file
        && a.what == b.what
        && a.why == b.why
        && a.why == v::Why::Unknown
        && text == format!("{a} {b}")
    {
        return format!("Neither result has {}.", a.what);
    }
    if let [a] = &r.lacks[..]
        && a.why == v::Why::Unknown
        && text == a.to_string()
    {
        let side = ["first result", "second result", "repeat"][a.file];
        return format!("The {side} has no {}.", a.what);
    }
    text.replace(": unknown why", "")
}

fn number(x: f64, unit: &str) -> String {
    let value = if (x * 1000.).fract() == 0. && x.abs() < 1e6 {
        format!("{x:.3}")
    } else {
        size(x)
    };
    format!("{value} {unit}")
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
                    cells[2] = number(l.difference, r.unit);
                    let prefix = match r.kind {
                        v::Kind::Cells(_) => "cell ",
                        v::Kind::Faces(_) => "face ",
                        _ => "",
                    };
                    let time = when(l.times);
                    cells[3] = if time.is_empty() {
                        String::new()
                    } else {
                        format!("{time} · ")
                    };
                    cells[3] += &format!("{prefix}{}", l.place);
                }
                cells[4] = format!("{} / {}", d.inside, d.outside);
            }
            Some(Numbers::Flooded(f)) => {
                let only = f.in_one[0].number + f.in_one[1].number;
                cells[4] = format!("{} / {}", f.within, only - f.within);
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
                            ui.weak(format!("HEC-RAS repeats  {}", cells[6]));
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
            clicked
        });
        row.inner || row.response.interact(egui::Sense::click()).clicked()
    }
}

fn measures(ui: &mut Ui, c: &v::Comparison, columns: &Columns, selected: &mut Option<usize>) {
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
                skipped.push((i, reason(r)));
                continue;
            }
            ui.separator();
            if columns.row(ui, c, r, *selected == Some(i)) {
                *selected = Some(i);
            }
        }
        if !skipped.is_empty() {
            ui.push_id(name, |ui| {
                ui.collapsing(format!("{} not compared", skipped.len()), |ui| {
                    skipped.sort_by(|a, b| a.1.cmp(&b.1));
                    for same in skipped.chunk_by(|a, b| a.1 == b.1) {
                        ui.horizontal_wrapped(|ui| {
                            for &(i, _) in same {
                                if ui
                                    .selectable_label(
                                        *selected == Some(i),
                                        c.rows[i].quantity.to_string(),
                                    )
                                    .clicked()
                                {
                                    *selected = Some(i);
                                }
                            }
                            ui.label(&same[0].1);
                        });
                    }
                });
            });
        }
    }
}

fn fact<T: std::fmt::Display>(value: &Fact<T>) -> String {
    match value {
        Known(x) => x.to_string(),
        Fact::Unknown => "unknown".into(),
        Fact::Unreadable => "unreadable".into(),
        Fact::NotApplicable => "–".into(),
        _ => "not recorded".into(),
    }
}

fn origin(ui: &mut Ui, run: &v::Run) {
    macro_rules! list { ($($name:literal:$field:ident),*) => {$(
        if run.$field!=Fact::NotApplicable { ui.label(format!("{}  {}",$name,fact(&run.$field))); }
    )*} }
    list!("Program":program,"Version":version,"Solver":solver,"Requested":requested_solver,"Cores":cores,"Device":device,"Started (local)":started_local,"Started (UTC)":started_utc,"Computation (s)":computation_seconds,"Total (s)":wall_seconds,"Slim":slim,"Follow HEC-RAS exactly":follow_ras,"Rules":rules,"Other rules allowed":rules_allowed,"Rain factor":rain_scale,"Finished":finished,"Unstable":unstable,"First instability":log_instability,"Steps redone":steps_redone,"Not converged":steps_not_converged);
    if let Known(p) = &run.permissions {
        ui.label(format!("Permissions  {}", p.join(", ")));
    }
    for (name, error) in [
        ("Cell", run.cell_error),
        ("Cross section", run.cross_section_error),
        ("Storage area", run.storage_area_error),
    ] {
        if let Known(d) = error {
            ui.label(format!(
                "{name} water surface error  {} {}",
                d.value,
                d.unit.unwrap_or("unit unknown")
            ));
        }
    }
}

fn origins(ui: &mut Ui, c: &v::Comparison) {
    for (i, f) in c.files.iter().enumerate() {
        let run = &f.origin.file;
        let side = match i {
            0 => "First",
            1 => "Second",
            _ => "Repeat",
        };
        let text = format!(
            "{side}  {} {} · {} · {}",
            fact(&run.program),
            fact(&run.version),
            if run.solver == Fact::Missing {
                "Solver not recorded".into()
            } else {
                fact(&run.solver)
            },
            match run.finished {
                Known(true) => "Finished",
                Known(false) => "Ended early",
                _ => "Finish not recorded",
            }
        );
        ui.push_id(i, |ui| {
            ui.collapsing(text, |ui| {
                if let Some(Some(w)) = c.windows.get(i) {
                    ui.label(format!("{} to {}", w.start, w.end));
                }
                origin(ui, run);
                match &f.origin.record {
                    Ok(r) => {
                        ui.strong("Run record");
                        origin(ui, r);
                    }
                    Err(_) => {
                        ui.label("As found: which files it was made from isn't recorded.");
                    }
                }
            })
        });
    }
}

fn tolerances(ui: &mut Ui, s: &mut Limits, u: &str) {
    let amount = |ui: &mut Ui, name: String, x: &mut f64| {
        ui.label(&name);
        ui.add(
            egui::DragValue::new(x)
                .range(0.0..=f64::MAX)
                .speed(0.001)
                .max_decimals(9),
        )
        .accessible_name(name);
    };
    ui.horizontal_wrapped(|ui| {
        amount(ui, format!("Water surface ({u})"), &mut s.water_surface);
        amount(ui, format!("Velocity ({u}/s)"), &mut s.velocity);
        amount(ui, format!("Wet depth ({u})"), &mut s.wet_depth);
    });
    ui.horizontal_wrapped(|ui| {
        let mut percent = s.flow_share * 100.;
        amount(ui, "Flow (%)".into(), &mut percent);
        s.flow_share = percent / 100.;
        amount(ui, format!("Minimum ({u}³/s)"), &mut s.flow_least);
        let mut fixed = s.highest_flow_time.is_some();
        ui.checkbox(&mut fixed, "Peak time (s)")
            .on_hover_text("Unticked: one mapping interval");
        if fixed {
            amount(ui, "Seconds".into(), s.highest_flow_time.get_or_insert(0.));
        } else {
            s.highest_flow_time = None;
        }
    });
}

impl Page {
    fn refusal(&self, ui: &mut Ui, e: &v::Refused) {
        let mut why = e.reason.replace(": unknown why", "");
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
                format!("Repeat {}", i + 1)
            };
            why = why.replace(&*r.path.to_string_lossy(), &side);
        }
        look::says(ui, Tone::Warn, why);
        ui.push_id(&e.reason, |ui| {
            ui.collapsing("Details", |ui| {
                ui.label(e.reason.replace(": unknown why", ""));
                if let Some(d) = &e.detail {
                    ui.label(d);
                }
            })
        });
    }

    pub(super) fn center(&mut self, ui: &mut Ui) {
        let table = self.table.clone();
        let first = self.entries.get(self.pair[0]);
        let against = table
            .as_ref()
            .map_or_else(|| first.is_some_and(|e| e.hec), |c| hec(&c.files[0]));
        ui.horizontal_wrapped(|ui| {
            ui.heading(if against {
                "Validate against HEC-RAS"
            } else {
                "Validate"
            });
            if self.old {
                look::says(ui, Tone::Warn, "Out of date");
            }
        });
        if let Some(c) = &table {
            ui.horizontal(|ui| {
                if ui.button("Copy").clicked() {
                    ui.ctx().copy_text(self.copy());
                }
                ui.add_enabled_ui(self.work.is_none(), |ui| {
                    if ui.button("Check files").clicked() {
                        self.start(ui.ctx(), None, true);
                    }
                    if ui.button("Tolerances").clicked() {
                        self.limits = if self.limits.is_some() {
                            None
                        } else {
                            Some(c.settings)
                        };
                    }
                });
            });
        }
        if let Some(e) = &self.error {
            self.refusal(ui, e);
        }
        let Some(c) = table else {
            for (i, &index) in self.pair.iter().enumerate() {
                if let Some(e) = self.entries.get(index) {
                    short(ui, format!("{}   {} · {}", CHOICES[i].0, e.name, e.when));
                }
            }
            return;
        };
        if let Some(next) = self.next
            && self.work.is_none()
        {
            let wait = next.saturating_duration_since(Instant::now());
            ui.ctx().request_repaint_after(wait);
            if wait.is_zero() {
                self.start(ui.ctx(), None, true);
            }
        }
        look::dense(ui);
        ui.add_enabled_ui(self.work.is_none(), |ui| {
            if c.settings != Limits::of(c.unit) {
                ui.horizontal(|ui| {
                    ui.strong("Tolerances changed");
                    if ui.button("Usual tolerances").clicked() {
                        self.start(ui.ctx(), Some(Limits::of(c.unit)), false);
                    }
                });
            }
            if let Some(s) = &mut self.limits {
                tolerances(ui, s, c.unit);
                let set = *s;
                if ui.button("Count again").clicked() {
                    self.start(ui.ctx(), Some(set), false);
                }
            }
        });
        egui::ScrollArea::vertical()
            .id_salt("origins")
            .max_height(104.)
            .show(ui, |ui| {
                origins(ui, &c);
                ui.weak("Second minus first · The inputs are compared by date only.");
                for e in &c.excluded {
                    self.refusal(ui, e);
                }
            });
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
                "HEC-RAS repeats",
            ]
            .map(String::from),
            None,
        );
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("measures")
            .show(ui, |ui| {
                measures(ui, &c, &cols, &mut self.row);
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

    pub(crate) fn copy(&self) -> String {
        let mut text = String::from(
            "Where\tQuantity\tWord\tLargest difference\tUnit\tPlace\tTime 1\tTime 2\tFirst\tSecond\tInside\tOutside\tTolerance\tFlow %\tWet depth\tRepeat distance\tRepeat unit\tLeft out\tReason\n",
        );
        let clean = |s: String| {
            let s = s.replace(['\n', '\r', '\t'], " ");
            if s.trim_start().starts_with(['=', '+', '-', '@']) {
                format!("'{s}")
            } else {
                s
            }
        };
        let c = self.table.as_ref().unwrap();
        for r in &c.rows {
            let mut cells: [String; 19] = Default::default();
            cells[0] = clean(r.kind.to_string());
            cells[1] = r.quantity.to_string();
            cells[2] = word(r);
            cells[4] = r.unit.into();
            match &r.numbers {
                Some(Numbers::Differences(d)) => {
                    if let Some(l) = &d.largest {
                        cells[3] = l.difference.to_string();
                        cells[5] = clean(l.place.to_string());
                        cells[6..8].clone_from_slice(&l.times.map(shown));
                        cells[8..10].clone_from_slice(&l.values.map(|v| v.to_string()));
                    }
                    cells[10] = d.inside.to_string();
                    cells[11] = d.outside.to_string();
                }
                Some(Numbers::Volume(pair)) => {
                    for (i, v) in pair.iter().enumerate() {
                        cells[8 + i] = shown(v.error);
                        cells[4] = clean(v.unit.clone());
                    }
                }
                Some(Numbers::Flooded(f)) => {
                    cells[10] = f.within.to_string();
                    cells[11] = (f.in_one[0].number + f.in_one[1].number - f.within).to_string();
                }
                None => (),
            }
            match r.tolerance {
                Some(v::Tolerance::Fixed(x)) => cells[12] = x.to_string(),
                Some(v::Tolerance::OfLargest { share, least }) => {
                    cells[12] = least.to_string();
                    cells[13] = (share * 100.).to_string();
                }
                None => (),
            }
            cells[14] = shown(r.wet_depth);
            if let Some(s) = &r.repeats {
                cells[15] = s.distance.to_string();
                cells[16] = clean(s.unit.clone());
            }
            cells[17] = missing(r);
            cells[18] = clean(reason(r));
            text += &cells.join("\t");
            text += "\n";
        }
        text
    }
}

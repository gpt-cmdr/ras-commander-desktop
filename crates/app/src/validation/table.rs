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
        k => k.to_string(),
    }
}

fn limit(r: &Row, unit: &str) -> String {
    let u = if r.quantity == v::Quantity::FloodedCells {
        unit
    } else {
        r.unit
    };
    match r.tolerance {
        Some(v::Tolerance::Fixed(n)) => format!("{} {u}", size(n)),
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
    ui.label(r.kind.to_string());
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
    if let Some(reason) = &r.reason {
        ui.label(reason);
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

fn row(ui: &mut Ui, c: &v::Comparison, r: &Row, selected: bool) -> bool {
    let mut clicked = false;
    let row = ui.vertical(|ui| {
        ui.columns(3, |cols| {
            clicked = cols[0]
                .add(egui::Button::selectable(selected, r.quantity.to_string()).wrap())
                .clicked();
            if let Some(w) = r.word {
                cols[0].label(w.to_string());
            }
            let mid = &mut cols[1];
            match &r.numbers {
                Some(Numbers::Differences(d)) => {
                    if let Some(l) = &d.largest {
                        let place = match r.kind {
                            v::Kind::Cells(_) => "cell ",
                            v::Kind::Faces(_) => "face ",
                            _ => "",
                        };
                        short(
                            mid,
                            format!("{} {} · {place}{}", size(l.difference), r.unit, l.place),
                        );
                        short(mid, when(l.times));
                    }
                    cols[2].strong(format!("{} / {}", d.inside, d.outside));
                }
                Some(Numbers::Flooded(f)) => {
                    mid.label(format!("{} wet in both", f.in_both.number));
                    let only = f.in_one[0].number + f.in_one[1].number;
                    mid.label(format!("{only} wet in one"));
                    cols[2].label(format!("{} / {} wet in one", f.within, only - f.within));
                }
                Some(Numbers::Volume(pair)) => {
                    mid.label(format!("1  {}", volume(&pair[0])));
                    cols[2].label(format!("2  {}", volume(&pair[1])));
                }
                None => (),
            }
            if r.tolerance.is_some() {
                cols[2].label(limit(r, c.unit));
            }
            if let Some(n) = r.wet_depth {
                cols[2].label(format!("Wet above {} {}", size(n), c.unit));
            }
        });
        if let Some(s) = &r.repeats {
            short(
                ui,
                format!(
                    "HEC-RAS repeats  {} {}   {}   {}",
                    size(s.distance),
                    s.unit,
                    shown(s.place.as_ref()),
                    when(s.times)
                ),
            );
        }
        let left = missing(r);
        if !left.is_empty() {
            short(ui, left);
        }
        if let Some(reason) = &r.reason {
            short(ui, reason);
        }
    });
    clicked || row.response.interact(egui::Sense::click()).clicked()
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
        let mut why = e.reason.clone();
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
                ui.label(&e.reason);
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
                    short(ui, format!("{}   {}", i + 1, e.name));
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
        egui::ScrollArea::vertical().show(ui, |ui| {
            origins(ui, &c);
            ui.weak("Second minus first · The inputs are compared by date only.");
            for e in &c.excluded {
                self.refusal(ui, e);
            }
            let mut rows: Vec<_> = c.rows.iter().enumerate().collect();
            rows.sort_by_cached_key(|(_, r)| group(r));
            let mut last = String::new();
            for (i, r) in rows {
                let name = group(r);
                if name != last {
                    last = name;
                    ui.add_space(4.);
                    ui.columns(3, |cols| {
                        cols[0]
                            .add(egui::Label::new(look::header(&cols[0], &last)).truncate())
                            .on_hover_text(&last);
                        cols[1].strong("Largest difference");
                        cols[2].strong("Inside / outside");
                        cols[2].weak("Tolerance");
                    });
                }
                ui.separator();
                if row(ui, &c, r, self.row == Some(i)) {
                    self.row = Some(i);
                }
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
            cells[2] = shown(r.word);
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
            cells[18] = clean(shown(r.reason.as_ref()));
            text += &cells.join("\t");
            text += "\n";
        }
        text
    }
}

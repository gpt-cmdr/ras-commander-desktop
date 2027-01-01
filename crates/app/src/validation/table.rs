use super::*;

fn shown<T: ToString>(value: Option<T>) -> String {
    value.map(|v| v.to_string()).unwrap_or_default()
}

pub(super) fn decimal(x: f64) -> String {
    if x == 0. {
        "0".into()
    } else if !(0.0001..1e7).contains(&x.abs()) {
        format!("{x:e}")
    } else {
        x.to_string()
    }
}

pub(super) fn size(x: f64) -> String {
    if x == 0. {
        return "0".into();
    }
    if x != 0. && !(0.0001..1e7).contains(&x.abs()) {
        return format!("{x:.4e}");
    }
    format!("{x:.6}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}

pub(super) fn when([a, b]: [Option<v::Moment>; 2], [first, second]: [&str; 2]) -> String {
    if a == b {
        return shown(a);
    }
    [(first, a), (second, b)]
        .into_iter()
        .filter_map(|(side, t)| t.map(|t| format!("{side} {t}")))
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn place(r: &Row, p: &v::Place) -> String {
    match (&r.kind, p) {
        (v::Kind::Cells(_), v::Place::Number(_)) => format!("cell {p}"),
        (v::Kind::Faces(_), v::Place::Number(_)) => format!("face {p}"),
        _ => p.to_string(),
    }
}

fn location(r: &Row, l: &v::Largest) -> String {
    let time = when(l.times, ["First", "Second"]);
    let mut parts = vec![];
    match &l.place {
        v::Place::Name(p) if p.len() == 3 => {
            parts.push(format!("{}, {}", p[1], p[2]));
            parts.push(time);
            parts.push(p[0].clone());
        }
        _ => {
            parts.push(place(r, &l.place));
            parts.push(time);
        }
    }
    parts.retain(|s| !s.is_empty());
    parts.join(" · ")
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
        Some(v::Tolerance::Fixed(n)) if (n * 1000.).fract() == 0. => number(n, u),
        Some(v::Tolerance::Fixed(n)) => format!("{} {u}", decimal(n)),
        Some(v::Tolerance::OfLargest { share, least }) => {
            format!("{}% (min {} {u})", size(share * 100.), decimal(least))
        }
        None => String::new(),
    }
}

pub(super) fn missing(r: &Row) -> String {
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
    let reversed = match &r.numbers {
        Some(Numbers::Differences(d)) => d.other_way,
        _ => 0,
    };
    let counts = [
        (reversed, "reversed"),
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

fn left_out(r: &Row, unit: &str) -> String {
    let mut note = missing(r);
    if let Some(n) = r.wet_depth {
        if !note.is_empty() {
            note += " · ";
        }
        note += &format!("Wet above {} {unit}", decimal(n));
    }
    note
}

fn short(ui: &mut Ui, text: impl Into<String>) {
    let text = text.into();
    let response = ui.add(egui::Label::new(&text).truncate());
    look::read_as(&response, &text);
    response.on_hover_text(text);
}

fn with_unit(value: &str, unit: &str) -> String {
    let unit = unit.trim().replace("^3", "³").replace("^2", "²");
    if unit.is_empty() {
        format!("{value}, unit not recorded")
    } else if unit.starts_with(|c: char| c.is_ascii_digit()) {
        format!("{value} × {unit}")
    } else {
        format!("{value} {unit}")
    }
}

fn volume(v: &v::Volume) -> String {
    let value = v
        .error
        .map_or_else(|| "not recorded".into(), |e| with_unit(&size(e), &v.unit));
    format!(
        "{value}{}",
        shown(v.percent.map(|p| format!(" ({}%)", size(p))))
    )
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
            shown(s.place.as_ref().map(|p| place(r, p))),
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

pub(super) fn word(r: &Row) -> String {
    match r.word {
        Some(v::Word::SameAsRepeats) => "Within HEC-RAS's own repeats".into(),
        _ => shown(r.word),
    }
}

pub(super) fn reason(r: &Row) -> String {
    let text = r.reason.as_deref().unwrap_or_default();
    // Keep additional explanations (dry cells, short runs, etc.) from the reader.
    if let [a, b] = &r.lacks[..]
        && a.file != b.file
        && a.what == b.what
        && a.why == b.why
        && a.why == v::Why::Unknown
        && text == format!("{a} {b}")
    {
        return format!("Neither result has {}. The reason is unknown.", a.what);
    }
    text.to_owned()
}

fn rounded(x: f64) -> String {
    if x == 0. {
        "0.000".into()
    } else if !(0.001..1e6).contains(&x.abs()) {
        size(x)
    } else {
        format!("{x:.3}")
    }
}

fn number(x: f64, unit: &str) -> String {
    with_unit(&rounded(x), unit)
}

pub(super) fn delta(x: f64, tolerance: f64, unit: &str) -> String {
    let side = x.abs().total_cmp(&tolerance);
    for value in [rounded(x), size(x), decimal(x)] {
        if value.len() <= 12
            && value
                .parse::<f64>()
                .is_ok_and(|n| n.abs().total_cmp(&tolerance) == side)
        {
            return with_unit(&value, unit);
        }
    }
    // The exact value is in the details. Keep a very close call on the correct side.
    let edge = tolerance.copysign(x);
    let bound = rounded(edge);
    if bound.parse::<f64>() == Ok(edge) {
        let sign = if x > edge { ">" } else { "<" };
        return format!("{sign} {bound} {unit}");
    }
    // For a limit with many digits, use a strict bound on the value itself.
    let bound = format!("{x:.5e}");
    let sign = if bound.parse::<f64>().is_ok_and(|b| x > b) {
        ">"
    } else {
        "<"
    };
    format!("{sign} {bound} {unit}")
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

fn fact<T: std::fmt::Display>(value: &Fact<T>) -> String {
    match value {
        Known(x) => x.to_string(),
        Fact::Unknown => "not known".into(),
        Fact::NotListed => "none in log".into(),
        Fact::Unreadable => "unreadable".into(),
        Fact::NotApplicable => "–".into(),
        _ => "not recorded".into(),
    }
}

fn origin(ui: &mut Ui, run: &v::Run) {
    macro_rules! list { ($($name:literal:$field:ident),*) => {$(
        if run.$field!=Fact::NotApplicable { ui.label(format!("{}  {}",$name,fact(&run.$field))); }
    )*} }
    list!("Program":program,"Version":version,"Solver":solver,"Requested":requested_solver,"Cores":cores,"Device":device,"Started (local)":started_local,"Started (UTC)":started_utc,"Computation (s)":computation_seconds,"Total (s)":wall_seconds,"Rules":rules,"Rain factor":rain_scale,"Unstable":unstable,"First instability":log_instability,"Steps redone":steps_redone,"Not converged":steps_not_converged);
    for (name, value) in [
        ("Slim", run.slim),
        ("Follow HEC-RAS exactly", run.follow_ras),
        ("Other rules allowed", run.rules_allowed),
        ("Finished", run.finished),
    ] {
        let word = match value {
            Known(true) => "Yes".into(),
            Known(false) => "No".into(),
            Fact::NotApplicable => continue,
            _ => fact(&value),
        };
        ui.label(format!("{name}  {word}"));
    }
    match &run.permissions {
        Known(p) if !p.is_empty() => {
            ui.label(format!("Permissions  {}", p.join(", ")));
        }
        Fact::Unreadable => {
            ui.label("Permissions unreadable");
        }
        Fact::Unknown => {
            ui.label("Permissions not known");
        }
        _ => (),
    }
    for line in errors(run) {
        ui.label(line);
    }
}

fn errors(run: &v::Run) -> Vec<String> {
    [
        ("Cell", run.cell_error),
        ("Cross section", run.cross_section_error),
        ("Storage area", run.storage_area_error),
    ]
    .into_iter()
    .filter_map(|(name, error)| {
        let value = match error {
            Known(d) => format!("{} {}", size(d.value), d.unit.unwrap_or("unit unknown")),
            Fact::Unknown => "not known".into(),
            Fact::Unreadable => "unreadable".into(),
            _ => return None,
        };
        Some(format!("{name} water surface error {value}"))
    })
    .collect()
}

fn release(s: &str) -> &str {
    if s == "7.0" { "7.0.2" } else { s }
}
pub(super) fn versions(h: &str, s: &str) -> Option<String> {
    (!h.is_empty() && !s.is_empty() && h != release(s))
        .then(|| format!("Different versions: HEC-RAS {h}, solver as {}", release(s)))
}
pub(super) fn summary(c: &v::Comparison, i: usize) -> String {
    use v::RecordIssue::*;
    let origin = &c.files[i].origin;
    let file = &origin.file;
    let record = origin.record.as_ref().ok();
    macro_rules! field {
        ($key:ident) => {
            match (&file.$key, record) {
                (Fact::Missing | Fact::NotApplicable, Some(r)) => &r.$key,
                (value, _) => value,
            }
        };
    }
    let program = match field!(program) {
        Known(name) => name.to_string(),
        value => format!("Program {}", fact(value)),
    };
    let mut parts = vec![match field!(version) {
        Known(version) => format!("{program} {version}"),
        Fact::Missing | Fact::NotApplicable => program,
        value => format!("{program} · Version {}", fact(value)),
    }];
    if !matches!(field!(solver), Fact::NotApplicable) {
        parts.push(match field!(solver) {
            Fact::Missing => "Solver not recorded".into(),
            s => fact(s),
        });
    }
    if let Known(v) = field!(rules) {
        parts.push(format!("as {}", release(v)))
    }
    let early = c
        .windows
        .get(i)
        .is_some_and(|w| w.is_some_and(|w| w.ended_early));
    let mut ended = early;
    let mut finished = false;
    for run in std::iter::once(file).chain(record) {
        ended |= run.finished == Known(false);
        finished |= run.finished == Known(true);
        let mut add = |s: String| {
            if !parts.contains(&s) {
                parts.push(s)
            }
        };
        for stamp in [run.unstable, run.log_instability] {
            match stamp {
                Known(t) => add(format!("Unstable at {t}")),
                Fact::Unknown | Fact::Unreadable => {
                    add(format!("Instability time {}", fact(&stamp)))
                }
                _ => (),
            }
        }
        for (n, what) in [
            (run.steps_redone, "steps redone"),
            (run.steps_not_converged, "not converged"),
        ] {
            match n {
                Known(count) if count > 0 => add(format!("{count} {what}")),
                Fact::Unknown | Fact::Unreadable => add(format!("{what} {}", fact(&n))),
                _ => (),
            }
        }
        for error in errors(run) {
            add(error);
        }
    }
    parts.push(if ended {
        "Ended early".into()
    } else if finished {
        "Finished".into()
    } else {
        format!("Finish {}", fact(field!(finished)))
    });
    if let Err(issue) = origin.record {
        parts.push(
            match issue {
                Absent => "As found",
                Unverified => "Run record not matched to this file",
                Unreadable => "Run record unreadable",
                UnknownSchema => "Run record version not recognised",
                Hash(_) => "Run record could not be verified",
            }
            .into(),
        );
    }
    parts.join(" · ")
}

pub(super) fn side(i: usize) -> String {
    match i {
        0 => "First".into(),
        1 => "Second".into(),
        _ => format!("Repeat {}", i - 1),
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
                    origin(ui, run);
                    // Only a 2D plan records the choice, even if its result has no cell errors.
                    if hec(f)
                        && let Some(on) = f.origin.record.as_ref().ok().and_then(|r| r.mesh_kept)
                    {
                        ui.label(steps::mesh_line(on));
                    }
                    match &f.origin.record {
                        Ok(r) => {
                            ui.strong("Run record");
                            origin(ui, r);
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
    pub(super) fn why(&self, e: &v::Refused) -> String {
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
                format!("{}, {}", r.name, r.when)
            };
            why = why.replace(&*r.path.to_string_lossy(), &side);
        }
        why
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
            ui.horizontal(|ui| {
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
                if ui.button("Copy").clicked() {
                    ui.ctx().copy_text(self.copy());
                }
                ui.add_enabled_ui(self.work.is_none(), |ui| {
                    if ui.button("Check files").clicked() {
                        self.start(ui.ctx(), None, true);
                    }
                    if ui.button("Tolerances").clicked() {
                        self.missing.disarm();
                        self.edit = Editor::default();
                        self.limits = if self.limits.is_some() {
                            None
                        } else {
                            Some(c.settings)
                        };
                    }
                });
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
        if let Known(h) = &c.files[0].origin.file.version {
            let other = &c.files[1].origin;
            let rules = other.record.as_ref().map_or(other.file.rules, |r| r.rules);
            if hec(&c.files[0])
                && let Known(s) = rules
                && let Some(line) = versions(h, s)
            {
                ui.add_space(4.);
                ui.small(line);
            }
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
                .max_height((ui.available_height() * 0.42).max(90.))
                .show(ui, |ui| {
                    origins(ui, &c);
                    ui.weak("Second minus first");
                    for e in self
                        .entries
                        .iter()
                        .filter(|e| c.files.iter().any(|f| f.path == e.path))
                    {
                        if let Some(note) = &e.note {
                            ui.small(format!("{} · {note}", e.name));
                        }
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
            self.compact = height - self.header_height < 410.;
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
                if c.files
                    .iter()
                    .any(|f| !hec(f) && self.missing.prepared.as_ref() != Some(&f.path))
                {
                    ui.small(
                "Whether the solver's prepared files belong to these inputs is known by date only.",
            );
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

//! The words and numbers of a comparison, written once: the page and its report show the same.
use super::{
    Comparison, Distance, Fact, Fact::Known, Kind, Largest, Moment, Numbers, Place, Quantity,
    RecordIssue, Row, Run, Settings, Tolerance, Volume, Why, Word,
};
use serde_json::Value;

/// What the page says of a comparison whose files aren't what they were.
pub const OLD: &str = "Out of date";
pub const EDITED: &str = "The plan was edited since the project was read.";

fn shown<T: ToString>(value: Option<T>) -> String {
    value.map(|v| v.to_string()).unwrap_or_default()
}

pub fn decimal(x: f64) -> String {
    if x == 0. {
        "0".into()
    } else if !(0.0001..1e7).contains(&x.abs()) {
        format!("{x:e}")
    } else {
        x.to_string()
    }
}

pub fn size(x: f64) -> String {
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

pub fn when([a, b]: [Option<Moment>; 2], [first, second]: [&str; 2]) -> String {
    if a == b {
        return shown(a);
    }
    [(first, a), (second, b)]
        .into_iter()
        .filter_map(|(side, t)| t.map(|t| format!("{side} {t}")))
        .collect::<Vec<_>>()
        .join(" · ")
}

pub fn place(r: &Row, p: &Place) -> String {
    match (&r.kind, p) {
        (Kind::Cells(_), Place::Number(_)) => format!("cell {p}"),
        (Kind::Faces(_), Place::Number(_)) => format!("face {p}"),
        _ => p.to_string(),
    }
}

pub fn location(r: &Row, l: &Largest) -> String {
    let time = when(l.times, ["First", "Second"]);
    let mut parts = vec![];
    match &l.place {
        Place::Name(p) if p.len() == 3 => {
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

/// What a row is counted against, and its unit where that can stand in the head of a column.
pub fn limit_parts<'a>(r: &'a Row, unit: &'a str) -> (String, &'a str) {
    let u = if r.quantity == Quantity::FloodedCells {
        unit
    } else {
        r.unit
    };
    match r.tolerance {
        Some(Tolerance::Fixed(n)) if (n * 1000.).fract() == 0. => (rounded(n), u),
        Some(Tolerance::Fixed(n)) => (decimal(n), u),
        Some(Tolerance::OfLargest { share, least }) => {
            let share = size(share * 100.);
            (format!("{share}% (min {} {u})", decimal(least)), "")
        }
        None => Default::default(),
    }
}

pub fn limit(r: &Row, unit: &str) -> String {
    match limit_parts(r, unit) {
        (text, "") => text,
        (text, unit) => with_unit(&text, unit),
    }
}

pub fn missing(r: &Row) -> String {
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

/// How many values are outside, if any were compared. With none of them, only a number that one of the
/// results doesn't have can make a row differ.
pub fn outside(r: &Row) -> Option<String> {
    let (outside, missing) = match &r.numbers {
        _ if r.word == Some(Word::NotCompared) => return None,
        Some(Numbers::Differences(d)) => (d.outside, d.missing),
        Some(Numbers::Flooded(f)) => (f.outside(), f.missing),
        _ => return None,
    };
    Some(match missing[0] + missing[1] {
        n if n > 0 && outside == 0 => format!("0, {n} missing"),
        _ => outside.to_string(),
    })
}

pub fn left_out(r: &Row, unit: &str) -> String {
    let mut note = missing(r);
    if let Some(n) = r.wet_depth {
        if !note.is_empty() {
            note += " · ";
        }
        note += &format!("Wet above {} {unit}", decimal(n));
    }
    note
}

pub fn with_unit(value: &str, unit: &str) -> String {
    let unit = unit.trim().replace("^3", "³").replace("^2", "²");
    if unit.is_empty() {
        format!("{value}, unit not recorded")
    } else if unit == NO_UNIT {
        format!("{value}, {NO_UNIT}")
    } else if unit.starts_with(|c: char| c.is_ascii_digit()) {
        format!("{value} × {unit}")
    } else {
        format!("{value} {unit}")
    }
}

pub fn volume(v: &Volume) -> String {
    let value = v
        .error
        .map_or_else(|| "not recorded".into(), |e| with_unit(&size(e), &v.unit));
    format!(
        "{value}{}",
        shown(v.percent.map(|p| format!(" ({}%)", size(p))))
    )
}

pub fn word(r: &Row) -> String {
    shown(r.word)
}

pub fn reason(r: &Row) -> String {
    let text = r.reason.as_deref().unwrap_or_default();
    // Keep additional explanations (dry cells, short runs, etc.) from the reader.
    if let [a, b] = &r.lacks[..]
        && a.file != b.file
        && a.what == b.what
        && a.why == b.why
        && a.why == Why::Unknown
        && text == format!("{a} {b}")
    {
        return format!("Neither result has {}. The reason is unknown.", a.what);
    }
    text.to_owned()
}

pub fn rounded(x: f64) -> String {
    if x == 0. {
        "0.000".into()
    } else if !(0.001..1e6).contains(&x.abs()) {
        size(x)
    } else {
        format!("{x:.3}")
    }
}

pub fn number(x: f64, unit: &str) -> String {
    with_unit(&rounded(x), unit)
}

pub fn delta(x: f64, tolerance: f64, unit: &str) -> String {
    with_unit(&change(x, tolerance), unit)
}

/// A difference as short as it can be without changing sides of its tolerance.
pub fn change(x: f64, tolerance: f64) -> String {
    let side = x.abs().total_cmp(&tolerance);
    for value in [rounded(x), size(x), decimal(x)] {
        if value.len() <= 12
            && value
                .parse::<f64>()
                .is_ok_and(|n| n.abs().total_cmp(&tolerance) == side)
        {
            return value;
        }
    }
    // The exact value is in the details. Keep a very close call on the correct side.
    let edge = tolerance.copysign(x);
    let bound = rounded(edge);
    if bound.parse::<f64>() == Ok(edge) {
        let sign = if x > edge { ">" } else { "<" };
        return format!("{sign} {bound}");
    }
    // For a limit with many digits, use a strict bound on the value itself.
    let bound = format!("{x:.5e}");
    let sign = if bound.parse::<f64>().is_ok_and(|b| x > b) {
        ">"
    } else {
        "<"
    };
    format!("{sign} {bound}")
}

pub fn fact<T: std::fmt::Display>(value: &Fact<T>) -> String {
    match value {
        Known(x) => x.to_string(),
        Fact::Unknown => "not known".into(),
        Fact::NotListed => "none in log".into(),
        Fact::Unreadable => "unreadable".into(),
        Fact::NotApplicable => "–".into(),
        _ => "not recorded".into(),
    }
}

pub fn errors(run: &Run) -> Vec<String> {
    water_surface_errors(run)
        .into_iter()
        .filter_map(|(name, error)| {
            let value = match error {
                Known(d) => format!("{} {}", size(d.value), d.unit.unwrap_or("unit unknown")),
                Fact::Unknown => "not known".into(),
                Fact::Unreadable => "unreadable".into(),
                _ => return None,
            };
            Some(format!("{name} {value}"))
        })
        .collect()
}

pub fn summary(c: &Comparison, i: usize) -> String {
    told(c, i).concat().join(" · ")
}

fn release(s: &str) -> &str {
    if s == "7.0" { "7.0.2" } else { s }
}

pub fn versions(h: &str, s: &str) -> Option<String> {
    (!h.is_empty() && !s.is_empty() && h != release(s))
        .then(|| format!("Different versions: HEC-RAS {h}, solver as {}", release(s)))
}

/// What made a result, and what has to be known of its run before any number is read.
pub fn brief(c: &Comparison, i: usize) -> String {
    let [mut parts, run] = told(c, i);
    let bad = |s: &String| s.starts_with("Unstable at") || s == "Ended early";
    parts.extend(run.into_iter().filter(bad));
    parts.join(" · ")
}

/// What made a result, and how its run went.
fn told(c: &Comparison, i: usize) -> [Vec<String>; 2] {
    use RecordIssue::*;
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
    let made = std::mem::take(&mut parts);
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
    [made, parts]
}

pub fn side(i: usize) -> String {
    match i {
        0 => "First".into(),
        1 => "Second".into(),
        _ => format!("Repeat {}", i - 1),
    }
}

/// One line of what a file or a record says about its run.
pub struct Said {
    pub name: &'static str,
    pub value: Fact<Value>,
    pub unit: Option<&'static str>,
}

impl Said {
    pub fn text(&self) -> String {
        let text = match &self.value {
            Known(Value::Bool(true)) => "Yes".into(),
            Known(Value::Bool(false)) => "No".into(),
            Known(Value::String(s)) => s.clone(),
            Known(Value::Number(n)) => match n.as_u64() {
                Some(n) => n.to_string(),
                // The errors are rounded as in the summary. Seconds are given as they are.
                None if self.unit.is_some() => size(n.as_f64().unwrap_or(f64::NAN)),
                None => n.as_f64().unwrap_or(f64::NAN).to_string(),
            },
            other => fact(other),
        };
        match self.unit {
            Some(unit) if matches!(self.value, Known(_)) => format!("{text} {unit}"),
            _ => text,
        }
    }
}

/// The mesh choice belongs to the run, even if the plan has changed since.
pub fn mesh_line(on: bool) -> &'static str {
    if on {
        "Keep the 2D mesh: on"
    } else {
        "Keep the 2D mesh: off"
    }
}

pub fn mesh_of(file: &super::ResultFile) -> Option<&'static str> {
    file.origin.record.as_ref().ok()?.mesh_kept.map(mesh_line)
}

/// Where a result comes from and how its run went. What can't apply to it is left out.
pub fn origin(run: &Run) -> Vec<Said> {
    let mut all = Vec::new();
    let mut add = |name, value: Fact<Value>, unit| {
        if value != Fact::NotApplicable {
            all.push(Said { name, value, unit });
        }
    };
    macro_rules! list { ($($name:literal: $field:ident),* $(,)?) => {$(
        add($name, run.$field.clone().map(Value::from), None);
    )*} }
    macro_rules! times { ($($name:literal: $field:ident),* $(,)?) => {$(
        add($name, run.$field.map(|t: Moment| t.to_string().into()), None);
    )*} }
    list!("Program": program, "Version": version, "Solver": solver, "Requested": requested_solver,
        "Cores": cores, "Device": device);
    times!("Started (local)": started_local, "Started (UTC)": started_utc);
    list!("Computation (s)": computation_seconds, "Total (s)": wall_seconds, "Rules": rules,
        "Rain factor": rain_scale);
    times!("Unstable": unstable, "First instability": log_instability);
    list!("Steps redone": steps_redone, "Not converged": steps_not_converged, "Slim": slim,
        "Follow HEC-RAS exactly": follow_ras, "Other rules allowed": rules_allowed,
        "Finished": finished);
    if !matches!(&run.permissions, Fact::Missing | Known(_))
        || matches!(&run.permissions, Known(p) if !p.is_empty())
    {
        let all = run.permissions.clone().map(|p| p.join(", ").into());
        add("Permissions", all, None);
    }
    for (name, error) in water_surface_errors(run) {
        if error != Fact::Missing && error != Fact::NotListed {
            let unit = match error {
                Known(d) => Some(d.unit.unwrap_or("unit unknown")),
                _ => None,
            };
            add(name, error.map(|d| d.value.into()), unit);
        }
    }
    all
}

fn water_surface_errors(run: &Run) -> [(&'static str, Fact<Distance>); 3] {
    [
        ("Cell water surface error", run.cell_error),
        ("Cross section water surface error", run.cross_section_error),
        ("Storage area water surface error", run.storage_area_error),
    ]
}

/// One of the numbers that the differences are counted against.
pub struct Limit {
    pub name: &'static str,
    pub unit: String,
    /// `None` for one mapping output interval.
    pub used: Option<f64>,
    pub usual: Option<f64>,
}

impl Limit {
    pub fn changed(&self) -> bool {
        self.used != self.usual
    }

    pub fn text(&self, value: Option<f64>) -> String {
        match value {
            None => "one mapping interval".into(),
            Some(x) if self.unit == SHARE => format!("{}%", size(x * 100.)),
            Some(x) => format!("{} {}", decimal(x), self.unit),
        }
    }
}

/// The unit of the tolerance of a flow.
pub const SHARE: &str = "share of the largest flow at the place";

pub fn limits(c: &Comparison) -> [Limit; 6] {
    let (s, usual, u) = (c.settings, Settings::of(c.unit), c.unit);
    let one = |name, unit: String, get: fn(&Settings) -> Option<f64>| Limit {
        name,
        unit,
        used: get(&s),
        usual: get(&usual),
    };
    [
        one("Water surface", u.into(), |s| Some(s.water_surface)),
        one("Velocity", format!("{u}/s"), |s| Some(s.velocity)),
        one("Flow", SHARE.into(), |s| Some(s.flow_share)),
        one("Minimum flow tolerance", format!("{u}³/s"), |s| {
            Some(s.flow_least)
        }),
        one("Peak time", "s".into(), |s| s.highest_flow_time),
        one("Wet depth", u.into(), |s| Some(s.wet_depth)),
    ]
}

const NO_UNIT: &str = "unit not known";

/// The unit of a volume for a report: one that HEC-RAS or the engine writes, or none. Anything can stand in
/// its place in a file, and a report goes to other people.
pub(super) fn volume_unit(unit: &str) -> &'static str {
    let known = ["", "Acre Feet", "Acre-Feet", "acre-ft", "1000 m^3"];
    let unit = unit.trim();
    known.into_iter().find(|u| *u == unit).unwrap_or(NO_UNIT)
}

/// A unit as a file names it. It can be a power or a count, and it can be missing.
pub fn plain_unit(unit: &str) -> String {
    let unit = unit.trim().replace("^3", "³").replace("^2", "²");
    match unit.is_empty() {
        true => "not recorded".into(),
        false => unit,
    }
}

/// One of HEC-RAS's runs, counted as in [`super::Spread`].
pub fn run(i: usize) -> String {
    match i {
        0 => side(0),
        i => side(i + 1),
    }
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut all, b| {
        let _ = write!(all, "{b:02x}");
        all
    })
}

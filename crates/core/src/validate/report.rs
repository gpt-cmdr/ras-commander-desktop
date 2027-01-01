//! A comparison as two files: a page that any browser shows without internet, and the same numbers for
//! programs (rule 2.11). Both are made from one copy of the comparison, without what is private.
use super::words::{self, Said, side};
use super::{
    Comparison, Differences, Fact, Flooded, Kind, Lack, Largest, LeftOut, Moment, Numbers, Place,
    Quantity, Refused, ResultFile, Row, Spread, TABLE, Tolerance, Volume, Word,
};
use crate::attempt;
use crate::snapshots::private_lines;
use serde::Serialize;
use serde_json::Value;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

mod html;

/// The name of the JSON file's structure, by which a report of this program is known again.
pub const FORMAT: &str = "RAS Commander Desktop comparison";
/// Its version. It grows when something in it gets another meaning or goes away.
pub const VERSION: u32 = 1;

/// What a report says beside the comparison.
#[derive(Debug, Clone, Default)]
pub struct About {
    pub project: String,
    /// The project's own file.
    pub file: PathBuf,
    pub plan: String,
    pub title: String,
    pub saved: String,
    pub version: String,
    /// What is no longer as it was, or couldn't be checked. Empty if nothing has changed.
    pub status: Vec<String>,
    /// `None` if it couldn't be checked.
    pub out_of_date: Option<bool>,
    /// What the page calls a result in place of its path.
    pub names: Vec<(PathBuf, String)>,
    /// Whether the project's folder and the places of the results are named.
    pub folders: bool,
}

/// The picture of the map, and what is on it.
#[derive(Debug, Clone, Default)]
pub struct Picture {
    pub png: Vec<u8>,
    /// The row of the comparison, and its time if the row is over time.
    pub row: usize,
    pub time: Option<Moment>,
    /// Whether the largest difference is marked.
    pub marked: bool,
    /// Colours with their meaning.
    pub key: Vec<(Vec<[u8; 3]>, String)>,
    /// What the map says about itself.
    pub notes: Vec<String>,
    /// Who made the background, if there is one.
    pub credit: Option<String>,
}

/// Both files, ready to be written.
pub struct Report {
    pub html: String,
    pub json: String,
}

/// `marks` are the pictures of the program and of its maker.
pub fn make(
    c: &Comparison,
    about: &About,
    picture: Result<&Picture, &str>,
    marks: [&[u8]; 2],
) -> Report {
    let (c, about, picture) = private(c, about, picture);
    let picture = picture.as_ref().map_err(String::as_str);
    let mut json = serde_json::to_string_pretty(&structure(&c, &about, picture))
        .expect("the structure has only texts and numbers");
    json.push('\n');
    let html = html::page(&c, &about, picture, marks);
    Report { html, json }
}

// What is private. Everything that either file says comes through here once. The structures are taken apart
// field by field, so that a new text in one of them can't be forgotten.

fn private(
    c: &Comparison,
    about: &About,
    picture: Result<&Picture, &str>,
) -> (Comparison, About, Result<Picture, String>) {
    let folder = about.file.parent().unwrap_or(Path::new(""));
    let roots: Vec<_> = c.files.iter().filter_map(|f| f.path.parent()).collect();
    let clean = |text: &str| {
        let mut text = text.to_owned();
        for (path, name) in &about.names {
            text = text.replace(&*path.to_string_lossy(), name);
        }
        private_lines(folder, &roots, &text).join("\n")
    };
    // A name in a model stays as it is unless it holds a path. Somebody's river can have their name.
    let name = |text: &str| match crate::snapshots::holds_path(text) {
        true => clean(text),
        false => text.to_owned(),
    };
    let place = |p: &Place| match p {
        Place::Number(n) => Place::Number(*n),
        Place::Name(parts) => Place::Name(parts.iter().map(|p| name(p)).collect()),
    };
    let kind = |k: &Kind| match k {
        Kind::Cells(a) => Kind::Cells(name(a)),
        Kind::Faces(a) => Kind::Faces(name(a)),
        Kind::Area(a) => Kind::Area(name(a)),
        Kind::CrossSections
        | Kind::StorageAreas
        | Kind::ReferenceLines
        | Kind::BoundaryLines
        | Kind::WholeModel => k.clone(),
    };
    let refused = |r: &Refused| {
        let Refused { reason, detail } = r;
        Refused {
            reason: clean(reason),
            detail: detail.as_deref().map(clean),
        }
    };
    let numbers = |n: &Numbers| match n {
        Numbers::Differences(d) => Numbers::Differences(Differences {
            largest: d.largest.as_ref().map(|l| Largest {
                place: place(&l.place),
                ..*l
            }),
            ..*d
        }),
        Numbers::Flooded(f) => Numbers::Flooded(f.clone()),
        Numbers::Volume(pair) => Numbers::Volume(pair.each_ref().map(|v| Volume {
            unit: name(&v.unit),
            ..*v
        })),
    };
    let row = |r: &Row| {
        let Row {
            repeats,
            quantity,
            kind: k,
            unit,
            tolerance,
            wet_depth,
            numbers: n,
            left_out: LeftOut { places, times },
            lacks,
            word,
            reason,
            detail,
        } = r;
        Row {
            repeats: repeats.as_ref().map(|s| Spread {
                unit: name(&s.unit),
                place: s.place.as_ref().map(place),
                ..*s
            }),
            quantity: *quantity,
            kind: kind(k),
            unit,
            tolerance: *tolerance,
            wet_depth: *wet_depth,
            numbers: n.as_ref().map(numbers),
            left_out: LeftOut {
                places: places.each_ref().map(|all| all.iter().map(place).collect()),
                times: *times,
            },
            lacks: lacks
                .iter()
                .map(|l| Lack {
                    what: name(&l.what),
                    ..*l
                })
                .collect(),
            word: *word,
            reason: reason.as_deref().map(clean),
            detail: detail.as_deref().map(clean),
        }
    };
    let Comparison {
        files,
        excluded,
        unit,
        settings,
        windows,
        times_left_out,
        rows,
        not_in_model,
        not_built,
    } = c;
    let c = Comparison {
        // What a result says of its run has no free text: see `origin`.
        files: files
            .iter()
            .map(|f| ResultFile {
                path: match about.folders {
                    true => f.path.clone(),
                    false => f.path.file_name().unwrap_or_default().into(),
                },
                ..f.clone()
            })
            .collect(),
        excluded: excluded.iter().map(refused).collect(),
        unit,
        settings: *settings,
        windows: *windows,
        times_left_out: times_left_out.clone(),
        rows: rows.iter().map(row).collect(),
        not_in_model: not_in_model.clone(),
        not_built: not_built.clone(),
    };
    let picture = match picture {
        Ok(p) => Ok(Picture {
            notes: p.notes.iter().map(|n| clean(n)).collect(),
            ..p.clone()
        }),
        Err(why) => Err(clean(why)),
    };
    let About {
        project,
        file,
        plan,
        title,
        saved,
        version,
        status,
        out_of_date,
        names: _,
        folders,
    } = about;
    let about = About {
        project: name(project),
        file: match folders {
            true => file.clone(),
            false => file.file_name().unwrap_or_default().into(),
        },
        plan: name(plan),
        title: name(title),
        saved: saved.clone(),
        version: version.clone(),
        status: status.iter().map(|s| clean(s)).collect(),
        out_of_date: *out_of_date,
        names: Vec::new(),
        folders: *folders,
    };
    (c, about, picture)
}

// The structure of the JSON file. An agent's answer can be the same one.

#[derive(Serialize)]
pub struct Structure {
    format: &'static str,
    format_version: u32,
    /// Of the table of rows in the rules.
    table_version: u32,
    program: Program,
    saved: String,
    project: Project,
    plan: Plan,
    out_of_date: Option<bool>,
    status: Vec<String>,
    difference: &'static str,
    length_unit: &'static str,
    results: Vec<Side>,
    repeats_left_out: Vec<Why>,
    tolerances: Vec<Limit>,
    rows: Vec<RowOf>,
    times_only_in: [Vec<String>; 2],
    not_in_this_model: Vec<String>,
    not_compared_not_built_yet: Vec<&'static str>,
    picture: PictureOf,
}

#[derive(Serialize)]
struct Program {
    name: &'static str,
    version: String,
}

#[derive(Serialize)]
struct Project {
    title: String,
    file: String,
    folder: Option<String>,
}

#[derive(Serialize)]
struct Plan {
    number: String,
    title: String,
}

/// A number with its unit, or why there is none.
#[derive(Serialize)]
struct Number {
    value: Option<f64>,
    unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Serialize)]
struct Why {
    reason: String,
    detail: Option<String>,
}

#[derive(Serialize)]
struct Side {
    which: String,
    summary: String,
    file: String,
    folder: Option<String>,
    bytes: u64,
    modified: String,
    sha256: String,
    model_time: Option<Window>,
    from_the_file: Vec<FactOf>,
    /// Empty if there is no record that belongs to this file. The summary says so.
    from_the_run_record: Vec<FactOf>,
}

#[derive(Serialize)]
struct Window {
    start: String,
    end: String,
    ended_early: bool,
}

#[derive(Serialize)]
struct FactOf {
    name: &'static str,
    value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Serialize)]
struct Limit {
    name: &'static str,
    used: Number,
    usual: Number,
    changed: bool,
}

#[derive(Serialize)]
struct RowOf {
    quantity: String,
    place_kind: String,
    area: Option<String>,
    /// None for a volume error, which has no word.
    word: Option<String>,
    reason: Option<String>,
    detail: Option<String>,
    tolerance: Option<Against>,
    wet_depth: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    differences: Option<DifferencesOf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    flooded: Option<FloodedOf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    volume_error: Option<[VolumeOf; 2]>,
    hec_ras_runs_apart: Option<Apart>,
    times_left_out: [usize; 2],
    places_only_in: [Vec<String>; 2],
    lacks: Vec<String>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Against {
    Fixed(Number),
    Share {
        share_of_largest_flow: f64,
        least: Number,
    },
}

#[derive(Serialize)]
struct DifferencesOf {
    values: u64,
    places: u64,
    equal: u64,
    inside: u64,
    outside: u64,
    largest: Option<LargestOf>,
    mean: Number,
    size_99_percent: Number,
    missing_in_first: u64,
    missing_in_second: u64,
    missing_in_both: u64,
    dry_in_both: u64,
    too_shallow: u64,
    wet_in_one: u64,
    reversed: u64,
}

#[derive(Serialize)]
struct LargestOf {
    place: String,
    times: [Option<String>; 2],
    first: Number,
    second: Number,
    difference: Number,
    tolerance_here: Number,
}

#[derive(Serialize)]
struct CellsOf {
    cells: u64,
    area: Number,
}

#[derive(Serialize)]
struct FloodedOf {
    in_both: CellsOf,
    first_only: CellsOf,
    second_only: CellsOf,
    in_neither: u64,
    inside: u64,
    outside: u64,
    missing_in_first: u64,
    missing_in_second: u64,
    missing_in_both: u64,
}

#[derive(Serialize)]
struct VolumeOf {
    error: Number,
    percent: Number,
}

#[derive(Serialize)]
struct Apart {
    distance: Number,
    place: Option<String>,
    low_run: String,
    low_run_time: Option<String>,
    high_run: String,
    high_run_time: Option<String>,
}

#[derive(Serialize)]
struct PictureOf {
    /// Which of the rows, counted from zero.
    row: Option<usize>,
    time: Option<String>,
    largest_difference_marked: bool,
    text: String,
}

const NO_VALUE: &str = "No value was compared.";

fn number(value: Option<f64>, unit: impl Into<String>, why: &str) -> Number {
    // Zero has no sign anywhere else.
    let value = value.filter(|v| v.is_finite()).map(|v| v + 0.);
    Number {
        value,
        unit: unit.into(),
        reason: value.is_none().then(|| why.to_owned()),
    }
}

/// A number that can't be told only if it is too large for the computer.
fn told(value: f64, unit: impl Into<String>) -> Number {
    number(Some(value), unit, "The number is too large to be kept.")
}

fn time(t: Option<Moment>) -> Option<String> {
    t.map(|t| t.to_string())
}

fn facts(run: &super::Run) -> Vec<FactOf> {
    let of = |s: Said| {
        let reason = (!matches!(s.value, Fact::Known(_))).then(|| s.text());
        FactOf {
            name: s.name,
            unit: s.unit,
            reason,
            value: match s.value {
                Fact::Known(v) => Some(v),
                _ => None,
            },
        }
    };
    words::origin(run).into_iter().map(of).collect()
}

fn structure(c: &Comparison, about: &About, picture: Result<&Picture, &str>) -> Structure {
    let split = |path: &Path| {
        let folder = about.folders.then(|| path.parent()).flatten();
        let name = path.file_name().unwrap_or_default();
        (
            name.to_string_lossy().into_owned(),
            folder.map(|f| f.display().to_string()),
        )
    };
    let (file, folder) = split(&about.file);
    let results = c.files.iter().enumerate().map(|(i, f)| {
        let (file, folder) = split(&f.path);
        Side {
            which: side(i),
            summary: words::summary(c, i),
            file,
            folder,
            bytes: f.length,
            modified: crate::solvers::local_date(f.modified),
            sha256: words::hex(&f.sha256),
            model_time: c.windows.get(i).copied().flatten().map(|w| Window {
                start: w.start.to_string(),
                end: w.end.to_string(),
                ended_early: w.ended_early,
            }),
            from_the_file: facts(&f.origin.file),
            from_the_run_record: f.origin.record.as_ref().map_or_else(|_| Vec::new(), facts),
        }
    });
    let limits = words::limits(c).into_iter().map(|l| {
        let of = |value| number(value, l.unit.clone(), "One mapping output interval.");
        Limit {
            name: l.name,
            used: of(l.used),
            usual: of(l.usual),
            changed: l.changed(),
        }
    });
    Structure {
        format: FORMAT,
        format_version: VERSION,
        table_version: TABLE,
        program: Program {
            name: "RAS Commander Desktop",
            version: about.version.clone(),
        },
        saved: about.saved.clone(),
        project: Project {
            title: about.project.clone(),
            file,
            folder,
        },
        plan: Plan {
            number: about.plan.clone(),
            title: about.title.clone(),
        },
        out_of_date: about.out_of_date,
        status: about.status.clone(),
        difference: "second minus first",
        length_unit: c.unit,
        results: results.collect(),
        repeats_left_out: c
            .excluded
            .iter()
            .map(|e| Why {
                reason: e.reason.clone(),
                detail: e.detail.clone(),
            })
            .collect(),
        tolerances: limits.collect(),
        rows: c.rows.iter().map(|r| row(c, r)).collect(),
        times_only_in: c
            .times_left_out
            .each_ref()
            .map(|all| all.iter().map(ToString::to_string).collect()),
        not_in_this_model: c.not_in_model.clone(),
        not_compared_not_built_yet: c.not_built.clone(),
        picture: PictureOf {
            row: picture.ok().map(|p| p.row),
            time: picture.ok().and_then(|p| time(p.time)),
            largest_difference_marked: picture.is_ok_and(|p| p.marked),
            text: match picture {
                Ok(p) => shown(c, p),
                Err(why) => no_map(why),
            },
        },
    }
}

fn row(c: &Comparison, r: &Row) -> RowOf {
    let u = r.unit;
    let area = match &r.kind {
        Kind::Cells(a) | Kind::Faces(a) | Kind::Area(a) => Some(a.clone()),
        _ => None,
    };
    let cells = |n: super::Cells| CellsOf {
        cells: n.number,
        area: told(n.area, u),
    };
    let mut of = RowOf {
        quantity: r.quantity.to_string(),
        place_kind: r.kind.to_string(),
        area,
        word: r.word.map(|w| w.to_string()),
        reason: r.reason.is_some().then(|| words::reason(r)),
        detail: r.detail.clone(),
        tolerance: r.tolerance.map(|t| match t {
            Tolerance::Fixed(n) => Against::Fixed(told(
                n,
                match r.quantity {
                    Quantity::FloodedCells => c.unit,
                    _ => u,
                },
            )),
            Tolerance::OfLargest { share, least } => Against::Share {
                share_of_largest_flow: share,
                least: told(least, u),
            },
        }),
        wet_depth: r.wet_depth.map(|d| told(d, c.unit)),
        differences: None,
        flooded: None,
        volume_error: None,
        hec_ras_runs_apart: r.repeats.as_ref().map(|s| Apart {
            distance: told(s.distance, words::plain_unit(&s.unit)),
            place: s.place.as_ref().map(|p| words::place(r, p)),
            low_run: words::run(s.runs[0]),
            low_run_time: time(s.times[0]),
            high_run: words::run(s.runs[1]),
            high_run_time: time(s.times[1]),
        }),
        times_left_out: r.left_out.times,
        places_only_in: r
            .left_out
            .places
            .each_ref()
            .map(|all| all.iter().map(|p| words::place(r, p)).collect()),
        lacks: r.lacks.iter().map(ToString::to_string).collect(),
    };
    match &r.numbers {
        Some(Numbers::Differences(d)) => {
            of.differences = Some(DifferencesOf {
                values: d.values,
                places: d.places,
                equal: d.equal,
                inside: d.inside,
                outside: d.outside,
                largest: d.largest.as_ref().map(|l| LargestOf {
                    place: words::place(r, &l.place),
                    times: l.times.map(time),
                    first: told(l.values[0], u),
                    second: told(l.values[1], u),
                    difference: told(l.difference, u),
                    tolerance_here: told(l.tolerance, u),
                }),
                mean: number(d.mean, u, NO_VALUE),
                size_99_percent: number(d.size_99, u, NO_VALUE),
                missing_in_first: d.missing[0],
                missing_in_second: d.missing[1],
                missing_in_both: d.missing_in_both,
                dry_in_both: d.dry_in_both,
                too_shallow: d.too_shallow,
                wet_in_one: d.wet_in_one,
                reversed: d.other_way,
            });
        }
        Some(Numbers::Flooded(f)) => {
            let Flooded {
                same_wetness: _,
                in_both,
                in_one,
                in_neither,
                within,
                missing,
                missing_in_both,
            } = *f;
            of.flooded = Some(FloodedOf {
                in_both: cells(in_both),
                first_only: cells(in_one[0]),
                second_only: cells(in_one[1]),
                in_neither,
                inside: within,
                outside: in_one[0].number + in_one[1].number - within,
                missing_in_first: missing[0],
                missing_in_second: missing[1],
                missing_in_both,
            });
        }
        Some(Numbers::Volume(pair)) => {
            of.volume_error = Some(pair.each_ref().map(|v| VolumeOf {
                error: number(v.error, words::plain_unit(&v.unit), "Not recorded."),
                percent: number(v.percent, "%", "Not recorded."),
            }));
        }
        None => {
            // A row without numbers always says why.
            of.reason.get_or_insert_with(|| "Not compared.".into());
        }
    }
    of
}

/// What the picture shows: made from the row and the time that were drawn, not from those asked for.
fn shown(c: &Comparison, p: &Picture) -> String {
    let r = &c.rows[p.row];
    let mut text = format!("{}, {}", r.quantity, r.kind);
    match (p.time, r.quantity) {
        (Some(t), _) => text += &format!(", at {t}. Second minus first."),
        (None, Quantity::FloodedCells) => {
            text += ": wet in both results, in the first only and in the second only.";
        }
        (None, Quantity::HighestVelocity) => text += ". Second minus first, by size.",
        (None, _) => text += ". Second minus first.",
    }
    let Some(Numbers::Differences(Differences {
        largest: Some(l), ..
    })) = &r.numbers
    else {
        return text;
    };
    if !p.marked {
        return match r.word {
            Some(Word::Identical) => text + " The results are identical, so nothing is marked.",
            _ => text + " The largest difference is not marked.",
        };
    }
    let when = words::when(l.times, ["first", "second"]);
    let when = match (p.time, when.is_empty()) {
        (None, false) => format!(" ({when})"),
        _ => String::new(),
    };
    text + &format!(
        " The ring marks the largest difference, {} at {}{when}: first {} {}, second {} {}.",
        words::delta(l.difference, l.tolerance, r.unit),
        words::place(r, &l.place),
        words::decimal(l.values[0]),
        r.unit,
        words::decimal(l.values[1]),
        r.unit,
    )
}

fn no_map(why: &str) -> String {
    format!("There is no picture of the map. {why}")
}

// Writing.

/// Where the numbers go that belong to this page.
pub fn beside(html: &Path) -> PathBuf {
    html.with_extension("json")
}

/// What is against writing a report there. `asked` if the person agreed that the page is replaced.
pub fn place(html: &Path, asked: bool) -> Result<(), String> {
    let name = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    // Nothing else is ever written, whatever is asked for.
    if html
        .extension()
        .is_none_or(|e| !e.eq_ignore_ascii_case("html"))
    {
        return Err("The name of a report ends in .html. Choose another name.".into());
    }
    let json = beside(html);
    let there = |p: &Path| p.symlink_metadata().is_ok();
    if there(html) && !(asked && html.is_file()) {
        return Err(format!(
            "{} is there already. Choose another name.",
            name(html)
        ));
    }
    // Only the page was asked about. Its numbers are replaced with it, and nobody else's file.
    if there(&json) && !(there(html) && ours(&json)) {
        return Err(format!(
            "{} is there already and would be replaced. Choose another name.",
            name(&json)
        ));
    }
    Ok(())
}

fn ours(json: &Path) -> bool {
    #[derive(serde::Deserialize)]
    struct Head {
        format: String,
    }
    let file = std::fs::File::open(json).map(io::BufReader::new);
    file.is_ok_and(|f| serde_json::from_reader::<_, Head>(f).is_ok_and(|h| h.format == FORMAT))
}

/// Why a report wasn't saved, in one sentence.
fn said(path: &Path, e: io::Error) -> String {
    if held(path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        return format!(
            "The report wasn't saved: another program has {name} open. Close it there, or choose another name."
        );
    }
    format!("The report wasn't saved. {}", attempt::reason(e))
}

/// Whether another program keeps a file from being replaced. Windows itself says only that access is denied.
#[cfg(windows)]
fn held(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt as _;
    // DELETE, which a new file in its place needs, and ERROR_SHARING_VIOLATION.
    let file = std::fs::OpenOptions::new().access_mode(0x1_0000).open(path);
    file.is_err_and(|e| e.raw_os_error() == Some(32))
}

#[cfg(not(windows))]
fn held(_: &Path) -> bool {
    false
}

/// Writes both files, or neither. What was there before stays if one of them can't be written.
pub fn save(report: &Report, html: &Path, asked: bool) -> Result<(), String> {
    place(html, asked)?;
    let json = beside(html);
    let mut parts = Parts::default();
    let page = parts
        .write(html, report.html.as_bytes())
        .map_err(|e| said(html, e))?;
    let numbers = parts
        .write(&json, report.json.as_bytes())
        .map_err(|e| said(&json, e))?;
    // It could have come there meanwhile.
    place(html, asked)?;
    let old = match json.symlink_metadata() {
        Ok(_) => {
            let old = attempt::part(&json).map_err(|e| said(&json, e))?;
            std::fs::rename(&json, &old).map_err(|e| said(&json, e))?;
            Some(old)
        }
        Err(_) => None,
    };
    let result = std::fs::rename(&numbers, &json)
        .map_err(|e| said(&json, e))
        .and_then(|()| {
            std::fs::rename(&page, html).map_err(|e| {
                let why = said(html, e);
                let _ = std::fs::remove_file(&json);
                why
            })
        });
    if let Some(old) = old {
        let _ = match result {
            Ok(()) => std::fs::remove_file(old),
            Err(_) => std::fs::rename(old, &json),
        };
    }
    result
}

/// Files under another name. Those that are still there at the end are removed.
#[derive(Default)]
struct Parts(Vec<PathBuf>);

impl Parts {
    fn write(&mut self, path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
        let part = attempt::part(path)?;
        self.0.push(part.clone());
        let mut file = std::fs::File::create_new(&part)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(part)
    }
}

impl Drop for Parts {
    fn drop(&mut self) {
        for part in &self.0 {
            let _ = std::fs::remove_file(part);
        }
    }
}

/// The word of each row, without repeats, in the order of the rules.
fn words_used(c: &Comparison) -> Vec<Word> {
    [
        Word::Identical,
        Word::WithinTolerance,
        Word::SameAsRepeats,
        Word::Differs,
        Word::NotCompared,
    ]
    .into_iter()
    .filter(|w| c.rows.iter().any(|r| r.word == Some(*w)))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_drive_is_said_in_one_sentence() {
        let full = io::ErrorKind::StorageFull.into();
        let why = said(Path::new("gone.html"), full);
        assert_eq!(why, "The report wasn't saved. The drive is full.");
    }
}

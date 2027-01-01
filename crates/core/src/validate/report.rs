//! A comparison as one file (rule 2.11): a page that any browser shows without internet, with the same
//! numbers inside it for programs. Both are made from one copy of the comparison, without what is private.
use super::words::{self, Said, side};
use super::{
    Comparison, Differences, Fact, Kind, Lack, Largest, LeftOut, Moment, Numbers, Place, Quantity,
    Refused, ResultFile, Row, Spread, TABLE, Tolerance, Volume, Word,
};
use crate::snapshots::{private_lines, without_folder};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

mod html;
mod save;
pub use crate::attempt::Mark;
pub use save::{Target, there};

/// The name of the structure of the JSON, by which a report of this program is known.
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
    /// What else the page says of the inputs and the versions.
    pub notes: Vec<String>,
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

/// The page. `marks` are the pictures of the program and of its maker.
pub fn make(
    c: &Comparison,
    about: &About,
    picture: Result<&Picture, &str>,
    marks: [&[u8]; 2],
) -> String {
    let (c, about, picture) = private(c, about, picture);
    let picture = picture.as_ref().map_err(String::as_str);
    let json = serde_json::to_string_pretty(&structure(&c, &about, picture))
        .expect("the structure has only texts and numbers");
    html::page(&c, &about, picture, marks, &json)
}

// What is private. Everything that the report says comes through here once. The structures are taken apart
// field by field, so that a new text in one of them can't be forgotten.

fn private(
    c: &Comparison,
    about: &About,
    picture: Result<&Picture, &str>,
) -> (Comparison, About, Result<Picture, String>) {
    let folder = about.file.parent().unwrap_or(Path::new(""));
    let roots: Vec<_> = c.files.iter().filter_map(|f| f.path.parent()).collect();
    // What a program wrote holds no folder, and not the name of the user or the computer.
    let clean = |text: &str| {
        let mut text = text.to_owned();
        for (path, name) in &about.names {
            text = text.replace(&*path.to_string_lossy(), name);
        }
        private_lines(folder, &roots, &text).join("\n")
    };
    // What the engineer typed stays as it is, except for folders.
    let name = without_folder;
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
            unit: words::volume_unit(&v.unit).into(),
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
                unit: match quantity {
                    Quantity::VolumeError => words::volume_unit(&s.unit),
                    Quantity::FloodedCells => c.unit,
                    _ => *unit,
                }
                .into(),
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
                    what: clean(&l.what),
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
        // What a result says of its run has no other free text than these: see `origin`.
        files: files
            .iter()
            .map(|f| ResultFile {
                path: match about.folders {
                    true => f.path.clone(),
                    false => f.path.file_name().unwrap_or_default().into(),
                },
                origin: super::Origin {
                    file: f.origin.file.clone().counted(),
                    record: f.origin.record.clone().map(super::Run::counted),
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
        notes,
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
        notes: notes.iter().map(|s| clean(s)).collect(),
        out_of_date: *out_of_date,
        names: Vec::new(),
        folders: *folders,
    };
    (c, about, picture)
}

// The JSON. An agent's answer can be the same one.

const NO_VALUE: &str = "No value was compared.";

/// A number with its unit, or why there is none.
fn number(value: Option<f64>, unit: impl Into<String>, why: &str) -> Value {
    // Zero has no sign anywhere else.
    let value = value.filter(|v| v.is_finite()).map(|v| v + 0.);
    let mut number = json!({"value": value, "unit": unit.into()});
    if value.is_none() {
        number["reason"] = why.into();
    }
    number
}

/// A number that can't be told only if it is too large for the computer.
fn told(value: f64, unit: impl Into<String>) -> Value {
    number(Some(value), unit, "The number is too large to be kept.")
}

fn facts(run: &super::Run) -> Vec<Value> {
    let of = |s: Said| {
        let mut fact = json!({"name": s.name, "value": null});
        if let Some(unit) = s.unit {
            fact["unit"] = unit.into();
        }
        match &s.value {
            Fact::Known(v) => fact["value"] = json!(v),
            _ => fact["reason"] = s.text().into(),
        }
        fact
    };
    words::origin(run).into_iter().map(of).collect()
}

fn structure(c: &Comparison, about: &About, picture: Result<&Picture, &str>) -> Value {
    let file = |path: &Path| path.file_name().map(|n| n.to_string_lossy().into_owned());
    let folder = |path: &Path| {
        let folder = path.parent().filter(|_| about.folders);
        folder.map(|f| f.display().to_string())
    };
    let results = c.files.iter().enumerate().map(|(i, f)| {
        let window = c.windows.get(i).copied().flatten();
        let mut result = json!({
            "which": side(i),
            "summary": words::summary(c, i),
            "file": file(&f.path),
            "folder": folder(&f.path),
            "bytes": f.length,
            "modified": crate::solvers::local_date(f.modified),
            "sha256": words::hex(&f.sha256),
            "model_time": window.map(|w| json!({
                "start": w.start.to_string(),
                "end": w.end.to_string(),
                "ended_early": w.ended_early,
            })),
            "from_the_file": facts(&f.origin.file),
            // Empty if there is no record that belongs to this file. The summary says so.
            "from_the_run_record": f.origin.record.as_ref().map_or_else(|_| Vec::new(), facts),
        });
        if let Some(mesh) = words::mesh_of(f) {
            result["mesh"] = mesh.into();
        }
        result
    });
    let limits = words::limits(c).into_iter().map(|l| {
        let of = |value| number(value, l.unit.clone(), "One mapping output interval.");
        json!({"name": l.name, "used": of(l.used), "usual": of(l.usual), "changed": l.changed()})
    });
    let left = c.excluded.iter();
    let left = left.map(|e| json!({"reason": e.reason, "detail": e.detail}));
    json!({
        "format": FORMAT,
        "format_version": VERSION,
        // Of the table of rows in the rules.
        "table_version": TABLE,
        "program": {"name": "RAS Commander Desktop", "version": about.version},
        "saved": about.saved,
        "project": {
            "title": about.project,
            "file": file(&about.file),
            "folder": folder(&about.file),
        },
        "plan": {"number": about.plan, "title": about.title},
        "out_of_date": about.out_of_date,
        "status": about.status,
        "notes": about.notes,
        "difference": "second minus first",
        "length_unit": c.unit,
        "results": results.collect::<Vec<_>>(),
        "repeats_left_out": left.collect::<Vec<_>>(),
        "tolerances": limits.collect::<Vec<_>>(),
        "rows": c.rows.iter().map(|r| row(c, r)).collect::<Vec<_>>(),
        "times_only_in": c.times_left_out.each_ref().map(|all| texts(all)),
        "not_in_this_model": c.not_in_model,
        "not_compared_not_built_yet": c.not_built,
        "picture": {
            // Which of the rows, counted from zero.
            "row": picture.ok().map(|p| p.row),
            "time": picture.ok().and_then(|p| p.time).as_ref().map(ToString::to_string),
            "largest_difference_marked": picture.is_ok_and(|p| p.marked),
            "text": picture.map_or_else(no_map, |p| shown(c, p)),
        },
    })
}

fn texts<T: ToString>(all: &[T]) -> Vec<String> {
    all.iter().map(ToString::to_string).collect()
}

fn row(c: &Comparison, r: &Row) -> Value {
    let u = r.unit;
    let area = match &r.kind {
        Kind::Cells(a) | Kind::Faces(a) | Kind::Area(a) => Some(a),
        _ => None,
    };
    let time = |t: Option<Moment>| t.map(|t| t.to_string());
    let place = |p: &Place| words::place(r, p);
    let places = r.left_out.places.each_ref();
    let tolerance = r.tolerance.map(|t| match t {
        Tolerance::Fixed(n) if r.quantity == Quantity::FloodedCells => told(n, c.unit),
        Tolerance::Fixed(n) => told(n, u),
        Tolerance::OfLargest { share, least } => {
            json!({"share_of_largest_flow": share, "least": told(least, u)})
        }
    });
    let mut of = json!({
        "quantity": r.quantity.to_string(),
        "place_kind": r.kind.to_string(),
        "area": area,
        // A volume error has no word.
        "word": r.word.map(|w| w.to_string()),
        "reason": r.reason.is_some().then(|| words::reason(r)),
        "detail": r.detail,
        "tolerance": tolerance,
        "wet_depth": r.wet_depth.map(|d| told(d, c.unit)),
        "hec_ras_runs_apart": r.repeats.as_ref().map(|s| json!({
            "distance": told(s.distance, words::plain_unit(&s.unit)),
            "place": s.place.as_ref().map(place),
            "low_run": words::run(s.runs[0]),
            "low_run_time": time(s.times[0]),
            "high_run": words::run(s.runs[1]),
            "high_run_time": time(s.times[1]),
        })),
        "times_left_out": r.left_out.times,
        "places_only_in": places.map(|all| all.iter().map(place).collect::<Vec<_>>()),
        "lacks": texts(&r.lacks),
    });
    match &r.numbers {
        Some(Numbers::Differences(d)) => {
            of["differences"] = json!({
                "values": d.values,
                "places": d.places,
                "equal": d.equal,
                "inside": d.inside,
                "outside": d.outside,
                "largest": d.largest.as_ref().map(|l| json!({
                    "place": place(&l.place),
                    "times": l.times.map(time),
                    "first": told(l.values[0], u),
                    "second": told(l.values[1], u),
                    "difference": told(l.difference, u),
                    "tolerance_here": told(l.tolerance, u),
                })),
                "mean": number(d.mean, u, NO_VALUE),
                "size_99_percent": number(d.size_99, u, NO_VALUE),
                "missing_in_first": d.missing[0],
                "missing_in_second": d.missing[1],
                "missing_in_both": d.missing_in_both,
                "dry_in_both": d.dry_in_both,
                "too_shallow": d.too_shallow,
                "wet_in_one": d.wet_in_one,
                "reversed": d.other_way,
            });
        }
        Some(Numbers::Flooded(f)) => {
            let cells = |n: super::Cells| json!({"cells": n.number, "area": told(n.area, u)});
            of["flooded"] = json!({
                "in_both": cells(f.in_both),
                "first_only": cells(f.in_one[0]),
                "second_only": cells(f.in_one[1]),
                "in_neither": f.in_neither,
                "inside": f.within,
                "outside": f.outside(),
                "missing_in_first": f.missing[0],
                "missing_in_second": f.missing[1],
                "missing_in_both": f.missing_in_both,
            });
        }
        Some(Numbers::Volume(pair)) => {
            let of_one = |v: &Volume| {
                json!({
                    "error": number(v.error, words::plain_unit(&v.unit), "Not recorded."),
                    "percent": number(v.percent, "%", "Not recorded."),
                })
            };
            of["volume_error"] = json!(pair.each_ref().map(of_one));
        }
        // A row without numbers always says why.
        None if r.reason.is_none() => of["reason"] = "Not compared.".into(),
        None => (),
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

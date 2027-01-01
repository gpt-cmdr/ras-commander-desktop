//! Validate: two results of the same plan side by side. What must be true is in `docs/rules.md`,
//! rules 2.1 to 2.8a and 2.13. Every difference is second minus first.

use crate::results::{length_unit, tolerance};
use job::{Job, Not, from_each, stopped};
use ras_commander_fast_hdf::hdf::{DecodeBudget, time::CivilTimestamp};
use read::File;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

mod area;
mod identity;
mod origin;
#[cfg(test)]
pub(crate) use identity::stop_on_hash;
pub use identity::{Check, HashIssue, ResultFile, inspect, writer};
pub(crate) use identity::{hash, result_hash};
pub use origin::{Distance, Fact, Origin, RecordIssue, Run};
pub(crate) use read::{number, texts};
mod job;
mod map;
pub use map::{Frame, MapReader, Sample, State};
mod places;
mod read;
mod repeats;
pub mod report;
mod table;
mod tally;
pub(crate) use tally::{Seen, Tally};
pub mod words;

/// The version of the table of rows in the rules.
pub const TABLE: u32 = 1;

const RESULTS: &str = "Results/Unsteady";
const BLOCKS: &str = "Results/Unsteady/Output/Output Blocks";
const HIGHEST: &str = "Results/Unsteady/Output/Output Blocks/Base Output/Summary Output";
const TIME: &str = "Results/Unsteady/Output/Output Blocks/Base Output/Unsteady Time Series";
const WSE: &str = "Water Surface";
const AREA: &str = "2D Flow Areas";

/// How much of both files is held at a time, all threads together: 512 MB. A model with a million
/// cells and 289 times needed 150 to 320 MB, depending on how its tables were packed. The parts of
/// it are below; each has to fit into its own, or is cut, or is refused with a reason.
const ROOM: usize = 512 << 20;
/// What the rows of a 2D area need of its mesh. That is enough for four million cells.
const MESH: usize = 5 * ROOM / 16;
/// Pieces of tables, those being read and those being compared.
const TILES: usize = ROOM / 4;
/// Which faces are under water in each file, at the times that are compared together. For a million
/// cells that is enough for 200 times.
const WET: usize = 3 * ROOM / 16;
/// The largest differences of one row, to find the size that 99 % don't exceed. There are two rows
/// at a time.
const SIZES: usize = ROOM / 8;

/// What a row compares, in the order of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quantity {
    HighestWaterSurface,
    WaterSurface,
    HighestVelocity,
    Velocity,
    FloodedCells,
    HighestFlow,
    HighestFlowTime,
    Flow,
    VolumeError,
}

impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::HighestWaterSurface => "Highest water surface",
            Self::WaterSurface => "Water surface over time",
            Self::HighestVelocity => "Highest velocity",
            Self::Velocity => "Velocity over time",
            Self::FloodedCells => "Flooded cells",
            Self::HighestFlow => "Highest flow",
            Self::HighestFlowTime => "Time of the highest flow",
            Self::Flow => "Flow over time",
            Self::VolumeError => "Volume error",
        })
    }
}

/// The kind of place a row is about. A 2D area has rows of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Cells(String),
    Faces(String),
    CrossSections,
    StorageAreas,
    ReferenceLines,
    BoundaryLines,
    WholeModel,
    Area(String),
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cells(area) => write!(f, "cells of 2D area {area}"),
            Self::Faces(area) => write!(f, "faces of 2D area {area}"),
            Self::CrossSections => f.write_str("cross sections"),
            Self::StorageAreas => f.write_str("storage areas"),
            Self::ReferenceLines => f.write_str("reference lines"),
            Self::BoundaryLines => f.write_str("boundary lines"),
            Self::WholeModel => f.write_str("whole model"),
            Self::Area(area) => write!(f, "2D area {area}"),
        }
    }
}

/// One place of a row's kind.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    /// A cell or a face, as the result counts them.
    Number(usize),
    /// River, reach and station; 2D area and line; or the name alone.
    Name(Vec<String>),
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(number) => write!(f, "{number}"),
            Self::Name(parts) if parts.len() == 3 => f.write_str(&parts.join(", ")),
            Self::Name(parts) => f.write_str(&parts.join(" ")),
        }
    }
}

/// A date and time of day in the model, in milliseconds since 1970.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment(pub i64);

impl fmt::Display for Moment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match CivilTimestamp::from_ms_since_epoch(self.0) {
            Ok(t) => {
                let (y, m, d) = (t.year, t.month, t.day);
                write!(f, "{y:04}-{m:02}-{d:02} ")?;
                write!(f, "{:02}:{:02}:{:02}", t.hour, t.minute, t.second)?;
                match t.millisecond {
                    0 => Ok(()),
                    ms => write!(f, ".{ms:03}"),
                }
            }
            Err(_) => write!(f, "{} ms", self.0),
        }
    }
}

/// From the start of a run to its planned end, or to the last time written if it ended early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub start: Moment,
    pub end: Moment,
    pub ended_early: bool,
}

/// What the differences are counted against, in the units of the files.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub water_surface: f64,
    pub velocity: f64,
    /// The share of the largest flow at a place, 0.01 for 1 %.
    pub flow_share: f64,
    /// What that share never goes below.
    pub flow_least: f64,
    /// In seconds. `None` for one mapping output interval, the longer one of the two files.
    pub highest_flow_time: Option<f64>,
    /// Velocities and flooded cells count only where the water is deeper than this.
    pub wet_depth: f64,
}

impl Settings {
    /// Those of the rules, for files in `ft` or in `m`.
    pub fn of(unit: &str) -> Self {
        let feet = unit == "ft";
        let or = |ft, m| if feet { ft } else { m };
        Self {
            water_surface: tolerance(unit),
            velocity: or(0.1, 0.03),
            flow_share: 0.01,
            flow_least: or(0.1, 0.003),
            highest_flow_time: None,
            wet_depth: or(0.1, 0.03),
        }
    }
}

/// What a row is counted against, in the row's unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tolerance {
    Fixed(f64),
    /// A share of the largest flow at each place, and never less than `least`.
    OfLargest {
        share: f64,
        least: f64,
    },
}

impl Tolerance {
    /// At a place where these are the largest flows of the two files.
    pub(crate) fn at(self, largest: [f64; 2]) -> f64 {
        match self {
            Self::Fixed(tolerance) => tolerance,
            Self::OfLargest { share, least } => {
                let sizes = largest.into_iter().filter(|l| l.is_finite()).map(f64::abs);
                (share * sizes.fold(0.0, f64::max)).max(least)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    Identical,
    WithinTolerance,
    SameAsRepeats,
    Differs,
    NotCompared,
}

impl fmt::Display for Word {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Identical => "Identical",
            Self::WithinTolerance => "Within the tolerance",
            Self::SameAsRepeats => "Same as HEC-RAS repeats itself",
            Self::Differs => "Differs",
            Self::NotCompared => "Not compared",
        })
    }
}

/// Why a file has no numbers for a row, in the words of rule 1.19. The others need a proof that
/// nothing here has yet: our mark in the file, or the plan's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Why {
    /// The geometry has no such place.
    NotInModel,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Lack {
    /// 0 for the first result, 1 for the second. So it is with every pair here.
    pub file: usize,
    /// The series as the file names it, the kind of place, or the row and the place.
    pub what: String,
    pub why: Why,
}

impl fmt::Display for Lack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = NAMES[self.file];
        match self.why {
            Why::NotInModel => write!(f, "The {file} has no {}: not in this model.", self.what),
            Why::Unknown => {
                let (name, rest) = self
                    .what
                    .split_once(": ")
                    .or_else(|| self.what.split_once(" for "))
                    .unwrap_or((&self.what, ""));
                write!(f, "The {file} has no \"{name}\"")?;
                if !rest.is_empty() {
                    write!(f, " for {rest}")?;
                }
                f.write_str(": unknown why.")
            }
        }
    }
}

const NAMES: [&str; 5] = [
    "first result",
    "second result",
    "repeat",
    "first file",
    "second file",
];
/// The first of two files of which only the meshes are compared.
const GEOMETRY: usize = 3;

/// What only one of the files has, or what may not be compared.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeftOut {
    pub places: [Vec<Place>; 2],
    /// How many times. [`Comparison::times_left_out`] names them.
    pub times: [usize; 2],
}

impl LeftOut {
    fn is_empty(&self) -> bool {
        self.places.iter().all(Vec::is_empty) && self.times == [0; 2]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Largest {
    pub place: Place,
    /// When each file has its value. The same time in both for a row over time.
    pub times: [Option<Moment>; 2],
    /// As the files keep them.
    pub values: [f64; 2],
    /// Second minus first, of highest velocities without their signs.
    pub difference: f64,
    /// What this difference is counted against.
    pub tolerance: f64,
}

/// The differences of a row, second minus first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Differences {
    /// Values compared: those inside the tolerance and those outside.
    pub values: u64,
    pub places: u64,
    /// Those inside the tolerance that are equal bit for bit.
    pub equal: u64,
    pub inside: u64,
    pub outside: u64,
    /// The largest without its sign. `None` when no value is compared, like the two below.
    pub largest: Option<Largest>,
    pub mean: Option<f64>,
    /// 99 % of the differences are not larger than this, without their signs.
    pub size_99: Option<f64>,
    /// Without a number in the first file only, and in the second only.
    pub missing: [u64; 2],
    pub missing_in_both: u64,
    /// Cells dry in both files, each time counted. They are in no other number.
    pub dry_in_both: u64,
    /// Faces without enough water in either file, each time counted. They are in no other number.
    pub too_shallow: u64,
    /// Faces with enough water in one file only, each time counted. They are in no other number,
    /// because what stands on the dry side can be left over from earlier.
    pub wet_in_one: u64,
    /// Of the values compared, those that point the other way in the second file. Only a highest
    /// velocity is compared by its size, so only there it isn't zero.
    pub other_way: u64,
}

impl Differences {
    /// Rule 2.7.
    pub(crate) fn word(&self, left_out: &LeftOut) -> Word {
        if self.outside > 0 || self.missing != [0; 2] {
            Word::Differs
        } else if self.values == 0 {
            Word::NotCompared
        } else if self.equal == self.values
            && self.missing_in_both + self.wet_in_one == 0
            && left_out.is_empty()
        {
            Word::Identical
        } else {
            Word::WithinTolerance
        }
    }
}

/// Cells by number and by surface area, in the unit of the row.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Cells {
    pub number: u64,
    pub area: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Flooded {
    /// All HEC-RAS runs reported the same wet and dry cells.
    pub same_wetness: bool,
    pub in_both: Cells,
    /// Wet in the first result only, and in the second only.
    pub in_one: [Cells; 2],
    /// With a number in both results, and wet in neither.
    pub in_neither: u64,
    /// Those wet in one only whose water surfaces are within the tolerance.
    pub within: u64,
    /// Without a number in the first file only, and in the second only.
    pub missing: [u64; 2],
    pub missing_in_both: u64,
}

impl Flooded {
    /// Those wet in one only that aren't within the tolerance.
    pub fn outside(&self) -> u64 {
        self.in_one[0].number + self.in_one[1].number - self.within
    }

    /// Rule 2.7. Without a cell to compare, missing numbers alone don't say *Differs*.
    fn word(&self) -> Word {
        let in_one = self.in_one[0].number + self.in_one[1].number;
        if self.in_both.number + in_one + self.in_neither == 0 {
            Word::NotCompared
        } else if self.missing != [0; 2] || in_one > self.within {
            Word::Differs
        } else if in_one > 0 || self.missing_in_both > 0 {
            Word::WithinTolerance
        } else {
            Word::Identical
        }
    }
}

/// What a program says about itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Volume {
    pub error: Option<f64>,
    /// As the file names it.
    pub unit: String,
    pub percent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Numbers {
    Differences(Differences),
    Flooded(Flooded),
    Volume([Volume; 2]),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spread {
    /// Runs with the lowest and highest values. Zero is the first result.
    /// Only repeats used in the comparison count, starting at one (entry two in `Comparison::files`).
    pub runs: [usize; 2],
    /// For flooded cells, the widest water surface difference where the runs disagree
    /// about wetness. For volume, the absolute error spread.
    pub distance: f64,
    pub unit: String,
    pub place: Option<Place>,
    pub times: [Option<Moment>; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub repeats: Option<Spread>,
    pub quantity: Quantity,
    pub kind: Kind,
    /// Of the values and differences. Volume errors have the units of their files.
    pub unit: &'static str,
    pub tolerance: Option<Tolerance>,
    /// The wet depth, if the numbers depend on it.
    pub wet_depth: Option<f64>,
    pub numbers: Option<Numbers>,
    pub left_out: LeftOut,
    pub lacks: Vec<Lack>,
    /// None for the volume error.
    pub word: Option<Word>,
    /// Why nothing, or not everything, was compared.
    pub reason: Option<String>,
    /// What the reader of the file says about it, for somebody who wants to know more.
    pub detail: Option<String>,
}

/// Why two files can't be compared at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub reason: String,
    /// What the reader of the file says about it, for somebody who wants to know more.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub files: Vec<ResultFile>,
    pub excluded: Vec<Refused>,
    /// `ft` or `m`, as both files say.
    pub unit: &'static str,
    pub settings: Settings,
    /// `None` when the file doesn't say.
    pub windows: [Option<Window>; 2],
    /// Times that only one of the files has.
    pub times_left_out: [Vec<Moment>; 2],
    /// In the order of the table.
    pub rows: Vec<Row>,
    /// Kinds of places that neither model has.
    pub not_in_model: Vec<String>,
    /// What at least one of the files holds and this program can't compare yet.
    pub not_built: Vec<&'static str>,
}

/// Compares two results. `None` if it was stopped. `settings` are those of the rules unless given.
/// `say` is told how far it is, from 0 to 1.
pub fn compare(
    first: &Path,
    second: &Path,
    settings: Option<Settings>,
    cancel: &AtomicBool,
    say: &dyn Fn(f64),
) -> Result<Option<Comparison>, Refused> {
    compare_with_repeats(first, second, &[], settings, cancel, say)
}

/// Repeats must be HEC-RAS results of the same version as the first.
/// The caller still checks that the inputs were the same.
pub fn compare_with_repeats(
    first: &Path,
    second: &Path,
    repeats: &[&Path],
    settings: Option<Settings>,
    cancel: &AtomicBool,
    say: &dyn Fn(f64),
) -> Result<Option<Comparison>, Refused> {
    match side_by_side([first, second], repeats, settings, cancel, say) {
        Ok(found) => Ok(Some(found)),
        // Whatever else is against it then comes from breaking off.
        Err(_) if stopped(cancel).is_err() => Ok(None),
        Err(not) => Err(not.into()),
    }
}

/// For each 2D area how many real cells and faces it has, or why its mesh isn't the same in two
/// geometries (rule 2.2a). Each area comes with the names of its groups in the two files.
pub(crate) fn same_mesh(
    paths: [&Path; 2],
    areas: &[(&str, [&str; 2])],
    cancel: &AtomicBool,
) -> Result<Vec<Result<[usize; 2], Refused>>, Refused> {
    let budget = DecodeBudget::new(ROOM as u64 / 2, Duration::from_secs(10));
    let budget = Arc::new(budget.map_err(|e| Not::from(e.to_string()))?);
    let open = |i| File::open(paths[i], GEOMETRY + i, budget.clone(), 0, cancel, &|_| {});
    let files = from_each(open)?;
    // It needs no tolerance and no unit.
    let job = Job::new(files.each_ref(), "ft", Settings::of("ft"), cancel, &|_| {});
    let areas = areas.iter().map(|(area, groups)| {
        let mesh = job.mesh_of(area, *groups);
        mesh.map(|mesh| mesh.size()).map_err(Into::into)
    });
    Ok(areas.collect())
}

fn side_by_side(
    paths: [&Path; 2],
    repeats: &[&Path],
    settings: Option<Settings>,
    cancel: &AtomicBool,
    say: &dyn Fn(f64),
) -> Result<Comparison, Not> {
    stopped(cancel)?;
    let before = paths.map(|p| crate::tables::stamp(p).ok());
    let mut bytes = before
        .iter()
        .flatten()
        .map(|s| s.length)
        .fold(0, u64::saturating_add);
    for path in repeats {
        stopped(cancel)?;
        if let Ok(m) = path.metadata() {
            bytes = bytes.saturating_add(m.len());
        }
    }
    stopped(cancel)?;
    say(0.);
    let opening = |part| say(0.2 * part);
    let tick = identity::progress(bytes, &opening);
    let files = File::both(paths, cancel, &tick)?;
    for (file, stamp) in files.iter().zip(before) {
        file.check_stamp(stamp)?;
    }
    let units = |file: &File, name: &str| {
        length_unit(&file.s).map_err(|e| Not {
            detail: Some(e),
            ..Not::from(format!(
                "Whether the {name} is in feet or in metres isn't known."
            ))
        })
    };
    let [unit, other] = from_each(|i| units(&files[i], NAMES[i]))?;
    if unit != other {
        let [one, other] = [unit, other].map(|u| if u == "ft" { "feet" } else { "metres" });
        let why = format!(
            "The first result is in {one} and the second result in {other}, so they are not compared."
        );
        return Err(why.into());
    }
    let set = settings.unwrap_or(Settings::of(unit));
    let mut excluded = Vec::new();
    let mut extra = Vec::new();
    let mut paths_seen = std::collections::HashSet::from(paths);
    for &path in repeats {
        if !paths_seen.insert(path) {
            excluded.push(Refused {
                reason: format!("{} is already in the comparison.", path.display()),
                detail: None,
            });
            continue;
        }
        stopped(cancel)?;
        let opened = File::open(
            path,
            2,
            files[0].s.decode_budget(),
            ROOM / 8 / repeats.len(),
            cancel,
            &tick,
        )
        .and_then(|file| {
            if units(&file, "repeat")? != unit {
                return Err("The units differ from those of the first result."
                    .to_owned()
                    .into());
            }
            Ok(file)
        });
        match opened {
            Ok(file) => extra.push(file),
            Err(why) => excluded.push(repeats::refusal(path, why)),
        }
    }
    let all: Vec<_> = files.iter().chain(&extra).collect();
    let mut candidates: Vec<_> = (2..all.len()).collect();
    // A late read error invalidates even the earlier contributions of that repeat.
    let records = identity::hashes(&all, cancel, true, &tick);
    let first = &records[0].as_ref().map_err(Clone::clone)?.origin;
    records[1].as_ref().map_err(Clone::clone)?;
    candidates.retain(|&i| {
        let Ok(file) = &records[i] else { return true };
        if let Err(why) = first.check_repeat(&file.origin) {
            excluded.push(repeats::refusal(&file.path, why));
            return false;
        }
        true
    });
    // Each retry uses the remaining part of the bar, including its own final check.
    let start = std::cell::Cell::new(0.2);
    let last = std::cell::Cell::new(0.2);
    let report = |part: f64| {
        let value = start.get() + (1. - start.get()) * part;
        last.set(value);
        say(value);
    };
    let rows = |part| report(0.75 * part);
    let mut active = Vec::new();
    let mut job = loop {
        start.set(last.get());
        stopped(cancel)?;
        // Only discard copies once the run representing them passed the last check.
        active.clear();
        let mut copies = Vec::new();
        for &i in &candidates {
            let mut prior = (0..2)
                .chain(active.iter().copied())
                .filter_map(|k: usize| records[k].as_ref().ok());
            if let Ok(file) = &records[i]
                && let Some(same) = prior.find(|r| r.sha256 == file.sha256)
            {
                copies.push(Refused {
                    reason: format!(
                        "{} has the same contents as {}.",
                        file.path.display(),
                        same.path.display()
                    ),
                    detail: None,
                });
            } else {
                active.push(i);
            }
        }
        let mut job = Job::new(files.each_ref(), unit, set, cancel, &rows);
        for &i in &active {
            let repeat = Job::new([&files[0], all[i]], unit, set, cancel, &rows);
            repeat.usable(
                records[i]
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|_| repeat.check_repeat()),
            );
            job.repeats.push(repeat);
        }
        let result = job.run();
        if job.go_on().is_ok() {
            result?;
            // A writer can restore the original length and date after changing a block.
            let current: Vec<_> = files.iter().chain(active.iter().map(|&i| all[i])).collect();
            let bytes = current
                .iter()
                .map(|f| f.before.length)
                .fold(0, u64::saturating_add);
            // Leave an eighth of this pass for a retry if the last check rejects a repeat.
            let share = if active.is_empty() { 0.24 } else { 0.125 };
            let closing = |part| report(0.75 + share * part);
            let after = identity::hashes(
                &current,
                cancel,
                false,
                &identity::progress(bytes, &closing),
            );
            let check = |i: usize, j: usize| {
                all[i].unchanged()?;
                let before = records[i].as_ref().map_err(Clone::clone)?;
                let now = after[j].as_ref().map_err(Clone::clone)?;
                if before.sha256 != now.sha256 {
                    return Err(format!(
                        "{} changed while it was compared.",
                        before.path.display()
                    )
                    .into());
                }
                Ok(())
            };
            from_each::<_, 2>(|i| check(i, i))?;
            for (j, &i) in active.iter().enumerate() {
                job.repeats[j].usable(check(i, j + 2));
            }
        }
        stopped(cancel)?;
        let before = candidates.len();
        for (&i, repeat) in active.iter().zip(&job.repeats) {
            if let Some(why) = repeat.rejected.take() {
                excluded.push(repeats::refusal(all[i].s.path(), why));
                candidates.retain(|&k| k != i);
            }
        }
        if before == candidates.len() {
            excluded.extend(copies);
            break job;
        }
    };
    let records = records
        .into_iter()
        .enumerate()
        .filter_map(|(i, record)| (i < 2 || active.contains(&i)).then_some(record))
        .collect::<Result<Vec<_>, Not>>()?;
    say(1.0);
    // The sort is stable, so the kinds of places stay in the order of the table too.
    job.rows.sort_by_key(|r| r.quantity);
    Ok(Comparison {
        files: records,
        excluded,
        unit,
        settings: job.set,
        windows: [0, 1].map(|i| files[i].window.as_ref().ok().copied()),
        times_left_out: job.times_left_out,
        rows: job.rows,
        not_in_model: job.not_in_model,
        not_built: job.not_built,
    })
}

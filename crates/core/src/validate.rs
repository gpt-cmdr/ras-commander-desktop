//! Validate: two results of the same plan side by side. What must be true is in `docs/rules.md`,
//! rules 2.1 to 2.7 and 2.13. Every difference is second minus first.

use crate::results::{length_unit, tolerance};
use ras_commander_fast_hdf::hdf::time::CivilTimestamp;
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

mod area;
mod job;
mod places;
mod read;
mod tally;
use job::Job;
use read::{File, there};

/// The version of the table of rows in the rules.
pub const TABLE: u32 = 1;

const RESULTS: &str = "Results/Unsteady";
const BLOCKS: &str = "Results/Unsteady/Output/Output Blocks";
const HIGHEST: &str = "Results/Unsteady/Output/Output Blocks/Base Output/Summary Output";
const TIME: &str = "Results/Unsteady/Output/Output Blocks/Base Output/Unsteady Time Series";
const WSE: &str = "Water Surface";
const AREA: &str = "2D Flow Areas";

/// How much of one table is held at a time.
const BLOCK: usize = 32 << 20;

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
    fn at(self, largest: [f64; 2]) -> f64 {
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
    Differs,
    NotCompared,
}

impl fmt::Display for Word {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Identical => "Identical",
            Self::WithinTolerance => "Within the tolerance",
            Self::Differs => "Differs",
            Self::NotCompared => "Not compared",
        })
    }
}

/// Why a file has no numbers for a row, in the words of rule 1.19. The others need a proof that
/// nothing here has yet: our mark in the file, or the plan's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The geometry has no such place.
    NotInModel,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lack {
    /// 0 for the first result, 1 for the second. So it is with every pair here.
    pub file: usize,
    /// The series as the file names it, or the kind of place.
    pub what: String,
    pub why: Why,
}

impl fmt::Display for Lack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = NAMES[self.file];
        match self.why {
            Why::NotInModel => write!(f, "The {file} has no {}: not in this model.", self.what),
            Why::Unknown => write!(f, "The {file} has no \"{}\": unknown why.", self.what),
        }
    }
}

const NAMES: [&str; 2] = ["first result", "second result"];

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
    pub values: [f64; 2],
    /// Second minus first.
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
    /// Faces without a wet cell beside them, each time counted. They are in no other number.
    pub too_shallow: u64,
}

impl Differences {
    /// Rule 2.7.
    fn word(&self, left_out: &LeftOut) -> Word {
        if self.outside > 0 || self.missing != [0; 2] {
            Word::Differs
        } else if self.values == 0 {
            Word::NotCompared
        } else if self.equal == self.values && self.missing_in_both == 0 && left_out.is_empty() {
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
    /// Rule 2.7. Without a cell to compare, missing numbers alone don't say *Differs*.
    fn word(&self) -> Word {
        let in_one = self.in_one[0].number + self.in_one[1].number;
        if self.in_both.number + in_one + self.in_neither == 0 {
            Word::NotCompared
        } else if self.missing != [0; 2] || in_one > self.within {
            Word::Differs
        } else if in_one > 0 {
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
pub struct Row {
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
}

#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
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
) -> Result<Option<Comparison>, String> {
    in_blocks([first, second], settings, cancel, say, BLOCK)
}

fn in_blocks(
    paths: [&Path; 2],
    settings: Option<Settings>,
    cancel: &AtomicBool,
    say: &dyn Fn(f64),
    block: usize,
) -> Result<Option<Comparison>, String> {
    let files = [File::open(paths[0], block)?, File::open(paths[1], block)?];
    let unit = length_unit(&files[0].s)?;
    let other = length_unit(&files[1].s)?;
    if unit != other {
        let [one, other] = [unit, other].map(|u| if u == "ft" { "feet" } else { "metres" });
        return Err(format!(
            "The first result is in {one} and the second in {other}, so they are not compared."
        ));
    }
    let set = settings.unwrap_or(Settings::of(unit));
    let mut job = Job::new(&files, unit, set, cancel, say);
    job.run()?;
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    say(1.0);
    // The sort is stable, so the kinds of places stay in the order of the table too.
    job.rows.sort_by_key(|r| r.quantity);
    Ok(Some(Comparison {
        unit,
        settings: job.set,
        windows: [0, 1].map(|i| files[i].window.as_ref().ok().copied()),
        times_left_out: job.times_left_out,
        rows: job.rows,
        not_in_model: job.not_in_model,
        not_built: not_built(&files)?,
    }))
}

/// What at least one of the files holds and nothing here compares.
fn not_built(files: &[File; 2]) -> Result<Vec<&'static str>, String> {
    let mut held = Vec::new();
    for file in files {
        let members = |path: &str| -> Result<_, String> {
            let members = there(file.s.group_members(path))?;
            Ok(members.map_or_else(Vec::new, |m| [m.groups, m.datasets].concat()))
        };
        let areas = members(&format!("{TIME}/{AREA}"))?;
        let in_areas = areas.iter().map(|a| members(&format!("{TIME}/{AREA}/{a}")));
        held.push([
            members(&format!("{TIME}/Lateral Structures"))?,
            members(&format!("{TIME}/SA 2D Area Conn"))?,
            in_areas.collect::<Result<Vec<_>, _>>()?.concat(),
            members(TIME)?,
            members(BLOCKS)?,
        ]);
    }
    let any = |at: usize, part: &str| {
        let mut all = held.iter().flat_map(|file| &file[at]);
        all.any(|name| name.contains(part))
    };
    let all = [
        (any(0, ""), "flow over lateral structures"),
        (
            any(1, "") || any(2, "2D Hyd Conn"),
            "flow through connections of 2D areas",
        ),
        (any(2, "Cell Velocity"), "velocities in cells"),
        (any(3, "Pipe"), "pipes"),
        (any(4, "Sediment"), "sediment"),
        (any(4, "Water Quality"), "water quality"),
    ];
    Ok(all
        .into_iter()
        .filter_map(|(is, what)| is.then_some(what))
        .collect())
}

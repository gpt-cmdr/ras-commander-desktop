//! The geometry tables of two files side by side. What must be true is in `docs/rules.md`, rules 3.5
//! to 3.7. Every difference is second minus first.

use crate::results;
use crate::tables::{
    self, Catalog, Column, Dataset, Number, Refusal, SA, Single, StorageArea, Table, clean,
};
use crate::validate::{
    self, Differences, Kind, Place, Refused, Seen, State, Tally, Tolerance, Word,
};
use ras_commander_fast_hdf::hdf::{NumericValues, ReadOnlyHdfSession as Hdf};
use std::array::from_fn;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

type Answer<T> = Result<T, String>;

/// The places of a table are counted in so many parts at the same time. Always as many, so that the
/// sums are rounded alike on every computer.
const PARTS: usize = 8;
/// So many numbers of a table are read together, and so many such blocks of each file are held for a
/// part. All together that is half a gigabyte, whatever the size of the files.
const BLOCK: usize = 1 << 17;
const BLOCKS: usize = 16;
/// More rows than this can't be the tables of a model. An index can ask for them all the same.
const MANY: usize = 200_000_000;
/// After so many places it says how far it is.
const STEP: usize = 1000;

/// A table of the list in the rules: what [`tables`] calls it, its column with the elevations, and the
/// others that it always has. Without elevations each place has one row.
#[derive(Debug)]
struct Sheet(&'static str, &'static str, &'static [&'static str]);

const FACE: &[&str] = &["Area", "Wetted Perimeter", "Manning's n"];
const CELLS: [Sheet; 4] = [
    Sheet("Cells Volume Elevation", "Elevation", &["Volume"]),
    Sheet("Cells Minimum Elevation", "", &["Minimum Elevation"]),
    Sheet("Cells Surface Area", "", &["Surface Area"]),
    Sheet("Cells Center Manning's n", "", &["Index"]),
];
const FACES: [Sheet; 2] = [
    Sheet("Faces Area Elevation", "Z", FACE),
    Sheet("Faces Minimum Elevation", "", &["Minimum Elevation"]),
];
const SECTIONS: Sheet = Sheet("XSEC", "Elevation", &[]);
const STORAGE: Sheet = Sheet("Storage", "Elevation", &["Volume"]);
const SIMPLE: Sheet = Sheet("Simple Area", "", &["Avg Area", "Min Elev"]);
const HAS_CURVE: &str = "This storage area has a curve";

/// What the differences are counted against, in the units of the files.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub elevation: Tolerance,
    pub roughness: Tolerance,
    /// `Alpha` and `Beta`.
    pub coefficient: Tolerance,
    pub area: Tolerance,
    pub length: Tolerance,
    pub cell_volume: Tolerance,
    pub storage_volume: Tolerance,
    pub storage_area: Tolerance,
    pub conveyance: Tolerance,
}

impl Limits {
    /// Those of the rules, for files in `ft` or in `m`.
    pub fn of(unit: &str) -> Self {
        let or = |ft, m| if unit == "ft" { ft } else { m };
        let share = |ft, m| Tolerance::OfLargest {
            share: 0.001,
            least: or(ft, m),
        };
        Self {
            elevation: Tolerance::Fixed(or(0.01, 0.003)),
            roughness: Tolerance::Fixed(0.0001),
            coefficient: Tolerance::Fixed(0.001),
            area: share(0.01, 0.001),
            length: share(0.01, 0.003),
            cell_volume: share(0.1, 0.003),
            storage_volume: share(0.001, 1.0),
            storage_area: share(0.001, 4.0),
            conveyance: share(0.1, 0.003),
        }
    }
}

/// How many places have each word.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Places {
    pub identical: u64,
    pub within: u64,
    pub differs: u64,
    pub not_compared: u64,
}

impl Places {
    fn add(&mut self, word: Word) {
        *match word {
            Word::Identical => &mut self.identical,
            Word::NotCompared => &mut self.not_compared,
            Word::Differs => &mut self.differs,
            _ => &mut self.within,
        } += 1;
    }

    /// Rule 2.7, for all of them together.
    fn word(&self, left_out: &[Vec<Place>; 2]) -> Word {
        if self.differs > 0 {
            Word::Differs
        } else if self.identical + self.within == 0 {
            Word::NotCompared
        } else if self.within + self.not_compared == 0 && left_out.iter().all(Vec::is_empty) {
            Word::Identical
        } else {
            Word::WithinTolerance
        }
    }
}

/// One column of a table, at all places of a kind.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub kind: Kind,
    pub column: String,
    /// Empty for a number without one.
    pub unit: String,
    pub tolerance: Option<Tolerance>,
    pub word: Word,
    /// Why nothing was compared, or why the first place that wasn't compared wasn't.
    pub reason: Option<String>,
    pub places: Places,
    /// Of all values. A table that only one file has is none of its missing numbers.
    pub numbers: Differences,
    /// Of the largest difference, as the first file has it.
    pub elevation: Option<f64>,
    /// Places compared as curves.
    pub between_rows: u64,
    /// Rows of each file above or below what both tables of their place cover.
    pub rows_outside: [u64; 2],
    /// Places with another number of rows in the two files.
    pub other_row_count: u64,
    /// Places whose table only the other file has.
    pub tables_missing: [u64; 2],
    /// The first place where only this file lacks a table or a number, and why.
    pub first_missing: [Option<(Place, String)>; 2],
    /// Places that only this file has.
    pub left_out: [Vec<Place>; 2],
}

/// A row of a table, or a point between this row and the next one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub row: usize,
    /// 0 at the row, 1 would be the next one.
    pub part: f64,
}

/// Where both tables are read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// Two rows that only differ by rounding have that of the first file.
    pub elevation: f64,
    pub at: [Spot; 2],
}

/// How the rows of two tables belong together.
#[derive(Debug, Clone, PartialEq)]
pub struct Matched {
    /// They are compared as curves.
    pub between_rows: bool,
    pub points: Vec<Point>,
    pub rows_outside: [usize; 2],
}

/// A column at one place.
#[derive(Debug, Clone, PartialEq)]
pub struct Compared {
    /// As for all places, but of this one alone.
    pub row: Row,
    /// For each of [`Matched::points`], or the only one of a single number.
    pub values: Vec<([f64; 2], State)>,
}

/// One place in both files.
#[derive(Debug)]
pub struct Beside {
    pub tables: [Result<Table, String>; 2],
    /// `None` unless both have a curve.
    pub rows: Option<Matched>,
    pub columns: Vec<Compared>,
}

#[derive(Debug)]
pub struct Comparison {
    pub files: [Catalog; 2],
    /// Of the contents that were compared.
    pub sha256: [[u8; 32]; 2],
    /// `ft` or `m`, `None` if neither file says.
    pub unit: Option<&'static str>,
    pub limits: Limits,
    pub rows: Vec<Row>,
    /// Kinds of places that neither file has.
    pub not_in_model: Vec<String>,
    /// What was gone through, to count one place alone.
    counted: Vec<Job>,
}

/// What a thread has found.
fn joined<T>(thread: thread::ScopedJoinHandle<'_, T>) -> T {
    thread.join().expect("it doesn't panic")
}

fn each<T, E>(mut get: impl FnMut(usize) -> Result<T, E>) -> Result<[T; 2], E> {
    Ok([get(0)?, get(1)?])
}

/// A reason with the file it is about.
fn side(f: usize, why: &str) -> String {
    format!("{} file: {why}", ["First", "Second"][f])
}

/// Compares the tables of two files. `None` if it was stopped. `limits` are those of the rules unless
/// given. `say` is told how far it is, from 0 to 1.
pub fn compare(
    first: &Path,
    second: &Path,
    limits: Option<Limits>,
    cancel: &AtomicBool,
    say: &dyn Fn(f64),
) -> Result<Option<Comparison>, Refused> {
    compare_by(first, second, |_| limits, cancel, say)
}

/// Choose tolerances after reading the current units, which may have changed since the last count.
pub fn compare_by(
    first: &Path,
    second: &Path,
    limits: impl FnOnce(Option<&'static str>) -> Option<Limits>,
    cancel: &AtomicBool,
    say: &dyn Fn(f64),
) -> Result<Option<Comparison>, Refused> {
    let stopped = || cancel.load(Ordering::Relaxed);
    let found = side_by_side([first, second], limits, cancel, &|part| {
        if !stopped() {
            say(part);
        }
    });
    if stopped() {
        return Ok(None);
    }
    found.map(Some)
}

fn side_by_side(
    paths: [&Path; 2],
    limits: impl FnOnce(Option<&'static str>) -> Option<Limits>,
    cancel: &AtomicBool,
    say: &dyn Fn(f64),
) -> Result<Comparison, Refused> {
    let no = |f: usize, why: Refusal| {
        let detail = match &why {
            Refusal::File(_, detail) => Some(detail.clone()).filter(|d| !d.is_empty()),
            _ => None,
        };
        let reason = side(f, &format!("{why}."));
        Refused { reason, detail }
    };
    let hash = |f: usize| {
        let file = std::fs::File::open(paths[f]);
        let hash = file.and_then(|file| validate::hash(file, cancel, None, &|_| {}));
        hash.map_err(|e| no(f, tables::unreadable(paths[f], e.to_string())))
    };
    let hashes = || {
        let [a, b] = thread::scope(|s| [0, 1].map(|f| s.spawn(move || hash(f))).map(joined));
        Ok::<_, Refused>([a?, b?])
    };
    say(0.0);
    let sha256 = hashes()?;
    let files = each(|f| tables::open(paths[f]).map_err(|e| no(f, e)))?;
    let units = files.each_ref().map(|c| match c.units.as_deref() {
        Some(tables::US) => Some("ft"),
        Some("SI") => Some("m"),
        _ => None,
    });
    if let [Some(one), Some(other)] = units
        && one != other
    {
        let [one, other] = [one, other].map(|u| if u == "ft" { "feet" } else { "metres" });
        let why = format!("The first file is in {one} and the second one in {other}");
        let reason = format!("{why}, so they aren't compared.");
        let detail = None;
        return Err(Refused { reason, detail });
    }
    let unit = units[0].or(units[1]);
    let limits = limits(unit).unwrap_or(Limits::of(unit.unwrap_or("ft")));
    let run = || {
        let (mut jobs, not_in_model) = jobs(&files, cancel);
        let open = each(|f| open(&files[f]).map_err(|e| no(f, e)))?;
        let work = Work {
            limits,
            unit,
            cancel,
        };
        let total: usize = jobs.iter().flat_map(|j| &j.count).sum();
        let done = Cell::new(0);
        let tick = || {
            say(0.3 + 0.6 * (done.get() as f64 / total as f64).min(1.0));
            done.set(done.get() + STEP);
        };
        let mut rows = Vec::new();
        for job in &mut jobs {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let sources = [0, 1].map(|f| work.source(job, f, &files[f], &open[f]));
            rows.extend(work.sheet(job, sources, &tick).into_iter().map(|c| c.row));
            job.names = Vec::new();
        }
        Ok::<_, Refused>((rows, jobs, not_in_model))
    };
    let found = run();
    say(0.9);
    let now = hashes()?;
    if now != sha256 {
        let changed = Refusal::File("Out of date: the file has changed", String::new());
        return Err(no(usize::from(now[0] == sha256[0]), changed));
    }
    // Only now, because a file that isn't what it was can be the reason of anything.
    let (rows, counted, not_in_model) = found?;
    say(1.0);
    Ok(Comparison {
        files,
        sha256,
        unit,
        limits,
        rows,
        not_in_model,
        counted,
    })
}

fn open(file: &Catalog) -> Result<Hdf, Refusal> {
    results::open(&file.path).map_err(|e| tables::unreadable(&file.path, e))
}

/// A table of one kind of place.
#[derive(Debug)]
struct Job {
    kind: Kind,
    sheet: &'static Sheet,
    /// How many places both files have, or why none is compared.
    count: Answer<usize>,
    /// What the mesh says: how many cells or faces there are, and how many with the ghost cells of
    /// each file. Nothing of that is read again.
    size: (usize, [usize; 2]),
    /// Their names and rows. Cells and faces have the same number in both.
    names: Vec<(Place, [usize; 2])>,
    left_out: [Vec<Place>; 2],
    /// Those of its table in each file, once it is looked for.
    columns: [Vec<Column>; 2],
}

impl Job {
    fn new(kind: Kind, sheet: &'static Sheet, count: Answer<usize>) -> Self {
        Self {
            kind,
            sheet,
            count,
            size: Default::default(),
            names: Vec::new(),
            left_out: Default::default(),
            columns: Default::default(),
        }
    }

    fn place(&self, i: usize) -> (Place, [usize; 2]) {
        let number = || (Place::Number(i), [i; 2]);
        self.names.get(i).cloned().unwrap_or_else(number)
    }
}

/// Everything there is to compare, and the kinds of places that neither file has.
fn jobs(files: &[Catalog; 2], cancel: &AtomicBool) -> (Vec<Job>, Vec<String>) {
    let mut jobs = Vec::new();
    let mut nowhere = Vec::new();
    let areas = files.iter().flat_map(|file| &file.areas);
    let areas: BTreeSet<&str> = areas.map(|area| &*area.name).collect();
    if areas.is_empty() {
        nowhere.push("2D areas".into());
    }
    let paths = files.each_ref().map(|file| &*file.path);
    for name in areas {
        let area = files.each_ref().map(|file| file.area(name));
        let size = match &area {
            [Ok(a), Ok(b)] => {
                validate::same_mesh(paths, name, [&a.group, &b.group], cancel).map_err(|e| e.reason)
            }
            [a, _] => {
                let why = format!("no 2D area {name}: not in this model");
                Err(side(usize::from(a.is_ok()), &why))
            }
        };
        // What the file says of itself is where the one-place view takes its ghost cells from.
        let mut says = area.iter().flatten().filter_map(|a| a.real_cells);
        let size = size.and_then(|size| match says.find(|says| *says != size[0].0) {
            Some(n) => Err(format!(
                "2D area {name} says {n} cells, and its mesh has {}",
                size[0].0
            )),
            None => Ok(size),
        });
        let of_cells = CELLS.iter().map(|s| (s, Kind::Cells(name.into()), 0));
        let of_faces = FACES.iter().map(|s| (s, Kind::Faces(name.into()), 1));
        jobs.extend(of_cells.chain(of_faces).map(|(sheet, kind, of)| {
            let own = size.clone().map(|size| size[of]);
            let mut job = Job::new(kind, sheet, own.clone().map(|own| own.0));
            job.size = own.unwrap_or_default();
            job
        }));
    }
    let sections = files.each_ref().map(|file| {
        let all = file.sections.iter();
        let all = all.map(|x| vec![x.river.clone(), x.reach.clone(), x.station.clone()]);
        all.collect::<Vec<_>>()
    });
    let storage = files.each_ref().map(|file| {
        let all = file.storage.iter().map(|a| vec![a.name.clone()]);
        all.collect()
    });
    for (kind, names, sheets) in [
        (Kind::CrossSections, sections, &[SECTIONS][..]),
        (Kind::StorageAreas, storage, &[STORAGE, SIMPLE]),
    ] {
        if names.iter().all(Vec::is_empty) {
            nowhere.push(kind.to_string());
        }
        jobs.extend(sheets.iter().filter_map(|s| named(files, &kind, s, &names)));
    }
    (jobs, nowhere)
}

fn simple(area: &StorageArea) -> bool {
    area.mode.as_deref() == Some("Simple Area")
}

/// Whether the place with these rows in the two files belongs to a table. A storage area without a
/// curve has other numbers than one with a curve. One that has it in one file only is in both tables.
fn belongs(files: &[Catalog; 2], sheet: &Sheet, rows: [Option<usize>; 2]) -> bool {
    let without = sheet.0 == SIMPLE.0;
    let own = |f: usize| rows[f].is_some_and(|i| simple(&files[f].storage[i]) == without);
    !without && sheet.0 != STORAGE.0 || own(0) || own(1)
}

/// A table of places that have names, which are the same places if the names are. `None` if none
/// belongs to it.
fn named(
    files: &[Catalog; 2],
    kind: &Kind,
    sheet: &'static Sheet,
    all: &[Vec<Vec<String>>; 2],
) -> Option<Job> {
    let mut rows: BTreeMap<&[String], [Option<usize>; 2]> = BTreeMap::new();
    let mut against = None;
    for (f, all) in all.iter().enumerate() {
        let mut say = |why: String| against = Some(side(f, &why));
        if all.is_empty() {
            say(format!("no {kind}: not in this model"));
        }
        for (i, name) in all.iter().enumerate() {
            if name.iter().any(String::is_empty) {
                say(format!("one of the {kind} is without a name"));
            }
            if rows.entry(name).or_default()[f].replace(i).is_some() {
                say(format!("two {kind} have the same name"));
            }
        }
    }
    rows.retain(|_, rows| belongs(files, sheet, *rows));
    if rows.is_empty() {
        return None;
    }
    let mut job = Job::new(kind.clone(), sheet, Ok(0));
    for (name, rows) in rows {
        let name = Place::Name(name.to_vec());
        match rows {
            [Some(a), Some(b)] => job.names.push((name, [a, b])),
            [a, _] => job.left_out[usize::from(a.is_none())].push(name),
        }
    }
    job.count = against.map_or(Ok(job.names.len()), Err);
    Some(job)
}

/// A table of one file. Only some blocks of it are held.
#[derive(Default, Clone)]
struct Source<'a> {
    columns: Vec<Column>,
    elevation: Option<usize>,
    /// Where the rows of each place begin, and how many there are. `None` if each has the one with
    /// its number.
    index: Option<Arc<Vec<[i32; 2]>>>,
    /// `None` if all of it is held.
    data: Option<Dataset<'a>>,
    rows: usize,
    blocks: HashMap<usize, Vec<Number>>,
    /// Why a place without rows has none.
    none: String,
    /// The rows of the place that was looked for last, and their elevations.
    found: Vec<Number>,
    levels: Vec<f64>,
}

/// The numbers of a place without a curve, in the order of these columns.
fn singles(all: &[Single], columns: &[Column]) -> Vec<Number> {
    let own = |column: &Column| {
        let own = all.iter().find(|s| s.column.stored == column.stored);
        own.map_or(Number::Double(f64::NAN), |s| s.value)
    };
    columns.iter().map(own).collect()
}

impl Source<'_> {
    /// The table of one place that was read already, with these columns.
    fn of(table: &Answer<Table>, elevation: &str, columns: &[Column]) -> Answer<Self> {
        let table = table.as_ref().map_err(Clone::clone)?;
        let none = table.singles.is_empty() && table.not_recorded.is_empty();
        let (values, none) = match &table.curve {
            _ if elevation.is_empty() && none => (Vec::new(), HAS_CURVE),
            _ if elevation.is_empty() => (singles(&table.singles, columns), ""),
            Ok(curve) => (curve.values.clone(), ""),
            Err(why) => (Vec::new(), &**why),
        };
        let rows = values.len() / columns.len().max(1);
        Ok(Self {
            columns: columns.to_vec(),
            elevation: columns.iter().position(|c| c.stored == elevation),
            index: Some(Arc::new(vec![[0, rows as i32]])),
            rows,
            blocks: HashMap::from([(0, values)]),
            none: none.into(),
            ..Self::default()
        })
    }

    fn range(&self, i: usize) -> [i32; 2] {
        self.index.as_ref().map_or([i as i32, 1], |all| all[i])
    }

    /// Looks for the rows of a place. The inner error is why it has none, the outer one that the
    /// file can't be read.
    fn find(&mut self, i: usize) -> Answer<Answer<()>> {
        let range = self.range(i);
        let [Ok(start), Ok(count)] = range.map(usize::try_from) else {
            let key = ["Count", "Starting Index"][usize::from(range[0] < 0)];
            return Ok(Err(format!("The table has a negative {key}")));
        };
        let (end, wide) = (start + count, self.columns.len());
        let against = if end > self.rows {
            format!("The index points outside the {} rows", self.rows)
        } else if count == 0 {
            self.none.clone()
        } else if count * wide > BLOCK * BLOCKS {
            format!("The index asks for {count} rows, which no place has")
        } else {
            String::new()
        };
        if !against.is_empty() {
            return Ok(Err(against));
        }
        let high = match self.data {
            Some(_) => (BLOCK / wide).max(1),
            None => self.rows,
        };
        self.found.clear();
        for block in start / high..=(end - 1) / high {
            let from = block * high;
            if let Some(data) = &self.data
                && !self.blocks.contains_key(&block)
            {
                if self.blocks.len() == BLOCKS {
                    self.blocks.clear();
                }
                let read = tables::numbers(data.read(from, high.min(self.rows - from))?)?;
                self.blocks.insert(block, read);
            }
            let part = start.max(from) - from..end.min(from + high) - from;
            let part = part.start * wide..part.end * wide;
            self.found.extend_from_slice(&self.blocks[&block][part]);
        }
        self.levels.clear();
        let Some(z) = self.elevation else {
            self.levels.push(f64::NAN);
            return Ok(Ok(()));
        };
        let levels = self.found.iter().skip(z).step_by(wide);
        self.levels.extend(levels.map(Number::value));
        Ok(tables::orderly(&self.found, wide, z))
    }

    /// A number of that place, and whether the file keeps it in 32 bits.
    fn at(&self, spot: Spot, column: usize) -> (f64, bool) {
        let at = |row: usize| self.found[row * self.columns.len() + column];
        let single = matches!(at(spot.row), Number::Float(_));
        let mut value = at(spot.row).value();
        if spot.part > 0.0 {
            value += (at(spot.row + 1).value() - value) * spot.part;
        }
        (value, single)
    }
}

/// How many 32-bit numbers two elevations are apart.
fn steps(a: f64, b: f64) -> u64 {
    let place = |x: f64| {
        let bits = (x as f32).to_bits();
        let size = i64::from(bits & 0x7fff_ffff);
        if bits >> 31 == 1 { -size } else { size }
    };
    place(a).abs_diff(place(b))
}

fn on(row: usize) -> Spot {
    Spot { row, part: 0.0 }
}

/// Rule 3.6: rows with rows, or between them where either table has one.
fn matched([a, b]: [&[f64]; 2]) -> Matched {
    if a.len() == b.len() && a.iter().zip(b).all(|(a, b)| steps(*a, *b) <= 2) {
        let points = a.iter().enumerate().map(|(i, z)| Point {
            elevation: *z,
            at: [on(i); 2],
        });
        return Matched {
            between_rows: false,
            points: points.collect(),
            rows_outside: [0; 2],
        };
    }
    let low = a[0].max(b[0]);
    let high = a[a.len() - 1].min(b[b.len() - 1]);
    let common = |z: &f64| (low..=high).contains(z);
    let mut all: Vec<_> = a.iter().chain(b).copied().filter(common).collect();
    all.sort_by(f64::total_cmp);
    all.dedup();
    let mut points = Vec::with_capacity(all.len());
    for elevation in all {
        let ends = [a, b].map(|z| {
            let first = z.partition_point(|z| *z < elevation);
            let behind = z.partition_point(|z| *z <= elevation);
            if first < behind {
                return [on(first), on(behind - 1)];
            }
            let (from, to) = (z[first - 1], z[first]);
            let part = (elevation - from) / (to - from);
            [Spot {
                row: first - 1,
                part,
            }; 2]
        });
        let mut add = |end: usize| {
            let at = ends.map(|e| e[end]);
            points.push(Point { elevation, at });
        };
        add(0);
        // A jump: below it ends one line, and the next one begins above.
        if ends.iter().any(|e| e[0] != e[1]) {
            add(1);
        }
    }
    Matched {
        between_rows: true,
        points,
        rows_outside: [a, b].map(|z| z.iter().filter(|z| !common(z)).count()),
    }
}

/// What of a table a row is about.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Lowest,
    Highest,
    Column,
}

/// A row while it is counted.
struct Count {
    row: Row,
    part: Part,
    /// Where its column is in both files.
    at: [usize; 2],
    tally: Tally,
    /// Only kept if there is one place.
    values: Option<Vec<([f64; 2], State)>>,
}

impl Count {
    /// Counts two numbers, and says what they are.
    fn see(&mut self, i: usize, sources: &[Source; 2], point: &Point) -> (Word, State) {
        let read: [_; 2] = from_fn(|f| sources[f].at(point.at[f], self.at[f]));
        let pair = read.map(|r| r.0);
        let tolerance = self.row.tolerance.map_or(0.0, |t| t.at(pair));
        let seen = Seen::Values(pair, read.map(|r| r.1));
        let largest = self.tally.size();
        self.tally.see(0, i, seen, tolerance);
        if self.tally.size() > largest {
            self.row.elevation = Some(point.elevation).filter(|z| z.is_finite());
        }
        let state = seen.state(tolerance);
        if let Some(values) = &mut self.values {
            values.push((pair, state));
        }
        let word = match state {
            State::Inside if pair[0] == pair[1] => Word::Identical,
            State::Inside => Word::WithinTolerance,
            State::MissingBoth => Word::NotCompared,
            _ => Word::Differs,
        };
        (word, state)
    }

    /// Counts a place that has this table in both files.
    fn both(&mut self, i: usize, place: &Place, sources: &[Source; 2], matched: &Matched) {
        let rows = sources.each_ref().map(|s| s.levels.len());
        self.row.other_row_count += u64::from(rows[0] != rows[1]);
        let end = |at: [usize; 2]| Point {
            elevation: f64::NAN,
            at: at.map(on),
        };
        let part = self.part;
        // The words of its numbers make its own as those of the places make that of the row.
        let (mut words, mut missing) = (Places::default(), [false; 2]);
        let mut see = |point: &Point| {
            let (word, state) = self.see(i, sources, point);
            words.add(word);
            missing[0] |= state == State::MissingFirst;
            missing[1] |= state == State::MissingSecond;
        };
        match part {
            Part::Lowest => see(&end([0; 2])),
            Part::Highest => see(&end(rows.map(|n| n - 1))),
            Part::Column => matched.points.iter().for_each(see),
        }
        let mut word = words.word(&Default::default());
        let mut why = missing.map(|lacks| lacks.then(|| "A number is missing".into()));
        if word == Word::NotCompared {
            why[0] = Some(match matched.points.is_empty() {
                true => "The tables have no elevation in common".into(),
                false => "A number is missing in both files".into(),
            });
        }
        if part == Part::Column {
            for (all, more) in self.row.rows_outside.iter_mut().zip(matched.rows_outside) {
                *all += more as u64;
            }
            if matched.between_rows && !matched.points.is_empty() {
                self.row.between_rows += 1;
                if word == Word::Identical {
                    word = Word::WithinTolerance;
                }
            }
        }
        self.add(word, place, &why);
    }

    /// Counts a place whose table one of the files lacks, or both.
    fn lacking(&mut self, place: &Place, why: &[Option<String>; 2]) {
        if why.iter().all(Option::is_some) {
            return self.add(Word::NotCompared, place, why);
        }
        for (missing, why) in self.row.tables_missing.iter_mut().zip(why) {
            *missing += u64::from(why.is_some());
        }
        self.add(Word::Differs, place, why);
    }

    fn add(&mut self, word: Word, place: &Place, why: &[Option<String>; 2]) {
        self.row.places.add(word);
        for (first, why) in self.row.first_missing.iter_mut().zip(why) {
            if let (Word::Differs, None, Some(why)) = (word, &first, why) {
                *first = Some((place.clone(), why.clone()));
            }
        }
        if let (Word::NotCompared, None, Some(why)) = (word, &self.row.reason, &why[0]) {
            let place = on_map(&self.row.kind, place).map_or_else(String::new, |p| p.to_string());
            self.row.reason = Some(format!("{place}: {why}"));
        }
    }

    /// Adds what was counted at the places behind these.
    fn join(&mut self, next: Self) {
        let (row, more) = (&mut self.row, next.row);
        if next.tally.size() > self.tally.size() {
            row.elevation = more.elevation;
        }
        self.tally.join(next.tally);
        row.places.identical += more.places.identical;
        row.places.within += more.places.within;
        row.places.differs += more.places.differs;
        row.places.not_compared += more.places.not_compared;
        row.between_rows += more.between_rows;
        row.other_row_count += more.other_row_count;
        for f in 0..2 {
            row.rows_outside[f] += more.rows_outside[f];
            row.tables_missing[f] += more.tables_missing[f];
        }
        for (first, next) in row.first_missing.iter_mut().zip(more.first_missing) {
            *first = first.take().or(next);
        }
        row.reason = row.reason.take().or(more.reason);
    }

    fn done(mut self, job: &Job) -> Compared {
        let mut row = self.row;
        row.numbers = self.tally.numbers(|i| job.place(i).0, [None; 2]);
        row.word = row.places.word(&row.left_out);
        let values = self.values.unwrap_or_default();
        Compared { row, values }
    }
}

struct Work<'a> {
    limits: Limits,
    unit: Option<&'static str>,
    cancel: &'a AtomicBool,
}

impl Work<'_> {
    /// What a column is counted against. Its unit says it, or why it can't be compared.
    fn check(&self, column: &Column, sheet: &str) -> Answer<Tolerance> {
        let level = ["Elevation", "Z", "Minimum Elevation", "Min Elev"];
        let level = level.contains(&&*column.stored);
        let storage = [STORAGE.0, SIMPLE.0].contains(&sheet);
        let limits = &self.limits;
        let unit = &*column.unit;
        let (limit, metric) = match unit {
            _ if !column.compare && unit.starts_with("unit") => return Err(unit.into()),
            _ if !column.compare => return Err("this program doesn't know this column".into()),
            "" if ["Alpha", "Beta"].contains(&&*column.stored) => return Ok(limits.coefficient),
            "" => return Ok(limits.roughness),
            "ft" | "m" if level => (limits.elevation, unit == "m"),
            "ft" | "m" => (limits.length, unit == "m"),
            "acres" => (limits.storage_area, false),
            "acre-feet" => (limits.storage_volume, false),
            "m²" if storage => (limits.storage_area, true),
            "m³" if storage => (limits.storage_volume, true),
            "ft²" | "m²" => (limits.area, unit == "m²"),
            "ft³" | "m³" => (limits.cell_volume, unit == "m³"),
            "ft³/s" => (limits.conveyance, false),
            "m³/s" => (limits.conveyance, true),
            _ => return Err(format!("this program doesn't know the unit {unit}")),
        };
        if metric != (self.unit == Some("m")) {
            return Err(format!("the unit is {unit}, which the model doesn't have"));
        }
        Ok(limit)
    }

    /// The rows of a table, with nothing counted yet: its lowest and highest elevation, and every
    /// column that either file has or the rules name.
    fn counts(&self, job: &Job, places: usize, values: usize) -> Vec<Count> {
        let Sheet(source, elevation, always) = *job.sheet;
        // A file without any for these places has those of the other.
        let columns: [&[Column]; 2] = from_fn(|f| match &job.columns[f][..] {
            [] => &job.columns[1 - f],
            own => own,
        });
        let mut names = match elevation {
            "" => Vec::new(),
            z => vec![(z, Part::Lowest), (z, Part::Highest)],
        };
        let there = columns.iter().flat_map(|c| c.iter().map(|c| &*c.stored));
        for name in there.chain(always.iter().copied()) {
            if names.iter().all(|(n, _)| *n != name) {
                names.push((name, Part::Column));
            }
        }
        let one = |(name, part)| {
            let at = columns.map(|c| c.iter().position(|c| c.stored == name));
            let own: [_; 2] = from_fn(|f| at[f].map(|i| &columns[f][i]));
            let system = self.unit.filter(|u| *u == "ft").map(|_| tables::US);
            let any = own[0].or(own[1]).cloned();
            let any = any.unwrap_or_else(|| tables::column(name, "", system, source));
            let limits = each(|f| {
                let limit = match own[f] {
                    Some(column) => self.check(column, source),
                    None if columns[f].is_empty() => Err("The table is empty".into()),
                    None => Err(format!("it has no column {}", any.name)),
                };
                limit.map_err(|why| side(f, &why))
            });
            let limit = match (limits, own.map(|c| c.map(|c| &c.unit))) {
                (Ok(_), [Some(a), Some(b)]) if a != b => {
                    Err(format!("In the first file in {a}, in the second in {b}"))
                }
                (limits, _) => limits.map(|l| l[0]),
            };
            let row = Row {
                kind: job.kind.clone(),
                column: match part {
                    Part::Lowest => "Lowest elevation".into(),
                    Part::Highest => "Highest elevation".into(),
                    Part::Column => any.name,
                },
                unit: any.unit,
                tolerance: limit.as_ref().ok().copied(),
                word: Word::NotCompared,
                reason: limit.err(),
                places: Places::default(),
                numbers: Differences::default(),
                elevation: None,
                between_rows: 0,
                rows_outside: [0; 2],
                other_row_count: 0,
                tables_missing: [0; 2],
                first_missing: [None, None],
                left_out: job.left_out.clone(),
            };
            Count {
                row,
                part,
                at: at.map(Option::unwrap_or_default),
                tally: Tally::of(places, values, usize::MAX),
                values: (places == 1).then(Vec::new),
            }
        };
        names.into_iter().map(one).collect()
    }

    /// A table of one of the files, or why it isn't there for all places.
    fn source<'a>(&self, job: &Job, f: usize, file: &Catalog, open: &'a Hdf) -> Answer<Source<'a>> {
        let Sheet(name, elevation, always) = *job.sheet;
        let system = file.units.as_deref();
        // For how many places it has to be, or else with those of ghost cells, or of what isn't a
        // cross section.
        let (group, need, all) = match &job.kind {
            Kind::Cells(area) | Kind::Faces(area) => {
                (file.area(area)?.path(), job.count.clone()?, job.size.1[f])
            }
            Kind::CrossSections => {
                let all = file.unassigned_rows().end;
                (file.section_tables.clone()?, file.sections.len(), all)
            }
            _ => (SA.into(), file.storage.len(), file.storage.len()),
        };
        let none = match name {
            _ if name == SIMPLE.0 => HAS_CURVE,
            _ if name == STORAGE.0 => tables::NO_CURVE,
            _ => "The table is empty",
        };
        let mut source = Source {
            none: none.into(),
            ..Source::default()
        };
        if name == SIMPLE.0 {
            let columns = always.iter();
            let columns = columns.map(|key| tables::column(key, "", system, name));
            source.columns = columns.collect();
            let all = file.storage.iter();
            let index = all.clone().enumerate();
            let index = index.map(|(i, area)| [i as i32, i32::from(simple(area))]);
            source.index = Some(Arc::new(index.collect()));
            let values = all.flat_map(|area| singles(&area.simple, &source.columns));
            source.blocks.insert(0, values.collect());
            source.rows = need;
            return Ok(source);
        }
        let storage = name == STORAGE.0;
        if storage && !file.storage.iter().any(|a| a.needs_curve) {
            // Such a file needs no table, so it isn't one that lacks it.
            source.index = Some(Arc::new(vec![[0; 2]; need]));
            return Ok(source);
        }
        let stem = if storage { "Volume Elevation" } else { name };
        let there = open.group_members(&group);
        let there = there.map_err(|e| e.to_string())?.datasets;
        let table = |end: &str, system, name| match there.contains(&format!("{stem}{end}")) {
            true => Dataset::new(open, format!("{group}/{stem}{end}"), system, name),
            false => Err(tables::MAKE.into()),
        };
        let values = match elevation {
            "" => "",
            _ if name == SECTIONS.0 => " Value",
            _ => " Values",
        };
        let data = table(values, system, name)?;
        let index = match elevation {
            "" => None,
            _ => Some(table(" Info", None, "")?),
        };
        // Before anything is read or held: a damaged file can say any number.
        let count = index.as_ref().map_or(data.rows, |index| index.rows);
        if count != need && count != all {
            return Err(format!("the table is for {count} places instead of {need}"));
        }
        source.columns = data.columns.clone();
        for column in &mut source.columns {
            let unit = column.unit.replace("cfs", "ft³/s");
            column.unit = unit.replace("cms", "m³/s");
        }
        source.rows = data.rows;
        if let Some(index) = index {
            let z = data.position(elevation)?;
            // Without a unit it is still the same in both files.
            if data.columns[z].unit != "unit not recorded" {
                self.check(&data.columns[z], name)?;
            }
            source.elevation = Some(z);
            let mut index = self.index(&index, need)?;
            if storage {
                let none = index.iter_mut().zip(&file.storage);
                let none = none.filter(|(_, area)| !area.has_curve);
                none.for_each(|(rows, _)| *rows = [0; 2]);
            }
            source.index = Some(Arc::new(index));
        }
        source.data = Some(data);
        Ok(source)
    }

    /// Where the rows of each of the first so many places are.
    fn index(&self, data: &Dataset, need: usize) -> Answer<Vec<[i32; 2]>> {
        let at = [data.position("Starting Index")?, data.position("Count")?];
        let mut all = Vec::with_capacity(need);
        for from in (0..need).step_by(BLOCK) {
            if self.cancel.load(Ordering::Relaxed) {
                return Err("Stopped".into());
            }
            let NumericValues::I32(read) = data.read(from, BLOCK.min(need - from))? else {
                return Err("Cannot read the table index".into());
            };
            let rows = read.chunks_exact(data.columns.len());
            all.extend(rows.map(|row| at.map(|i| row[i])));
        }
        Ok(all)
    }

    /// Counts a table at all its places. What was against it stays in the job.
    fn sheet(&self, job: &mut Job, sources: [Answer<Source>; 2], tick: &dyn Fn()) -> Vec<Compared> {
        let columns = |s: &Answer<Source>| s.as_ref().map_or(Vec::new(), |s| s.columns.clone());
        job.columns = sources.each_ref().map(columns);
        let found = job.count.clone().and_then(|all| {
            let (job, [a, b]) = (&*job, sources);
            let both = [
                a.map_err(|why| side(0, &why))?,
                b.map_err(|why| side(1, &why))?,
            ];
            let count = |f: usize, i| (both[f].range(i)[1].max(0) as usize).min(both[f].rows);
            let rows = (0..all).map(|i| job.place(i).1);
            let values: usize = rows.map(|[i, j]| count(0, i) + count(1, j)).sum();
            if values > MANY {
                let why = format!("This program doesn't compare more than {MANY} rows");
                return Err(why);
            }
            let high = all.div_ceil(PARTS).max(STEP);
            let parts: Answer<Vec<_>> = thread::scope(|s| {
                let (tell, told) = mpsc::channel();
                let walk = |i| {
                    let part = i..all.min(i + high);
                    let (both, tell) = (both.clone(), tell.clone());
                    s.spawn(move || self.walk(job, part, both, values, &tell))
                };
                let parts: Vec<_> = (0..all).step_by(high).map(walk).collect();
                drop(tell);
                told.iter().for_each(|()| tick());
                parts.into_iter().map(joined).collect()
            });
            let all = parts?.into_iter().reduce(|mut all, next| {
                let both = all.iter_mut().zip(next);
                both.for_each(|(all, next)| all.join(next));
                all
            });
            all.ok_or_else(|| "No place is in both files".into())
        });
        let counts = found.unwrap_or_else(|why| {
            let mut refused = self.counts(job, 0, 0);
            for count in &mut refused {
                count.row.reason = Some(why.clone());
            }
            job.count = Err(why);
            refused
        });
        counts.into_iter().map(|count| count.done(job)).collect()
    }

    fn walk(
        &self,
        job: &Job,
        part: Range<usize>,
        mut sources: [Source; 2],
        values: usize,
        tell: &mpsc::Sender<()>,
    ) -> Answer<Vec<Count>> {
        let mut counts = self.counts(job, part.len(), values);
        for (k, i) in part.enumerate() {
            if self.cancel.load(Ordering::Relaxed) {
                return Err("Stopped".into());
            }
            if k % STEP == 0 {
                tell.send(()).unwrap_or_default();
            }
            let (place, rows) = job.place(i);
            let mut why = [None, None];
            for (f, source) in sources.iter_mut().enumerate() {
                let found = source.find(rows[f]).map_err(|why| side(f, &why))?;
                why[f] = found.err().map(|why| side(f, &why));
            }
            let counts = counts.iter_mut().filter(|c| c.row.tolerance.is_some());
            if why != [None, None] {
                counts.for_each(|c| c.lacking(&place, &why));
                continue;
            }
            let rows = matched(sources.each_ref().map(|s| &s.levels[..]));
            counts.for_each(|c| c.both(k, &place, &sources, &rows));
        }
        Ok(counts)
    }
}

/// A place as the map and the tables name it.
pub fn on_map(kind: &Kind, place: &Place) -> Option<tables::Place> {
    Some(match (kind, place) {
        (Kind::Cells(area), Place::Number(i)) => tables::Place::Cell(area.clone(), *i),
        (Kind::Faces(area), Place::Number(i)) => tables::Place::Face(area.clone(), *i),
        (Kind::CrossSections, Place::Name(name)) => {
            let [river, reach, station] = <[String; 3]>::try_from(name.clone()).ok()?;
            tables::Place::Section(river, reach, station)
        }
        (_, Place::Name(name)) => tables::Place::Storage(name.concat()),
        _ => return None,
    })
}

/// A map place as the comparison names it, including in the lists of places in one file only.
pub fn as_counted(place: &tables::Place) -> (Kind, Place) {
    use tables::Place::{Cell, Face, Section, Storage};
    match place {
        Cell(area, i) => (Kind::Cells(clean(area)), Place::Number(*i)),
        Face(area, i) => (Kind::Faces(clean(area)), Place::Number(*i)),
        Section(a, b, c) => {
            let name = [a, b, c].map(|s| clean(s));
            (Kind::CrossSections, Place::Name(name.to_vec()))
        }
        Storage(name) => (Kind::StorageAreas, Place::Name(vec![clean(name)])),
    }
}

impl Row {
    /// Where a click on it goes: to the largest difference, or to what only one of the files has.
    pub fn place(&self) -> Option<tables::Place> {
        let largest = self.numbers.largest.as_ref();
        let largest = largest.filter(|l| l.difference != 0.0).map(|l| &l.place);
        let missing = self.first_missing.iter().flatten().map(|m| &m.0).min();
        let place = match self.numbers.outside {
            0 => missing.or(largest),
            _ => largest,
        };
        on_map(&self.kind, place?)
    }
}

impl Comparison {
    /// The tables of one place, as long as the files are what they were, counted against `limits`.
    pub fn place(&self, place: &tables::Place, limits: Limits) -> Result<Beside, Refusal> {
        let (kind, _) = as_counted(place);
        let own = self.counted.iter().find(|job| job.kind == kind);
        let (real, all) = own.map(|job| job.size).unwrap_or_default();
        let read = |f: usize| self.files[f].parts(place.clone(), [all[f], real]);
        let tables = each(|f| match read(f) {
            Err(why @ Refusal::File(..)) => Err(why),
            read => Ok(read.map_err(|why| why.to_string())),
        })?;
        let columns = self.count(place, &tables, limits)?;
        let levels = |f: usize| {
            let curve = tables[f].as_ref().ok()?.curve.as_ref().ok()?;
            let all = curve.values.iter().skip(curve.elevation);
            let all = all.step_by(curve.columns.len()).map(Number::value);
            Some(all.collect::<Vec<_>>())
        };
        let rows = levels(0).zip(levels(1));
        let rows = rows.map(|(a, b)| matched([&a, &b]));
        Ok(Beside {
            tables,
            rows,
            columns,
        })
    }

    /// The columns of [`Beside::tables`], counted like those of all places. It reads no file, so that
    /// one place can be counted against other limits at once.
    pub fn count(
        &self,
        place: &tables::Place,
        tables: &[Result<Table, String>; 2],
        limits: Limits,
    ) -> Result<Vec<Compared>, Refusal> {
        let (kind, name) = as_counted(place);
        let own = self.counted.iter().filter(|job| job.kind == kind);
        // Why none of its kind is compared goes before what is to say of this one.
        let count = own.clone().map(|job| &job.count);
        let count = count.min_by_key(|n| n.is_err()).cloned().transpose()?;
        // A table of another size says nothing about which cells and faces there are.
        let rows = self.files.each_ref().map(|f| match name {
            Place::Number(i) => Some(i),
            _ => f.row(place).ok(),
        });
        if rows.contains(&None) || matches!(name, Place::Number(i) if Some(i) >= count) {
            let why = "Only one of the files has this place, or none, or it is a ghost cell";
            return Err(Refusal::Place(why.into()));
        }
        let work = Work {
            limits,
            unit: self.unit,
            cancel: &AtomicBool::new(false),
        };
        let own = own.filter(|job| belongs(&self.files, job.sheet, rows));
        let columns = own.flat_map(|own| {
            let mut job = Job::new(kind.clone(), own.sheet, own.count.clone().map(|_| 1));
            job.names.push((name.clone(), [0; 2]));
            let source = |f: usize| Source::of(&tables[f], own.sheet.1, &own.columns[f]);
            work.sheet(&mut job, [source(0), source(1)], &|| {})
        });
        Ok(columns.collect())
    }
}

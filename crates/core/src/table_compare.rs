//! The geometry tables of two files side by side. What must be true is in `docs/rules.md`, rules 3.5
//! to 3.7. Every difference is second minus first.

use crate::results;
use crate::tables::{
    self, Catalog, Column, Dataset, Number, Refusal, SA, StorageArea, Table, clean,
};
use crate::validate::{
    self, Differences, Kind, LeftOut, Place, Refused, Seen, State, Tally, Tolerance, Word,
};
use ras_commander_fast_hdf::hdf::{NumericValues, ReadOnlyHdfSession as Hdf};
use std::array::from_fn;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

type Answer<T> = Result<T, String>;

const NO_UNIT: &str = "unit not recorded";
/// The places of a table are counted in so many parts at the same time. Always as many, so that the
/// sums are rounded alike on every computer.
const PARTS: usize = 8;
/// So many numbers of a table are read together, and so many such blocks of each file are held for a
/// part. All together that is half a gigabyte, whatever the size of the files.
const BLOCK: usize = 1 << 17;
const BLOCKS: usize = 16;
/// More rows than this can't be the tables of a model. An index can ask for them all the same.
const MANY: usize = 200_000_000;
/// After so many places it asks whether to stop.
const STEP: usize = 1000;

/// A table of the list in the rules.
#[derive(Debug)]
struct Sheet {
    /// What [`tables`] calls it.
    source: &'static str,
    /// The column with the elevations. Without one each place has one row.
    elevation: &'static str,
    /// The others that it always has.
    columns: &'static [&'static str],
}

const fn sheet(
    source: &'static str,
    elevation: &'static str,
    columns: &'static [&'static str],
) -> Sheet {
    Sheet {
        source,
        elevation,
        columns,
    }
}

const FACE: &[&str] = &["Area", "Wetted Perimeter", "Manning's n"];
const CELLS: [Sheet; 4] = [
    sheet("Cells Volume Elevation", "Elevation", &["Volume"]),
    sheet("Cells Minimum Elevation", "", &["Minimum Elevation"]),
    sheet("Cells Surface Area", "", &["Surface Area"]),
    sheet("Cells Center Manning's n", "", &["Index"]),
];
const FACES: [Sheet; 2] = [
    sheet("Faces Area Elevation", "Z", FACE),
    sheet("Faces Minimum Elevation", "", &["Minimum Elevation"]),
];
const SECTIONS: Sheet = sheet("XSEC", "Elevation", &[]);
const STORAGE: Sheet = sheet("Storage", "Elevation", &["Volume"]);
const SIMPLE: Sheet = sheet("Simple Area", "", &["Avg Area", "Min Elev"]);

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

/// A place without a table or a number that the other file has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub place: Place,
    pub why: String,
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
    /// The first place where only this file lacks a table or a number.
    pub first_missing: [Option<Missing>; 2],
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
    /// What at least one of the files holds and this program can't compare yet.
    pub not_built: Vec<&'static str>,
    jobs: Vec<Job>,
}

fn each<T, E>(mut get: impl FnMut(usize) -> Result<T, E>) -> Result<[T; 2], E> {
    Ok([get(0)?, get(1)?])
}

fn join<T>(thread: thread::ScopedJoinHandle<'_, T>) -> T {
    thread.join().expect("it doesn't panic")
}

/// A reason with the file it is about.
fn side(f: usize, why: &str) -> String {
    format!("{} file: {why}", ["First", "Second"][f])
}

fn refused(reason: String, detail: Option<String>) -> Refused {
    Refused { reason, detail }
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
    let stopped = || cancel.load(Ordering::Relaxed);
    let say = |part| {
        if !stopped() {
            say(part);
        }
    };
    let found = side_by_side([first, second], limits, cancel, &say);
    if stopped() {
        return Ok(None);
    }
    found.map(Some)
}

fn side_by_side(
    paths: [&Path; 2],
    limits: Option<Limits>,
    cancel: &AtomicBool,
    say: &dyn Fn(f64),
) -> Result<Comparison, Refused> {
    let no = |f: usize, why: Refusal| {
        let detail = match &why {
            Refusal::File(_, detail) => Some(detail.clone()).filter(|d| !d.is_empty()),
            _ => None,
        };
        refused(side(f, &format!("{why}.")), detail)
    };
    let hash = |f: usize| {
        let file = std::fs::File::open(paths[f]);
        let hash = file.and_then(|file| validate::hash(file, cancel, None, &|_| {}));
        hash.map_err(|e| no(f, tables::unreadable(paths[f], e.to_string())))
    };
    let hashes = || thread::scope(|s| [0, 1].map(|f| s.spawn(move || hash(f))).map(join));
    say(0.0);
    let [a, b] = hashes();
    let sha256 = [a?, b?];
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
        return Err(refused(format!("{why}, so they aren't compared."), None));
    }
    let unit = units[0].or(units[1]);
    let limits = limits.unwrap_or(Limits::of(unit.unwrap_or("ft")));
    let run = || {
        let (jobs, not_in_model) = jobs(&files, cancel)?;
        let work = Work {
            files: &files,
            open: each(|f| open(&files[f]).map_err(|e| no(f, e)))?,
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
        for job in jobs.iter().take_while(|_| !cancel.load(Ordering::Relaxed)) {
            let counts = work.sheet(job, None, &tick).0.into_iter();
            rows.extend(counts.map(|count| count.done(job, 0)));
        }
        Ok::<_, Refused>((jobs, not_in_model, rows))
    };
    let found = run();
    say(0.9);
    let [a, b] = hashes();
    let now = [a?, b?];
    let changed = Refusal::File("Out of date: the file has changed", String::new());
    if now != sha256 {
        return Err(no(usize::from(now[0] == sha256[0]), changed));
    }
    // Only now, because a file that isn't what it was can be the reason of anything.
    let (jobs, not_in_model, rows) = found?;
    say(1.0);
    let mut not_built: Vec<_> = files.iter().flat_map(|f| &f.not_shown).copied().collect();
    not_built.sort_unstable();
    not_built.dedup();
    Ok(Comparison {
        files,
        sha256,
        unit,
        limits,
        rows,
        not_in_model,
        not_built,
        jobs,
    })
}

fn open(file: &Catalog) -> Result<Hdf, Refusal> {
    results::open(&file.path).map_err(|e| tables::unreadable(&file.path, e))
}

/// A table of one kind of place.
#[derive(Debug, Clone)]
struct Job {
    kind: Kind,
    sheet: &'static Sheet,
    /// How many places both files have, or why none is compared.
    count: Answer<usize>,
    /// Their names and rows. Cells and faces have the same number in both.
    names: Vec<(Vec<String>, [usize; 2])>,
    left_out: [Vec<Place>; 2],
}

impl Job {
    fn place(&self, i: usize) -> (Place, [usize; 2]) {
        match self.names.get(i) {
            Some((name, rows)) => (Place::Name(name.clone()), *rows),
            None => (Place::Number(i), [i; 2]),
        }
    }
}

/// Everything there is to compare, and the kinds of places that neither file has.
fn jobs(files: &[Catalog; 2], cancel: &AtomicBool) -> Result<(Vec<Job>, Vec<String>), Refused> {
    let mut jobs = Vec::new();
    let mut nowhere = Vec::new();
    let mut areas: BTreeMap<&str, [Option<&tables::Area>; 2]> = BTreeMap::new();
    for (f, file) in files.iter().enumerate() {
        for area in &file.areas {
            areas.entry(&area.name).or_default()[f] = Some(area);
        }
    }
    if areas.is_empty() {
        nowhere.push("2D areas".into());
    }
    let groups = areas.iter();
    let groups = groups.filter_map(|(n, [a, b])| Some((*n, [&*(*a)?.group, &*(*b)?.group])));
    let groups: Vec<_> = groups.collect();
    let mut meshes = Vec::new();
    if !groups.is_empty() {
        meshes = validate::same_mesh([&files[0].path, &files[1].path], &groups, cancel)?;
    }
    let mut meshes = meshes.into_iter();
    for (name, area) in areas {
        let size = match area.iter().position(Option::is_none) {
            Some(f) => Err(side(f, &format!("no 2D area {name}: not in this model"))),
            None => meshes.next().expect("one for each").map_err(|e| e.reason),
        };
        // What the file says of itself is where the one-place view takes its ghost cells from.
        let says = area.iter().flatten().filter_map(|a| a.real_cells);
        let size = size.and_then(|size| match says.into_iter().find(|n| *n != size[0]) {
            Some(n) => Err(format!(
                "2D area {name} says {n} cells, and its mesh has {}",
                size[0]
            )),
            None => Ok(size),
        });
        let of_cells = CELLS.iter().map(|s| (s, Kind::Cells(name.into()), 0));
        let of_faces = FACES.iter().map(|s| (s, Kind::Faces(name.into()), 1));
        jobs.extend(of_cells.chain(of_faces).map(|(sheet, kind, of)| Job {
            kind,
            sheet,
            count: size.clone().map(|size| size[of]),
            names: Vec::new(),
            left_out: Default::default(),
        }));
    }
    let names = files.each_ref().map(|file| {
        let all = file.sections.iter();
        let all = all.map(|x| vec![x.river.clone(), x.reach.clone(), x.station.clone()]);
        all.collect()
    });
    jobs.extend(named(Kind::CrossSections, &SECTIONS, names, &mut nowhere));
    let names = files.each_ref().map(|file| {
        let all = file.storage.iter().map(|a| vec![a.name.clone()]);
        all.collect()
    });
    let Some(all) = named(Kind::StorageAreas, &STORAGE, names, &mut nowhere) else {
        return Ok((jobs, nowhere));
    };
    // An area without a curve has other numbers. One that has it in one file only is in both tables.
    for (sheet, without) in [(&STORAGE, false), (&SIMPLE, true)] {
        let has = |area: &StorageArea| simple(area) == without;
        if files.iter().any(|f| f.storage.iter().any(has)) {
            let mut job = all.clone();
            job.sheet = sheet;
            let of = |[a, b]: [usize; 2]| has(&files[0].storage[a]) || has(&files[1].storage[b]);
            job.names.retain(|(_, rows)| of(*rows));
            job.count = job.count.map(|_| job.names.len());
            jobs.push(job);
        }
    }
    Ok((jobs, nowhere))
}

fn simple(area: &StorageArea) -> bool {
    area.mode.as_deref() == Some("Simple Area")
}

/// A table of places that have names, which are the same places if the names are. `None` if neither
/// file has any.
fn named(
    kind: Kind,
    sheet: &'static Sheet,
    all: [Vec<Vec<String>>; 2],
    nowhere: &mut Vec<String>,
) -> Option<Job> {
    if all.iter().all(Vec::is_empty) {
        nowhere.push(kind.to_string());
        return None;
    }
    let mut rows: BTreeMap<Vec<String>, [Option<usize>; 2]> = BTreeMap::new();
    let mut against = None;
    for (f, all) in all.into_iter().enumerate() {
        let mut say = |why: String| against = Some(side(f, &why));
        if all.is_empty() {
            say(format!("no {kind}: not in this model"));
        }
        for (i, name) in all.into_iter().enumerate() {
            if name.last().is_none_or(String::is_empty) {
                say(format!("one of the {kind} is without a name"));
            }
            if rows.entry(name).or_default()[f].replace(i).is_some() {
                say(format!("two {kind} have the same name"));
            }
        }
    }
    let mut names = Vec::new();
    let mut left_out = <[Vec<Place>; 2]>::default();
    for (name, rows) in rows {
        match rows {
            [Some(a), Some(b)] => names.push((name, [a, b])),
            _ => left_out[usize::from(rows[0].is_none())].push(Place::Name(name)),
        }
    }
    Some(Job {
        kind,
        sheet,
        count: against.map_or(Ok(names.len()), Err),
        names,
        left_out,
    })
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
    /// The rows of the place that was looked for last, and their elevations.
    found: Vec<Number>,
    levels: Vec<f64>,
}

impl Source<'_> {
    fn range(&self, i: usize) -> [i32; 2] {
        self.index.as_ref().map_or([i as i32, 1], |all| all[i])
    }

    /// Looks for the rows of a place. The inner error is why it has none, the outer one that the
    /// file can't be read.
    fn find(&mut self, i: usize) -> Answer<Answer<()>> {
        let [Ok(start), Ok(count)] = self.range(i).map(usize::try_from) else {
            return Ok(Err("The index of the table is negative".into()));
        };
        if count == 0 {
            return Ok(Err("The table is empty".into()));
        }
        let end = start + count;
        if end > self.rows {
            let why = format!("The index points outside the {} rows", self.rows);
            return Ok(Err(why));
        }
        let wide = self.columns.len();
        let high = (BLOCK / wide).max(1);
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
        let (value, single) = (
            at(spot.row).value(),
            matches!(at(spot.row), Number::Float(_)),
        );
        if spot.part == 0.0 {
            return (value, single);
        }
        (
            value + (at(spot.row + 1).value() - value) * spot.part,
            single,
        )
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
    /// The size of the largest difference.
    most: f64,
    /// Of the place that is looked at.
    own: Differences,
    /// Every pair of values, if they are wanted.
    values: Option<Vec<([f64; 2], State)>>,
}

impl Count {
    fn see(&mut self, i: usize, sources: &[Source; 2], point: &Point) {
        let read: [_; 2] = from_fn(|f| sources[f].at(point.at[f], self.at[f]));
        let pair = read.map(|r| r.0);
        let tolerance = self.row.tolerance.map_or(0.0, |t| t.at(pair));
        let seen = Seen::Values(pair, read.map(|r| r.1));
        let state = seen.state(tolerance);
        self.tally.see(0, i, seen, tolerance);
        match state {
            State::MissingFirst => self.own.missing[0] += 1,
            State::MissingSecond => self.own.missing[1] += 1,
            State::MissingBoth => self.own.missing_in_both += 1,
            _ => {
                self.own.values += 1;
                self.own.equal += u64::from(pair[0] == pair[1]);
                self.own.outside += u64::from(state != State::Inside);
                let size = (pair[1] - pair[0]).abs();
                if size > self.most {
                    self.most = size;
                    self.row.elevation = Some(point.elevation).filter(|z| z.is_finite());
                }
            }
        }
        if let Some(values) = &mut self.values {
            values.push((pair, state));
        }
    }

    /// Counts a place that has this table in both files.
    fn both(&mut self, i: usize, place: &Place, sources: &[Source; 2], matched: &Matched) {
        let rows = sources.each_ref().map(|s| s.levels.len());
        self.row.other_row_count += u64::from(rows[0] != rows[1]);
        let end = |at: [usize; 2]| Point {
            elevation: f64::NAN,
            at: at.map(on),
        };
        let column = self.part == Part::Column;
        match self.part {
            Part::Lowest => self.see(i, sources, &end([0; 2])),
            Part::Highest => self.see(i, sources, &end(rows.map(|n| n - 1))),
            Part::Column => matched.points.iter().for_each(|p| self.see(i, sources, p)),
        }
        let own = std::mem::take(&mut self.own);
        let mut word = own.word(&LeftOut::default());
        let mut why = own
            .missing
            .map(|n| (n > 0).then(|| "A number is missing".into()));
        if word == Word::NotCompared {
            why[0] = Some(match matched.points.is_empty() {
                true => "The tables have no elevation in common".into(),
                false => "A number is missing in both files".into(),
            });
        }
        if column {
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
                let (place, why) = (place.clone(), why.clone());
                *first = Some(Missing { place, why });
            }
        }
        if let (Word::NotCompared, None, Some(why)) = (word, &self.row.reason, &why[0]) {
            let place = on_map(&self.row.kind, place).map_or_else(String::new, |p| p.to_string());
            self.row.reason = Some(format!("{place}: {why}"));
        }
    }

    /// Adds what was counted at the places behind these.
    fn join(&mut self, next: Self) {
        self.tally.join(next.tally);
        let (row, more) = (&mut self.row, next.row);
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
        if next.most > self.most {
            self.most = next.most;
            row.elevation = more.elevation;
        }
    }

    fn done(mut self, job: &Job, start: usize) -> Row {
        let mut row = self.row;
        row.numbers = self.tally.numbers(|i| job.place(start + i).0, [None; 2]);
        row.word = row.places.word(&job.left_out);
        row.left_out = job.left_out.clone();
        row
    }
}

struct Work<'a> {
    files: &'a [Catalog; 2],
    open: [Hdf; 2],
    limits: Limits,
    unit: Option<&'static str>,
    cancel: &'a AtomicBool,
}

impl Work<'_> {
    /// What a column is counted against. Its unit says it, or why it can't be compared.
    fn check(&self, column: &Column, sheet: &Sheet) -> Answer<Tolerance> {
        let level = ["Elevation", "Z", "Minimum Elevation", "Min Elev"];
        let level = level.contains(&&*column.stored);
        let storage = [STORAGE.source, SIMPLE.source].contains(&sheet.source);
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
            "ft³/s" | "cfs" => (limits.conveyance, false),
            "m³/s" | "cms" => (limits.conveyance, true),
            _ => return Err(format!("this program doesn't know the unit {unit}")),
        };
        if metric != (self.unit == Some("m")) {
            return Err(format!("the unit is {unit}, which the model doesn't have"));
        }
        Ok(limit)
    }

    /// The rows of a table, with nothing counted yet: its lowest and highest elevation, and every
    /// column that either file has or the rules name.
    fn counts(
        &self,
        job: &Job,
        columns: [&[Column]; 2],
        [places, values]: [usize; 2],
    ) -> Vec<Count> {
        let sheet = job.sheet;
        // A file without any for these places has those of the other.
        let columns: [&[Column]; 2] = from_fn(|f| match columns[f] {
            [] => columns[1 - f],
            own => own,
        });
        let mut names = match sheet.elevation {
            "" => Vec::new(),
            z => vec![(z, Part::Lowest), (z, Part::Highest)],
        };
        let there = columns.iter().flat_map(|c| c.iter().map(|c| &*c.stored));
        for name in there.chain(sheet.columns.iter().copied()) {
            if names.iter().all(|(n, _)| *n != name) {
                names.push((name, Part::Column));
            }
        }
        let one = |(name, part)| {
            let at = columns.map(|c| c.iter().position(|c| c.stored == name));
            let own: [_; 2] = from_fn(|f| at[f].map(|i| &columns[f][i]));
            let system = self.unit.filter(|u| *u == "ft").map(|_| tables::US);
            let any = own[0].or(own[1]).cloned();
            let any = any.unwrap_or_else(|| tables::column(name, "", system, sheet.source));
            let limits = each(|f| {
                let limit = match own[f] {
                    Some(column) => self.check(column, sheet),
                    None => Err(format!("it has no column {}", any.name)),
                };
                limit.map_err(|why| side(f, &why))
            });
            let unit = |f: usize| match own[f].map(|c| &*c.unit) {
                Some("cfs") => Some("ft³/s"),
                Some("cms") => Some("m³/s"),
                unit => unit,
            };
            let limit = match (limits, [unit(0), unit(1)]) {
                (Ok(_), [Some(a), Some(b)]) if a != b => {
                    Err(format!("In the first file in {a}, in the second in {b}"))
                }
                (limits, _) => limits.map(|l| l[0]),
            };
            let size = if limit.is_ok() {
                [places, values]
            } else {
                [0; 2]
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
                left_out: Default::default(),
            };
            Count {
                row,
                part,
                at: at.map(Option::unwrap_or_default),
                tally: Tally::of(size[0], size[1], usize::MAX),
                most: -1.0,
                own: Differences::default(),
                values: None,
            }
        };
        names.into_iter().map(one).collect()
    }

    /// A table of one of the files, or why it isn't there for all places.
    fn source(&self, job: &Job, f: usize) -> Answer<Source<'_>> {
        let (file, sheet, name) = (&self.files[f], job.sheet, job.sheet.source);
        let system = file.units.as_deref();
        let mut source = Source::default();
        let (group, need) = match &job.kind {
            Kind::Cells(area) | Kind::Faces(area) => (file.area(area)?.path(), job.count.clone()?),
            Kind::CrossSections => (file.section_tables.clone()?, file.sections.len()),
            _ => (SA.into(), file.storage.len()),
        };
        if name == SIMPLE.source {
            let columns = sheet.columns.iter();
            let columns = columns.map(|key| tables::column(key, "", system, name));
            source.columns = columns.collect();
            let values = file.storage.iter().flat_map(|area| {
                sheet.columns.iter().map(|key| {
                    let own = area.simple.iter().find(|s| s.column.stored == *key);
                    own.map_or(Number::Double(f64::NAN), |s| s.value)
                })
            });
            source.blocks.insert(0, values.collect());
            source.rows = need;
            let index = file.storage.iter().enumerate();
            let index = index.map(|(i, area)| [i as i32, i32::from(simple(area))]);
            source.index = Some(Arc::new(index.collect()));
            return Ok(source);
        }
        let storage = name == STORAGE.source;
        if storage && !file.storage.iter().any(|a| a.has_curve) {
            // Such a file needs no table, so it isn't one that lacks it.
            source.index = Some(Arc::new(vec![[0; 2]; need]));
            return Ok(source);
        }
        let stem = if storage { "Volume Elevation" } else { name };
        let (table, index) = match sheet.elevation {
            "" => (stem.to_owned(), stem.to_owned()),
            _ if name == SECTIONS.source => (format!("{stem} Value"), format!("{stem} Info")),
            _ => (format!("{stem} Values"), format!("{stem} Info")),
        };
        let there = self.open[f].group_members(&group);
        let there = there.map_err(|e| e.to_string())?.datasets;
        if !there.contains(&table) || !there.contains(&index) {
            return Err(tables::MAKE.into());
        }
        let data = Dataset::new(&self.open[f], format!("{group}/{table}"), system, name)?;
        source.columns = data.columns.clone();
        source.rows = data.rows;
        if !sheet.elevation.is_empty() {
            let z = data.position(sheet.elevation)?;
            // Without a unit it is still the same in both files.
            if data.columns[z].unit != NO_UNIT {
                self.check(&data.columns[z], sheet)?;
            }
            source.elevation = Some(z);
            let mut index = self.index(f, format!("{group}/{index}"))?;
            if storage {
                let none = index
                    .iter_mut()
                    .zip(&file.storage)
                    .filter(|(_, a)| !a.has_curve);
                none.for_each(|(rows, _)| *rows = [0; 2]);
            }
            source.index = Some(Arc::new(index));
        }
        let count = source.index.as_ref().map_or(source.rows, |all| all.len());
        let more = matches!(job.kind, Kind::Cells(_) | Kind::CrossSections);
        if count < need || count > need && !more {
            return Err(format!("the table is for {count} places instead of {need}"));
        }
        source.data = Some(data);
        Ok(source)
    }

    fn index(&self, f: usize, path: String) -> Answer<Vec<[i32; 2]>> {
        let data = Dataset::new(&self.open[f], path, None, "")?;
        let at = [data.position("Starting Index")?, data.position("Count")?];
        let mut all = Vec::with_capacity(data.rows);
        for from in (0..data.rows).step_by(BLOCK) {
            let NumericValues::I32(read) = data.read(from, BLOCK.min(data.rows - from))? else {
                return Err("Cannot read the table index".into());
            };
            let rows = read.chunks_exact(data.columns.len());
            all.extend(rows.map(|row| at.map(|i| row[i])));
        }
        Ok(all)
    }

    /// Counts a table at all its places, or at one alone and keeps the values. With it comes how the
    /// rows of the last place belong together.
    fn sheet(&self, job: &Job, only: Option<usize>, tick: &dyn Fn()) -> Walked {
        let all = match (only, &job.count) {
            (Some(i), _) => i..i + 1,
            (None, count) => 0..count.as_ref().map_or(0, |n| *n),
        };
        let source = |f: usize| self.source(job, f).map_err(|why| side(f, &why));
        let sources = [source(0), source(1)];
        let columns = sources.each_ref().map(|s| match s {
            Ok(source) => &source.columns[..],
            Err(_) => &[],
        });
        let mut values = 0;
        if let [Ok(a), Ok(b)] = &sources {
            let count = |s: &Source, i| (s.range(i)[1].max(0) as usize).min(s.rows);
            let rows = all.clone().map(|i| job.place(i).1);
            values = rows.map(|[i, j]| count(a, i) + count(b, j)).sum();
        }
        let high = all.len().div_ceil(PARTS).max(STEP);
        let counts = |places: usize| {
            let mut counts = self.counts(job, columns, [places, values.min(MANY)]);
            if only.is_some() {
                counts.iter_mut().for_each(|c| c.values = Some(Vec::new()));
            }
            counts
        };
        let parts: Vec<_> = all
            .clone()
            .step_by(high)
            .map(|i| i..all.end.min(i + high))
            .collect();
        let parts: Vec<_> = parts
            .into_iter()
            .map(|part| (counts(part.len()), part))
            .collect();
        let mut refused = counts(0);
        let both = job.count.clone().and_then(|_| {
            let [a, b] = sources;
            match values > MANY {
                true => Err(format!(
                    "This program doesn't compare more than {MANY} rows"
                )),
                false => Ok([a?, b?]),
            }
        });
        let walked = both.and_then(|both| {
            thread::scope(|s| {
                let (tell, told) = mpsc::channel();
                let walk = |(counts, part)| {
                    let (both, tell) = (both.clone(), tell.clone());
                    s.spawn(move || self.walk(job, part, both, counts, &tell))
                };
                let all: Vec<_> = parts.into_iter().map(walk).collect();
                drop(tell);
                told.iter().for_each(|()| tick());
                all.into_iter().map(join).collect::<Answer<Vec<_>>>()
            })
        });
        let why = match walked.map(|all| all.into_iter().reduce(joined)) {
            Ok(Some(found)) => return found,
            Ok(None) => "No place is in both files".into(),
            Err(why) => why,
        };
        refused
            .iter_mut()
            .for_each(|c| c.row.reason = Some(why.clone()));
        (refused, None)
    }

    fn walk(
        &self,
        job: &Job,
        part: Range<usize>,
        mut sources: [Source; 2],
        mut counts: Vec<Count>,
        tell: &mpsc::Sender<()>,
    ) -> Answer<Walked> {
        let mut last = None;
        for (k, i) in part.enumerate() {
            if k % STEP == 0 {
                if self.cancel.load(Ordering::Relaxed) {
                    return Err("Stopped".into());
                }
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
            last = Some(rows);
        }
        Ok((counts, last))
    }
}

/// What was counted, and how the rows of the last place belong together.
type Walked = (Vec<Count>, Option<Matched>);

/// The same of two parts, one behind the other.
fn joined((mut first, _): Walked, (second, last): Walked) -> Walked {
    let both = first.iter_mut().zip(second);
    both.for_each(|(first, second)| first.join(second));
    (first, last)
}

/// A place as the map and the tables name it.
fn on_map(kind: &Kind, place: &Place) -> Option<tables::Place> {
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

impl Row {
    /// Where a click on it goes: to the largest difference, or to what only one of the files has.
    pub fn place(&self) -> Option<tables::Place> {
        let largest = self.numbers.largest.as_ref();
        let largest = largest.filter(|l| l.difference != 0.0).map(|l| &l.place);
        let missing = self.first_missing.iter().flatten().map(|m| &m.place).min();
        let place = match self.numbers.outside {
            0 => missing.or(largest),
            _ => largest,
        };
        on_map(&self.kind, place?)
    }
}

impl Comparison {
    /// The tables of one place, as long as the files are what they were.
    pub fn place(&self, place: &tables::Place) -> Result<Beside, Refusal> {
        use tables::Place::{Cell, Face, Section, Storage};
        let (kind, name) = match place {
            Cell(area, i) => (Kind::Cells(clean(area)), Place::Number(*i)),
            Face(area, i) => (Kind::Faces(clean(area)), Place::Number(*i)),
            Section(a, b, c) => {
                let name = [a, b, c].map(|s| clean(s));
                (Kind::CrossSections, Place::Name(name.to_vec()))
            }
            Storage(name) => (Kind::StorageAreas, Place::Name(vec![clean(name)])),
        };
        let tables = each(|f| match self.files[f].read(place.clone()) {
            Err(why @ Refusal::File(..)) => Err(why),
            read => Ok(read.map_err(|why| why.to_string())),
        })?;
        let work = Work {
            files: &self.files,
            open: each(|f| open(&self.files[f]))?,
            limits: self.limits,
            unit: self.unit,
            cancel: &AtomicBool::new(false),
        };
        let (mut rows, mut columns) = (None, Vec::new());
        for job in self.jobs.iter().filter(|job| job.kind == kind) {
            let count = job.count.clone()?;
            let i = match &name {
                Place::Number(i) => Some(*i).filter(|i| *i < count),
                Place::Name(name) => job.names.iter().position(|(n, _)| n == name),
            };
            let Some(i) = i else { continue };
            let (counts, matched) = work.sheet(job, Some(i), &|| {});
            rows = rows.or(matched.filter(|_| !job.sheet.elevation.is_empty()));
            columns.extend(counts.into_iter().map(|mut count| Compared {
                values: count.values.take().unwrap_or_default(),
                row: count.done(job, i),
            }));
        }
        if columns.is_empty() {
            let why = "Only one of the files has this place, or none, or it is a ghost cell";
            return Err(Refusal::Place(why.into()));
        }
        Ok(Beside {
            tables,
            rows,
            columns,
        })
    }
}

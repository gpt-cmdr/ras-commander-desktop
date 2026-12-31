//! One comparison while it is worked out: what both files need for every row, and the rows.

use super::places::Places;
use super::read::{File, Table, Times, last_part, load, moment, number, texts, there, unreadable};
use super::{
    AREA, Kind, Lack, LeftOut, Moment, NAMES, Numbers, Place, Quantity, RESULTS, Row, Settings,
    TIME, Tolerance, Volume, WSE, Why, Window, Word,
};
use crate::results::areas;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

/// Why a row has no numbers.
#[derive(Debug, Clone, Default)]
pub(super) struct Not {
    pub(super) reason: String,
    pub(super) lacks: Vec<Lack>,
    /// What only one of the files has.
    pub(super) places: [Vec<Place>; 2],
}

pub(super) type Got<T> = Result<T, Not>;

impl From<String> for Not {
    fn from(reason: String) -> Self {
        Self {
            reason,
            ..Self::default()
        }
    }
}

impl From<Vec<Lack>> for Not {
    fn from(lacks: Vec<Lack>) -> Self {
        let each: Vec<_> = lacks.iter().map(ToString::to_string).collect();
        Self {
            reason: each.join(" "),
            lacks,
            ..Self::default()
        }
    }
}

pub(super) fn lack(file: usize, what: impl Into<String>, why: Why) -> Lack {
    let what = what.into();
    Lack { file, what, why }
}

/// Something from both files, or everything that is against either.
pub(super) fn from_both<T>(get: impl Fn(usize) -> Got<T>) -> Got<[T; 2]> {
    match (get(0), get(1)) {
        (Ok(a), Ok(b)) => Ok([a, b]),
        (Err(e), Ok(_)) | (Ok(_), Err(e)) => Err(e),
        (Err(mut a), Err(b)) => {
            if a.reason != b.reason {
                a.reason = format!("{} {}", a.reason, b.reason);
            }
            a.lacks.extend(b.lacks);
            Err(a)
        }
    }
}

/// A table has to have as many columns as there are places, or nobody can say which is which.
pub(super) fn fits(file: usize, path: &str, found: usize, wanted: &[usize], what: &str) -> Got<()> {
    if wanted.contains(&found) {
        return Ok(());
    }
    let wanted: Vec<_> = wanted.iter().map(ToString::to_string).collect();
    let why = format!(
        "\"{}\" has {found} {what} instead of {}",
        last_part(path),
        wanted.join(" or ")
    );
    Err(unreadable(file, &why).into())
}

/// A time that both files have, with its row in each.
#[derive(Debug, Clone, Copy)]
pub(super) struct Time {
    pub(super) rows: [usize; 2],
    pub(super) ms: i64,
}

fn common_times(files: &[File; 2]) -> Got<Vec<Time>> {
    let [a, b] = from_both(|i| {
        let times = files[i].times.as_ref();
        times.map_err(|e| format!("The times of the {} can't be used: {e}.", NAMES[i]).into())
    })?;
    let row: BTreeMap<_, _> = b.all.iter().enumerate().map(|(i, t)| (t, i)).collect();
    let both = a.all.iter().enumerate().filter_map(|(i, t)| {
        let rows = [i, *row.get(t)?];
        Some(Time { rows, ms: *t })
    });
    Ok(both.collect())
}

/// The highest value of each place in both files, and when it was.
pub(super) struct Highest {
    pub(super) values: Vec<[f64; 2]>,
    pub(super) ms: Vec<[Option<i64>; 2]>,
}

pub(super) struct Job<'a> {
    pub(super) files: &'a [File; 2],
    /// The times that both files have.
    times: Got<Vec<Time>>,
    unit: &'static str,
    pub(super) set: Settings,
    cancel: &'a AtomicBool,
    say: &'a dyn Fn(f64),
    /// Values read so far, and those there are.
    done: Cell<usize>,
    total: usize,
    pub(super) times_left_out: [Vec<Moment>; 2],
    pub(super) rows: Vec<Row>,
    pub(super) not_in_model: Vec<String>,
}

impl<'a> Job<'a> {
    pub(super) fn new(
        files: &'a [File; 2],
        unit: &'static str,
        set: Settings,
        cancel: &'a AtomicBool,
        say: &'a dyn Fn(f64),
    ) -> Self {
        Self {
            files,
            times: common_times(files),
            unit,
            set,
            cancel,
            say,
            done: Cell::new(0),
            total: 1,
            times_left_out: Default::default(),
            rows: Vec::new(),
            not_in_model: Vec::new(),
        }
    }

    pub(super) fn run(&mut self) -> Result<(), String> {
        if let Ok(both) = &self.times {
            for (file, only) in self.times_left_out.iter_mut().enumerate() {
                let both: Vec<_> = both.iter().map(|t| t.ms).collect();
                let all = self.files[file].times.as_ref().map_or(&[][..], |t| &t.all);
                let all = all.iter().filter(|t| both.binary_search(t).is_err());
                *only = all.copied().map(Moment).collect();
            }
        }
        let own = |file: usize| {
            let s = &self.files[file].s;
            if there(s.group_members("Geometry"))?.is_none() {
                return Err(format!("{} holds no geometry", s.path().display()));
            }
            areas(s)
        };
        let own = [own(0)?, own(1)?];
        let mut names = own[0].clone();
        names.extend(own[1].iter().filter(|n| !own[0].contains(n)).cloned());
        if names.is_empty() {
            self.not_in_model.push("2D areas".into());
        }
        let sizes = names.iter().map(|area| self.size(area));
        self.total = sizes.sum::<usize>().max(1);
        (self.say)(0.0);

        let volume = self.volume("");
        self.push(Quantity::VolumeError, Kind::WholeModel, volume, None);
        // The areas of which nothing is compared, with the reason.
        let mut other = BTreeMap::new();
        for area in names {
            let has = [0, 1].map(|i| own[i].contains(&area));
            let mesh = if has == [true; 2] {
                self.mesh(&area)
            } else {
                let file = usize::from(has[0]);
                let mut not =
                    Not::from(vec![lack(file, format!("2D area {area}"), Why::NotInModel)]);
                not.places[1 - file].push(Place::Name(vec![area.clone()]));
                Err(not)
            };
            if let Err(not) = &mesh {
                other.insert(area.clone(), not.reason.clone());
            }
            self.area(&area, mesh);
        }
        for kind in [
            Kind::CrossSections,
            Kind::StorageAreas,
            Kind::ReferenceLines,
            Kind::BoundaryLines,
        ] {
            let names = [0, 1].map(|file| self.names(file, &kind));
            if names.iter().all(|n| n.as_ref().is_ok_and(Vec::is_empty)) {
                self.not_in_model.push(kind.to_string());
                continue;
            }
            let places = Places::new(&names, &kind);
            match kind {
                Kind::CrossSections | Kind::StorageAreas => self.named(&kind, places),
                _ => self.lines(&kind, places, &other),
            }
        }
        Ok(())
    }

    /// An error once it is stopped, so that nothing more is read.
    pub(super) fn go_on(&self) -> Got<()> {
        match self.cancel.load(Ordering::Relaxed) {
            true => Err("Stopped.".to_owned().into()),
            false => Ok(()),
        }
    }

    /// The values of an area over time in the first file.
    fn size(&self, area: &str) -> usize {
        let columns = |name| {
            let table = self.table(0, &format!("{TIME}/{AREA}/{area}/{name}"));
            table.map_or(0, |t| t.columns)
        };
        let times = self.times.as_ref().map_or(0, Vec::len);
        times * (columns(WSE) + columns("Face Velocity"))
    }

    pub(super) fn told(&self, values: usize) {
        self.done.set(self.done.get() + values);
        (self.say)((self.done.get() as f64 / self.total as f64).min(0.99));
    }

    pub(super) fn table(&self, file: usize, path: &str) -> Got<Table<'a>> {
        self.go_on()?;
        match Table::open(&self.files[file], path.into()) {
            Ok(Some(table)) => Ok(table),
            Ok(None) => Err(vec![lack(file, last_part(path), Why::Unknown)].into()),
            Err(e) => Err(unreadable(file, &e).into()),
        }
    }

    pub(super) fn read_rows(&self, tables: &mut [Table], rows: [usize; 2]) -> Got<()> {
        self.go_on()?;
        load(tables, rows).map_err(|(file, why)| unreadable(file, &why).into())
    }

    /// The times that both files have. There has to be one.
    pub(super) fn both_times(&self) -> Got<&[Time]> {
        match &self.times {
            Ok(times) if times.is_empty() => {
                Err("There is no time that both results have.".to_owned().into())
            }
            Ok(times) => Ok(times),
            Err(not) => Err(not.clone()),
        }
    }

    /// The start of both runs, if they cover the same time. Without that, highest values, flooded
    /// cells and volume errors say nothing about each other.
    pub(super) fn same_window(&self) -> Got<i64> {
        let [a, b] = from_both(|i| {
            let unknown = |e| format!("Which time the {} covers isn't known: {e}.", NAMES[i]);
            Ok(self.files[i].window.as_ref().map_err(unknown)?)
        })?;
        if (a.start, a.end) == (b.start, b.end) {
            return Ok(a.start.0);
        }
        let show = |w: &Window| {
            let early = [", its planned end", ", where it ended early"];
            let early = early[usize::from(w.ended_early)];
            format!("{} to {}{early}", w.start, w.end)
        };
        let (a, b) = (show(a), show(b));
        Err(format!("The runs cover different times: the first {a}, the second {b}.").into())
    }

    /// How many rows a file's tables over time have.
    pub(super) fn rows_of(&self, file: usize) -> usize {
        self.files[file].times.as_ref().map_or(0, |t| t.rows)
    }

    /// A table over time from both files.
    pub(super) fn over_time(&self, path: &str, columns: [&[usize]; 2]) -> Got<Vec<Table<'a>>> {
        let tables = from_both(|file| {
            let table = self.table(file, path)?;
            fits(file, path, table.rows, &[self.rows_of(file)], "times")?;
            fits(file, path, table.columns, columns[file], "columns")?;
            Ok(table)
        });
        tables.map(Vec::from)
    }

    /// A table of highest values from both files, for places with these columns.
    pub(super) fn highest(
        &self,
        path: &str,
        all: [&[usize]; 2],
        columns: &[[usize; 2]],
    ) -> Got<Highest> {
        let start = self.same_window()?;
        let mut tables = from_both(|file| {
            let table = self.table(file, path)?;
            fits(file, path, table.columns, all[file], "columns")?;
            if table.rows == 0 {
                return Err(unreadable(file, "it has no highest values").into());
            }
            Ok(table)
        })?;
        // The first row holds the values and the last one their times, whatever stands between.
        let last = [0, 1].map(|i| tables[i].rows - 1);
        let mut read = |rows: [usize; 2]| -> Got<Vec<[f64; 2]>> {
            self.read_rows(&mut tables, rows)?;
            let lines = [0, 1].map(|i| tables[i].line(rows[i]));
            let pairs = columns.iter().map(|c| [0, 1].map(|i| lines[i].at(c[i])));
            Ok(pairs.collect())
        };
        let values = read([0; 2])?;
        let days = read(last)?.into_iter();
        let ms = days.map(|d| [0, 1].map(|i| moment(start, d[i]).filter(|_| last[i] > 0)));
        Ok(Highest {
            values,
            ms: ms.collect(),
        })
    }

    /// The unit of a quantity and what its differences are counted against.
    fn tolerance(&self, quantity: Quantity) -> (&'static str, Option<Tolerance>) {
        let or = |ft, m| if self.unit == "ft" { ft } else { m };
        let level = Some(Tolerance::Fixed(self.set.water_surface));
        match quantity {
            Quantity::HighestWaterSurface | Quantity::WaterSurface => (self.unit, level),
            Quantity::FloodedCells => (or("ft²", "m²"), level),
            Quantity::HighestVelocity | Quantity::Velocity => {
                (or("ft/s", "m/s"), Some(Tolerance::Fixed(self.set.velocity)))
            }
            Quantity::HighestFlow | Quantity::Flow => {
                let (share, least) = (self.set.flow_share, self.set.flow_least);
                let flow = Tolerance::OfLargest { share, least };
                (or("ft³/s", "m³/s"), Some(flow))
            }
            Quantity::HighestFlowTime => {
                let times = self.files.iter().filter_map(|f| f.times.as_ref().ok());
                let longer = times.filter_map(Times::interval).max();
                let longer = longer.map(|ms| ms as f64 / 1000.0);
                let time = self.set.highest_flow_time.or(longer);
                ("s", time.map(Tolerance::Fixed))
            }
            Quantity::VolumeError => ("", None),
        }
    }

    pub(super) fn push(
        &mut self,
        quantity: Quantity,
        kind: Kind,
        got: Got<Numbers>,
        of: Option<&Places>,
    ) {
        let (unit, tolerance) = self.tolerance(quantity);
        let (numbers, not) = match got {
            Ok(numbers) => (Some(numbers), Not::default()),
            Err(not) => (None, not),
        };
        let over_time = matches!(quantity, Quantity::WaterSurface | Quantity::Velocity | Quantity::Flow)
            // The highest flows of lines are taken from what is written over time.
            || matches!(kind, Kind::ReferenceLines | Kind::BoundaryLines);
        let left_out = LeftOut {
            places: of.map_or(not.places, |places| places.left_out.clone()),
            times: match over_time {
                true => self.times_left_out.each_ref().map(Vec::len),
                false => [0; 2],
            },
        };
        let word = match &numbers {
            _ if quantity == Quantity::VolumeError => None,
            Some(Numbers::Differences(d)) => Some(d.word(&left_out)),
            Some(Numbers::Flooded(f)) => Some(f.word()),
            _ => Some(Word::NotCompared),
        };
        let mut reasons = vec![not.reason];
        reasons.extend(of.map(|places| places.reason.clone()));
        if let (Some(numbers), Some(Word::NotCompared)) = (&numbers, word) {
            reasons.push(self.nothing(numbers));
        }
        reasons.retain(|r| !r.is_empty());
        let by_depth = quantity == Quantity::FloodedCells || matches!(kind, Kind::Faces(_));
        self.rows.push(Row {
            quantity,
            kind,
            unit,
            tolerance,
            wet_depth: by_depth.then_some(self.set.wet_depth),
            numbers,
            left_out,
            lacks: not.lacks,
            word,
            reason: (!reasons.is_empty()).then(|| reasons.join(" ")),
        });
    }

    /// Why a row that was read has no pair of values.
    fn nothing(&self, numbers: &Numbers) -> String {
        let Numbers::Differences(d) = numbers else {
            return "No cell has a number in both results.".into();
        };
        let shallow = format!(
            "beside no cell deeper than {} {} in both results",
            self.set.wet_depth, self.unit
        );
        let why = [
            (d.dry_in_both, "dry in both results"),
            (d.too_shallow, &shallow),
            (d.missing_in_both, "without a number in both results"),
        ];
        let why: Vec<_> = why.iter().filter(|(n, _)| *n > 0).map(|w| w.1).collect();
        if why.is_empty() {
            return "No place is left that both results have.".into();
        }
        format!("Every place is {}.", why.join(" or "))
    }

    /// What both programs say about the volume of water, of the whole model or of an area.
    pub(super) fn volume(&self, of: &str) -> Got<Numbers> {
        self.same_window()?;
        let both = from_both(|file| {
            let read = |of: &str| {
                let path = format!("{RESULTS}/Summary/Volume Accounting{of}");
                let about = there(self.files[file].s.typed_group_attributes(&path));
                about.map_err(|e| unreadable(file, &e))
            };
            let about = read(of)?.unwrap_or_default();
            // Version 6.3.1 names the unit only for the whole model.
            let whole = read("")?.unwrap_or_default();
            let unit = [&about, &whole].map(|a| texts(a, "Vol Accounting in").first());
            if !about.iter().any(|a| a.name == "Error") {
                return Err(vec![lack(file, "Volume Accounting", Why::Unknown)].into());
            }
            Ok(Volume {
                error: number(&about, "Error"),
                unit: unit[0].or(unit[1]).cloned().unwrap_or_default(),
                percent: number(&about, "Error Percent"),
            })
        });
        both.map(Numbers::Volume)
    }

    pub(super) fn counted_against(&self, quantity: Quantity) -> Got<Tolerance> {
        let none = "How long a mapping output interval is isn't known, so there is no tolerance.";
        let (_, tolerance) = self.tolerance(quantity);
        tolerance.ok_or_else(|| none.to_owned().into())
    }
}

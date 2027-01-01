//! One comparison while it is worked out: what both files need for every row, and the rows.

use super::places::{Places, distinct};
use super::read::{File, bad, broken, last_part, moment, number, texts, there};
use super::table::{Holds, Side, Table};
use super::{
    AREA, BLOCKS, HIGHEST, Kind, Lack, LeftOut, Moment, NAMES, Numbers, Place, Quantity, RESULTS,
    Refused, Row, SIZES, Settings, TIME, Tolerance, Volume, WSE, Why, Window, Word,
};
use std::array::from_fn;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

/// What is against a row, or what isn't in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Not {
    pub(super) reason: String,
    /// What the library says about it.
    pub(super) detail: Option<String>,
    pub(super) lacks: Vec<Lack>,
    /// What only one of the files has.
    pub(super) places: [Vec<Place>; 2],
}

pub(super) type Got<T> = Result<T, Not>;

/// The numbers of a row, and what isn't in them.
pub(super) type Found = (Numbers, Not, super::repeats::Ranges);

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

impl From<Not> for Refused {
    fn from(not: Not) -> Self {
        Self {
            reason: not.reason,
            detail: not.detail,
        }
    }
}

impl Not {
    /// Says this as well, unless it has been said.
    pub(super) fn add(&mut self, other: &Self) {
        if !self.reason.contains(&other.reason) {
            self.reason = format!("{} {}", self.reason, other.reason).trim().into();
        }
        if let Some(more) = &other.detail {
            let detail = self.detail.get_or_insert_default();
            if !detail.contains(more) {
                *detail = format!("{detail}\n{more}").trim().into();
            }
        }
        // There can be thousands of both.
        if !other.lacks.is_empty() {
            let known: HashSet<_> = self.lacks.iter().collect();
            let more = other.lacks.iter().filter(|lack| !known.contains(lack));
            let more: Vec<_> = more.cloned().collect();
            self.lacks.extend(more);
        }
        for (places, more) in self.places.iter_mut().zip(&other.places) {
            if !more.is_empty() {
                places.extend(more.iter().cloned());
                places.sort();
            }
        }
    }

    /// The same in another sentence.
    fn within(mut self, sentence: impl Fn(&str) -> String) -> Self {
        self.reason = sentence(self.reason.trim_end_matches('.'));
        self
    }
}

pub(super) fn lack(file: usize, what: impl Into<String>, why: Why) -> Lack {
    let what = what.into();
    Lack { file, what, why }
}

/// The places that a file has no numbers for, or has them only at some of its times. Those with a
/// name are all named. Of cells and faces there can be millions.
pub(super) fn lacking(
    file: usize,
    series: &str,
    kind: &Kind,
    places: impl Iterator<Item = (Place, bool)>,
) -> Not {
    let mut places = places.peekable();
    if let Some((Place::Number(first), _)) = places.peek().cloned() {
        let count = places.count();
        let what = format!("{series}: {count} of the {kind}, the first one {first}");
        return vec![lack(file, what, Why::Unknown)].into();
    }
    let lacks = places.map(|(place, some)| {
        let when = if some { ", at some of the times" } else { "" };
        lack(file, format!("{series}: {place}{when}"), Why::Unknown)
    });
    let mut not = Not::from(lacks.collect::<Vec<_>>());
    if not.lacks.len() > 3 {
        // Naming each of them in a sentence would fill the screen. The lacks do.
        let (file, count) = (NAMES[file], not.lacks.len());
        not.reason =
            format!("The {file} has no \"{series}\" for {count} of the {kind}: unknown why.");
    }
    not
}

/// Something from every file, or everything that is against any.
pub(super) fn from_each<T, const N: usize>(mut get: impl FnMut(usize) -> Got<T>) -> Got<[T; N]> {
    let mut against: Option<Not> = None;
    let got: [_; N] = from_fn(|file| match get(file) {
        Ok(got) => Some(got),
        Err(not) => {
            against.get_or_insert_default().add(&not);
            None
        }
    });
    match against {
        Some(not) => Err(not),
        None => Ok(got.map(|got| got.expect("nothing was against it"))),
    }
}

/// An error once it is stopped, so that nothing more is read.
pub(super) fn stopped(cancel: &AtomicBool) -> Got<()> {
    match cancel.load(Ordering::Relaxed) {
        true => Err("Stopped.".to_owned().into()),
        false => Ok(()),
    }
}

/// The times that both files have.
#[derive(Clone, Default)]
pub(super) struct Common {
    /// The row of each in both files.
    pub(super) rows: Vec<[usize; 2]>,
    pub(super) ms: Vec<i64>,
}

fn common_times(files: [&File; 2]) -> Got<Common> {
    let [a, b] = from_each(|i| {
        let times = files[i].times.as_ref();
        times.map_err(|not| {
            let whole = |why: &str| {
                format!(
                    "The times of the {} can't be used: {why}.",
                    NAMES[files[i].which]
                )
            };
            not.clone().within(whole)
        })
    })?;
    let row: BTreeMap<_, _> = b.all.iter().enumerate().map(|(i, t)| (t, i)).collect();
    let mut both = Common::default();
    for (i, time) in a.all.iter().enumerate() {
        if let Some(other) = row.get(time) {
            both.rows.push([i, *other]);
            both.ms.push(*time);
        }
    }
    Ok(both)
}

/// The highest value of each place in both files, and when it was.
pub(super) struct Highest {
    pub(super) values: Vec<[f64; 2]>,
    pub(super) ms: Vec<[Option<i64>; 2]>,
    pub(super) single: Vec<[bool; 2]>,
}

impl Highest {
    /// Without any number yet.
    pub(super) fn new(places: usize) -> Self {
        Self {
            values: vec![[f64::NAN; 2]; places],
            ms: vec![[None; 2]; places],
            single: vec![[false; 2]; places],
        }
    }
}

pub(super) struct Job<'a> {
    pub(super) repeats: Vec<Job<'a>>,
    pub(super) rejected: std::cell::RefCell<Option<Not>>,
    pub(super) files: [&'a File; 2],
    times: Got<Common>,
    unit: &'static str,
    pub(super) set: Settings,
    pub(super) cancel: &'a AtomicBool,
    say: &'a dyn Fn(f64),
    /// Values compared so far, and those there are.
    done: Cell<usize>,
    pub(super) total: usize,
    /// How many bytes of the largest differences a row over time may hold.
    pub(super) sizes: usize,
    pub(super) times_left_out: [Vec<Moment>; 2],
    pub(super) rows: Vec<Row>,
    pub(super) not_in_model: Vec<String>,
    /// What at least one of the files holds and nothing here compares.
    pub(super) not_built: Vec<&'static str>,
}

impl<'a> Job<'a> {
    pub(super) fn new(
        files: [&'a File; 2],
        unit: &'static str,
        set: Settings,
        cancel: &'a AtomicBool,
        say: &'a dyn Fn(f64),
    ) -> Self {
        Self {
            repeats: Vec::new(),
            rejected: Default::default(),
            files,
            times: common_times(files),
            unit,
            set,
            cancel,
            say,
            done: Cell::new(0),
            total: 1,
            sizes: SIZES,
            times_left_out: Default::default(),
            rows: Vec::new(),
            not_in_model: Vec::new(),
            not_built: Vec::new(),
        }
    }

    pub(super) fn first_only(&self) -> Self {
        Self::new(
            [self.files[0]; 2],
            self.unit,
            self.set,
            self.cancel,
            self.say,
        )
    }

    pub(super) fn run(&mut self) -> Got<()> {
        if let Ok(both) = &self.times {
            for (file, only) in self.times_left_out.iter_mut().enumerate() {
                let all = self.files[file].times.as_ref().map_or(&[][..], |t| &t.all);
                let all = all.iter().filter(|t| both.ms.binary_search(t).is_err());
                *only = all.copied().map(Moment).collect();
            }
        }
        self.not_built = self.find_not_built()?;
        let own: [_; 2] = from_each(|file| self.areas(file))?;
        let listed = from_each::<_, 2>(|file| own[file].1.clone()).map(|_| ());
        let names: BTreeSet<_> = own.iter().flat_map(|(all, _)| all).cloned().collect();
        if names.is_empty() {
            self.not_in_model.push("2D areas".into());
        }
        let sizes = names.iter().map(|area| self.size(area));
        self.total = sizes.fold(4, usize::saturating_add);
        self.go_on()?;
        (self.say)(0.0);

        self.volume(Kind::WholeModel, "");
        // The areas of which nothing is compared, with the reason.
        let mut other = BTreeMap::new();
        for area in names {
            let has = [0, 1].map(|i| own[i].0.contains(&area));
            let mesh = listed.clone().and_then(|()| {
                if has == [true; 2] {
                    return self.mesh(&area);
                }
                let file = usize::from(has[0]);
                let mut not =
                    Not::from(vec![lack(file, format!("2D area {area}"), Why::NotInModel)]);
                not.places[1 - file].push(Place::Name(vec![area.clone()]));
                Err(not)
            });
            if let Err(not) = &mesh {
                other.insert(area.clone(), not.clone());
            }
            self.area(&area, mesh);
        }
        for kind in [
            Kind::CrossSections,
            Kind::StorageAreas,
            Kind::ReferenceLines,
            Kind::BoundaryLines,
        ] {
            self.go_on()?;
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
            self.told(1);
        }
        self.go_on()?;

        Ok(())
    }

    pub(super) fn go_on(&self) -> Got<()> {
        stopped(self.cancel)?;
        if self.repeats.iter().any(|r| r.rejected.borrow().is_some()) {
            return Err(Not::default());
        }
        Ok(())
    }

    /// The 2D areas that a file speaks of, also those of which it holds only a part, and what is
    /// against its list of them.
    pub(super) fn areas(&self, file: usize) -> Got<(Vec<String>, Got<()>)> {
        let from = self.files[file];
        let named = self.geometry_names(file, AREA, ["Name"]);
        let named = named.and_then(|all| distinct(from.which, "2D areas", &all).map(|()| all));
        let mut all = Vec::new();
        for path in ["Geometry", TIME, HIGHEST] {
            all.extend(from.groups(&format!("{path}/{AREA}"))?);
        }
        all.extend(named.iter().flatten().map(ToString::to_string));
        all.sort();
        all.dedup();
        let listed = named.and_then(|_| {
            if all.iter().any(|s| s.trim().is_empty()) {
                return Err(
                    format!("The {} has a 2D area without a name.", NAMES[from.which]).into(),
                );
            }
            Ok(())
        });
        // Without any area to show, nobody would see that the list of them is damaged.
        if all.is_empty() {
            listed.clone()?;
        }
        Ok((all, listed))
    }

    /// The values of an area over time in the first file.
    fn size(&self, area: &str) -> usize {
        let columns = |name| {
            let path = format!("{TIME}/{AREA}/{area}/{name}");
            let table = self.table(0, &path, Holds::Decimals);
            table.map_or(0, |t| t.columns)
        };
        let times = self.times.as_ref().map_or(0, |t| t.ms.len());
        let columns = columns(WSE).saturating_add(columns("Face Velocity"));
        times.saturating_mul(columns)
    }

    /// Says how far it is, unless it is stopped.
    pub(super) fn told(&self, values: usize) {
        self.done.set(self.done.get().saturating_add(values));
        if self.go_on().is_ok() {
            (self.say)((self.done.get() as f64 / self.total as f64).min(0.99));
        }
    }

    pub(super) fn table(&self, file: usize, path: &str, holds: Holds) -> Got<Table<'a>> {
        self.go_on()?;
        let table = Table::open(self.files[file], path, holds)?;
        table
            .ok_or_else(|| vec![lack(self.files[file].which, last_part(path), Why::Unknown)].into())
    }

    /// The times that both files have. There has to be one.
    pub(super) fn both_times(&self) -> Got<&Common> {
        match &self.times {
            Ok(times) if times.ms.is_empty() => {
                Err("There is no time that both results have.".to_owned().into())
            }
            Ok(times) => Ok(times),
            Err(not) => Err(not.clone()),
        }
    }

    /// The rows of a file that lie in the time that both files cover, and their times. If one of
    /// them doesn't say what it covers, its first and its last time do.
    pub(super) fn covered(&self, file: usize) -> Got<Vec<(usize, i64)>> {
        self.times.as_ref().map_err(Clone::clone)?;
        let ends = self.files.iter().filter_map(|f| {
            let times = &f.times.as_ref().ok()?.all;
            Some(match &f.window {
                Ok(w) => (w.start.0, w.end.0),
                Err(_) => (*times.first()?, *times.last()?),
            })
        });
        let ends: Vec<_> = ends.collect();
        let times = self.files[file].times.as_ref().map_err(Clone::clone)?;
        let inside = |ms: i64| ends.iter().all(|(from, to)| (*from..=*to).contains(&ms));
        let all = times.all.iter().copied().enumerate();
        Ok(all.filter(|(_, ms)| inside(*ms)).collect())
    }

    /// The start of both runs, if they cover the same time. Without that, highest values, flooded
    /// cells and volume errors say nothing about each other.
    pub(super) fn same_window(&self) -> Got<i64> {
        let [a, b] = from_each(|i| {
            self.files[i].window.as_ref().map_err(|not| {
                let whole = |why: &str| {
                    format!(
                        "Which time the {} covers isn't known: {why}.",
                        NAMES[self.files[i].which]
                    )
                };
                not.clone().within(whole)
            })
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
        let other = NAMES[self.files[1].which];
        Err(
            format!("The runs cover different times: the first result {a}, the {other} {b}.")
                .into(),
        )
    }

    /// A table over time, with a row for each time and as many columns as one of these.
    pub(super) fn over_time(&self, file: usize, path: &str, columns: &[usize]) -> Got<Table<'a>> {
        let table = self.table(file, path, Holds::Decimals)?;
        self.times.as_ref().map_err(Clone::clone)?;
        let rows = self.files[file].times.as_ref().map_err(Clone::clone)?.rows;
        table.fits(table.rows, &[rows], "times")?;
        table.fits(table.columns, columns, "columns")?;
        Ok(table)
    }

    /// A table of highest values. Its first row holds the values and its last one their times.
    pub(super) fn highest(&self, file: usize, path: &str, columns: &[usize]) -> Got<Table<'a>> {
        let table = self.table(file, path, Holds::Decimals)?;
        table.fits(table.columns, columns, "columns")?;
        if table.rows == 0 {
            return Err(vec![lack(self.files[file].which, last_part(path), Why::Unknown)].into());
        }
        if !path.contains("/2D Flow Areas/") {
            self.check_times(&table, table.columns)?;
        }
        Ok(table)
    }

    pub(super) fn check_times(&self, table: &Table, columns: usize) -> Got<()> {
        self.peak_outside(table, columns)?.map_or(Ok(()), Err)
    }

    /// An unreadable time and a time that contradicts its table have different consequences.
    pub(super) fn peak_outside(&self, table: &Table, columns: usize) -> Got<Option<Not>> {
        let mut outside = None;
        if table.rows > 1 {
            let w = table.file.window.as_ref().map_err(Clone::clone)?;
            let end = table.file.planned_end.unwrap_or(w.end);
            let last = [[table.rows - 1]];
            self.through([table], Side::Of(&last), Side::First(columns), |tile| {
                tile.each(|_, _, [days]| {
                    if let Some(ms) = moment(w.start.0, days, table.single)
                        && !(w.start.0..=end.0).contains(&ms)
                    {
                        outside.get_or_insert(Moment(ms));
                    }
                });
                Ok(())
            })?;
            if let Some(time) = outside {
                return Ok(Some(table.bad(&format!(
                    "has a highest value at {time}, outside the run from {} to {}",
                    w.start, end
                ))));
            }
        }
        Ok(None)
    }

    /// When the highest value in this column was. With a single row the file doesn't say.
    pub(super) fn when(&self, table: &Table, column: usize) -> Got<Option<i64>> {
        let start = table.file.window.as_ref().map_err(Clone::clone)?.start.0;
        let mut days = f64::NAN;
        if table.rows > 1 {
            let (rows, columns) = ([[table.rows - 1]], [[column]]);
            self.through([table], Side::Of(&rows), Side::Of(&columns), |tile| {
                tile.each(|_, _, [value]| days = value);
                Ok(())
            })?;
        }
        Ok(moment(start, days, table.single))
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
                let longer = times.filter_map(|t| t.interval).max();
                let longer = longer.map(|ms| ms as f64 / 1000.0);
                let time = self.set.highest_flow_time.or(longer);
                ("s", time.map(Tolerance::Fixed))
            }
            Quantity::VolumeError => ("", None),
        }
    }

    /// Adds a row. `beside` is what isn't in its numbers.
    pub(super) fn push(
        &mut self,
        quantity: Quantity,
        kind: Kind,
        got: Got<Found>,
        beside: Option<&Not>,
    ) {
        let (unit, tolerance) = self.tolerance(quantity);
        let (numbers, mut not, span) = match got {
            Ok((numbers, not, span)) => (Some(numbers), not, span),
            Err(not) => (None, not, Default::default()),
        };
        if let Some(beside) = beside {
            not.add(beside);
        }
        let over_time = [Quantity::WaterSurface, Quantity::Velocity, Quantity::Flow];
        let left_out = LeftOut {
            places: not.places,
            times: match over_time.contains(&quantity) {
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
        let mut reason = not.reason;
        if let (Some(numbers), Some(Word::NotCompared)) = (&numbers, word) {
            reason = format!("{reason} {}", self.nothing(numbers)).trim().into();
        }
        let by_depth = quantity == Quantity::FloodedCells || matches!(kind, Kind::Faces(_));
        let mut word = word;
        let complete = match &numbers {
            Some(Numbers::Differences(d)) => d.missing == [0; 2],
            Some(Numbers::Flooded(f)) => f.missing == [0; 2],
            _ => false,
        };
        if word == Some(Word::Differs) && complete && !span.outside && span.widest.is_some() {
            word = Some(Word::SameAsRepeats);
        }
        let repeats = span.widest.map(|mut spread| {
            spread.unit = match &numbers {
                Some(Numbers::Flooded(_)) => self.unit.to_owned(),
                Some(Numbers::Volume(pair)) => pair[0].unit.clone(),
                _ => unit.to_owned(),
            };
            spread
        });
        self.rows.push(Row {
            repeats,
            quantity,
            kind,
            unit,
            tolerance,
            wet_depth: by_depth.then_some(self.set.wet_depth),
            numbers,
            left_out,
            lacks: not.lacks,
            word,
            reason: (!reason.is_empty()).then_some(reason),
            detail: not.detail,
        });
    }

    /// Why a row that was read has no pair of values.
    fn nothing(&self, numbers: &Numbers) -> String {
        let Numbers::Differences(d) = numbers else {
            return "No cell has a number in both results.".into();
        };
        let why = [
            (d.dry_in_both, "dry in both results"),
            (d.too_shallow, "too shallow in both results"),
            (
                d.wet_in_one,
                "wet in one result only (dry, or without a water surface, in the other)",
            ),
            (d.missing_in_both, "without a number in both results"),
        ];
        let why: Vec<_> = why.iter().filter(|(n, _)| *n > 0).map(|w| w.1).collect();
        match why[..] {
            [] => "No place is left that both results have.".into(),
            [_] if d.too_shallow > 0 => format!(
                "At every face the water is at most {} {} deep in both results, or a cell beside it has no water \
                 surface.",
                self.set.wet_depth, self.unit
            ),
            _ => format!("Every place is {}.", why.join(" or ")),
        }
    }

    /// The row of what both programs say about the volume of water, of the whole model or of an
    /// area.
    pub(super) fn volume(&mut self, kind: Kind, of: &str) {
        let mut beside = Not::default();
        let both = self.same_window();
        let both = both.and_then(|_| from_each(|file| self.volume_in(file, of, &mut beside)));
        let quantity = Quantity::VolumeError;
        let both = both.map(|both| {
            let mut span = super::repeats::Ranges::default();
            if !self.repeats.is_empty() && !both[0].unit.is_empty() {
                let more = self.repeats.iter().map(|r| {
                    let value = r.volume_in(1, of, &mut Not::default()).and_then(|v| {
                        if v.unit != both[0].unit {
                            return Err("The volume errors have different units."
                                .to_owned()
                                .into());
                        }
                        Ok(v)
                    });
                    r.usable(value).and_then(|v| v.error).unwrap_or(f64::NAN)
                });
                span.see(
                    both[0].error.unwrap_or(f64::NAN),
                    more,
                    (0, 0),
                    || None,
                    |_| [None; 2],
                );
            }
            span.finish((Numbers::Volume(both), Not::default()))
        });
        self.push(quantity, kind, both, Some(&beside));
    }

    fn volume_in(&self, file: usize, of: &str, beside: &mut Not) -> Got<Volume> {
        let from = self.files[file];
        let name = "Volume Accounting";
        let read = |of: &str| {
            let path = format!("{RESULTS}/Summary/{name}{of}");
            let about = there(from.s.typed_group_attributes(&path));
            let about = about.map_err(|e| broken(from, name, &e))?;
            Ok::<_, Not>(about.unwrap_or_default())
        };
        let about = read(of)?;
        // Version 6.3.1 names the unit only for the whole model.
        let whole = read("")?;
        let unit = [&about, &whole].map(|a| texts(a, "Vol Accounting in").first());
        let unit = unit[0].or(unit[1]).cloned().unwrap_or_default();
        let has = |name: &str| about.iter().any(|a| a.name == name);
        if !has("Error") {
            return Err(vec![lack(from.which, name, Why::Unknown)].into());
        }
        let mut lacks = Vec::new();
        if !has("Error Percent") {
            lacks.push(lack(from.which, "Error Percent", Why::Unknown));
        }
        if unit.is_empty() {
            lacks.push(lack(from.which, "unit of the volume error", Why::Unknown));
        }
        beside.add(&lacks.into());
        for name in ["Error", "Error Percent"] {
            if has(name) && number(&about, name).is_none() {
                beside.add(&bad(from, name, "is no number"));
            }
        }
        Ok(Volume {
            error: number(&about, "Error"),
            unit,
            percent: number(&about, "Error Percent"),
        })
    }

    /// What at least one of the files holds and nothing here compares.
    fn find_not_built(&self) -> Got<Vec<&'static str>> {
        let held = from_each::<_, 2>(|i| {
            let file = &self.files[i];
            let mut held: [Vec<String>; 5] = Default::default();
            // Smaller files can be without what is written over time.
            for path in [TIME, HIGHEST] {
                held[0].extend(file.members(&format!("{path}/Lateral Structures"))?);
                held[1].extend(file.members(&format!("{path}/SA 2D Area Conn"))?);
                for area in file.groups(&format!("{path}/{AREA}"))? {
                    held[2].extend(file.members(&format!("{path}/{AREA}/{area}"))?);
                }
                held[3].extend(file.members(path)?);
            }
            held[4] = file.members(BLOCKS)?;
            Ok(held)
        })?;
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
        let all = all.into_iter();
        Ok(all.filter_map(|(is, what)| is.then_some(what)).collect())
    }

    pub(super) fn counted_against(&self, quantity: Quantity) -> Got<Tolerance> {
        let none = "How long a mapping output interval is isn't known, so there is no tolerance.";
        let (_, tolerance) = self.tolerance(quantity);
        tolerance.ok_or_else(|| none.to_owned().into())
    }
}

#[cfg(test)]
mod tests {
    use super::super::read::made_up::{self, Values};
    use super::*;
    use crate::results::AREAS;

    /// Three cells in a row and the four faces between and beside them, at 216 times. All stand
    /// 1000 ft deep in water, and each number of the second file is off by more than the one before.
    fn made(off: f32) -> made_up::File {
        const T: usize = 216;
        let mut f = made_up::File::default();
        let mesh = |name: &str| format!("{AREAS}/Area/{name}");
        let time = |name: &str| format!("{TIME}/{AREA}/Area/{name}");
        let list = vec![0, 2, 2, 2, 4, 2, 6, 1, 7, 1];
        f.put(
            &mesh("Cells Face and Orientation Info"),
            &[5, 2],
            Values::I32(list),
        );
        let beside = vec![3, 0, 0, 1, 1, 2, 2, 4];
        f.put(&mesh("Faces Cell Indexes"), &[4, 2], Values::I32(beside));
        let ends = vec![0, 1, 2, 3, 4, 5, 6, 7];
        f.put(&mesh("Faces FacePoint Indexes"), &[4, 2], Values::I32(ends));
        f.put(
            &mesh("FacePoints Coordinate"),
            &[8, 2],
            Values::F64(vec![1.0; 16]),
        );
        f.put(
            &mesh("Cells Minimum Elevation"),
            &[5],
            Values::F32(vec![0.0; 5]),
        );
        f.put(
            &mesh("Faces Minimum Elevation"),
            &[4],
            Values::F32(vec![0.0; 4]),
        );
        let at = |t| format!("{:02}JAN2024 {:02}:00:00:000", 1 + t / 24, t % 24);
        let stamps: Vec<_> = (0..T).map(at).collect();
        f.put(
            &format!("{TIME}/Time Date Stamp (ms)"),
            &[T],
            Values::Text(stamps),
        );
        for (name, columns, all) in [(WSE, 5, 3), ("Face Velocity", 4, 4)] {
            let number = |i: usize| {
                let (row, column) = (i / columns, i % columns);
                1000.0 + off * (row * all + column + 1) as f32
            };
            let numbers = (0..T * columns).map(number).collect();
            f.put(&time(name), &[T, columns], Values::F32(numbers));
        }
        f
    }

    /// The water surfaces of an area have room for their largest differences and the velocities, of
    /// which there are more, haven't. Then these are gone through three times, and those once.
    #[test]
    fn a_water_surface_is_counted_once_beside_velocities_that_are_counted_again() {
        let paths = [0.0, 1.0].map(|off| {
            let name = format!("validate-room-{}-{off}.hdf", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, made(off).bytes()).unwrap();
            path
        });
        let go = AtomicBool::new(false);
        let files = File::both(paths.each_ref().map(|p| &**p), &go, &|_| {}).unwrap();
        // Of 648 and of 864 differences, 7 and 9 have to be held, with 10 bytes for each.
        for sizes in [super::super::SIZES, 80, 0] {
            let mut job = Job::new(files.each_ref(), "ft", Settings::of("ft"), &go, &|_| {});
            job.sizes = sizes;
            job.run().unwrap();
            let size = |quantity| {
                let row = job.rows.iter().find(|r| r.quantity == quantity).unwrap();
                match &row.numbers {
                    Some(Numbers::Differences(d)) => (d.values, d.size_99),
                    other => panic!("{other:?} {:?}", row.reason),
                }
            };
            assert_eq!(size(Quantity::WaterSurface), (648, Some(642.0)), "{sizes}");
            assert_eq!(size(Quantity::Velocity), (864, Some(856.0)), "{sizes}");
        }
        // Once a repeat fails, this pass cannot contribute any of its rows.
        let mut job = Job::new(files.each_ref(), "ft", Settings::of("ft"), &go, &|_| {});
        job.repeats
            .push(Job::new(files.each_ref(), "ft", job.set, &go, &|_| {}));
        job.repeats[0].reject(Not::default());
        assert!(job.go_on().is_err());
        drop(files);
        for path in paths {
            std::fs::remove_file(path).unwrap();
        }
    }
}

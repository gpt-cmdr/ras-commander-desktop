//! The rows of places with a name: cross sections, storage areas, reference lines, boundary lines.

use super::job::{Found, Got, Highest, Job, Not, from_each, lack, lacking};
use super::read::{bad, broken, moment, texts, there};
use super::repeats::{Extra, Ranges};
use super::table::{Side, Table};
use super::tally::{Seen, Tally};
use super::{AREA, HIGHEST, Kind, NAMES, Place, Quantity, TIME, WSE, Why};
use crate::META_BYTES;
use crate::layers::strings;
use crate::results::MAX_WSE;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;

/// A place that a file has, and its column in the tables of the results. `None` if only the
/// geometry names it, or if it has a table of its own.
type Named = (Place, Option<usize>);

/// The places of a kind that both files have, matched by name and in the order of the names.
pub(super) struct Places {
    kind: Kind,
    pub(super) names: Vec<Place>,
    /// The column of each place in the tables of both files, and how many there are in all.
    columns: Vec<[Option<usize>; 2]>,
    pub(super) all: [usize; 2],
    /// What isn't in the numbers of the rows.
    beside: Not,
}

/// A table of each file with the values over time of some places. One of the files can be without.
struct Source<'a> {
    tables: [Option<Table<'a>>; 2],
    /// The numbers of the places, and their columns in both tables.
    places: Vec<usize>,
    columns: Vec<[usize; 2]>,
}

impl Places {
    pub(super) fn paired(&self) -> Vec<[usize; 2]> {
        self.columns
            .iter()
            .map(|c| c.map(|c| c.unwrap_or(0)))
            .collect()
    }

    /// From what each file names.
    pub(super) fn new(names: &[Got<Vec<Named>>; 2], kind: &Kind) -> Got<Self> {
        let names: [_; 2] = from_each(|i| names[i].as_ref().map_err(Clone::clone))?;
        let absent = (0..2).filter(|i| names[*i].is_empty());
        let absent = absent.map(|i| lack(i, kind.to_string(), Why::NotInModel));
        let mut not = Not::from(absent.collect::<Vec<_>>());
        if !not.lacks.is_empty() {
            not.places = names.map(|n| n.iter().map(|(name, _)| name.clone()).collect());
            return Err(not);
        }
        let columns = |n: &'_ Vec<Named>| n.iter().cloned().collect::<BTreeMap<_, _>>();
        let [first, mut second] = names.map(columns);
        let mut out = Self {
            kind: kind.clone(),
            names: Vec::new(),
            columns: Vec::new(),
            all: names.map(|n| n.iter().filter(|(_, column)| column.is_some()).count()),
            beside: Not::default(),
        };
        for (name, column) in first {
            match second.remove(&name) {
                Some(other) => {
                    out.names.push(name);
                    out.columns.push([column, other]);
                }
                None => out.beside.places[0].push(name),
            }
        }
        out.beside.places[1] = second.into_keys().collect();
        Ok(out)
    }

    /// Leaves out places that both files name, each for its own reason.
    fn leave_out(&mut self, why: impl Fn(usize, &Place) -> Option<Not>) {
        let mut gone = Vec::new();
        let names = std::mem::take(&mut self.names);
        let columns = std::mem::take(&mut self.columns);
        for (i, (name, columns)) in names.into_iter().zip(columns).enumerate() {
            match why(i, &name) {
                Some(why) => {
                    self.beside.add(&why);
                    gone.push(name);
                }
                None => {
                    self.names.push(name);
                    self.columns.push(columns);
                }
            }
        }
        self.beside.add(&Not {
            places: [gone.clone(), gone],
            ..Not::default()
        });
    }

    /// The two tables that hold all places, for those with a column in both files or in one.
    fn sources<'a>(&self, tables: [Table<'a>; 2]) -> Vec<Source<'a>> {
        let mut out = Vec::new();
        for has in [[true, true], [true, false], [false, true]] {
            let all = self.columns.iter().enumerate();
            let these = all.filter(|(_, c)| c.map(|c| c.is_some()) == has);
            let (places, columns): (Vec<_>, Vec<_>) =
                these.map(|(i, c)| (i, c.map(|c| c.unwrap_or(0)))).unzip();
            if !places.is_empty() {
                let tables = [0, 1].map(|i| has[i].then(|| tables[i].clone()));
                out.push(Source {
                    tables,
                    places,
                    columns,
                });
            }
        }
        out
    }

    /// Leaves out the places that both files name and neither has a flow for, and says so. An error
    /// if nothing is left.
    fn without(&mut self, has: &[[bool; 2]]) -> Got<()> {
        for file in [0, 1] {
            let names = self.names.iter().zip(has);
            let names = names.filter(|(_, has)| **has == [false; 2]);
            let names = names.map(|(name, _)| (name.clone(), false));
            self.beside.add(&lacking(file, "Flow", &self.kind, names));
        }
        self.leave_out(|i, _| (has[i] == [false; 2]).then(Not::default));
        match self.names.is_empty() && !has.is_empty() {
            true => Err(std::mem::take(&mut self.beside)),
            false => Ok(()),
        }
    }
}

/// An error if a list of a file has two places of the same name, or one without a name.
pub(super) fn distinct<'n>(
    file: usize,
    kind: impl Display,
    names: impl IntoIterator<Item = &'n Place>,
) -> Got<()> {
    let mut seen = BTreeSet::new();
    for place in names {
        let file = NAMES[file];
        if matches!(place, Place::Name(parts) if parts.last().is_none_or(String::is_empty)) {
            return Err(format!("The {file} has {kind} without a name.").into());
        }
        if !seen.insert(place) {
            return Err(format!("The {file} has two {kind} of the same name.").into());
        }
    }
    Ok(())
}

impl<'a> Job<'a> {
    /// The places of a kind that a file names, in the order of its tables. None if its model has
    /// no such place. A file with results for places that it doesn't name is an error.
    pub(super) fn names(&self, file: usize, kind: &Kind) -> Got<Vec<Named>> {
        let from = self.files[file];
        let in_tables = |all: Vec<Place>| {
            let all = all.into_iter().enumerate();
            all.map(|(i, name)| (name, Some(i))).collect::<Vec<_>>()
        };
        let group = match kind {
            Kind::CrossSections => "Cross Sections",
            Kind::StorageAreas => "Storage Areas",
            Kind::ReferenceLines => "Reference Lines",
            _ => "Boundary Conditions",
        };
        let all = match kind {
            Kind::CrossSections => {
                let read = there(from.s.cross_sections(META_BYTES));
                let read = read.map_err(|e| broken(from, group, &e))?;
                let all = read.iter().flat_map(|r| &r.sections);
                // Their own names can be empty.
                in_tables(
                    all.map(|x| name([&x.river, &x.reach, &x.station]))
                        .collect(),
                )
            }
            Kind::StorageAreas => in_tables(self.geometry_names(file, group, ["Name"])?),
            Kind::ReferenceLines => {
                let model = self.geometry_names(file, group, ["SA-2D", "Name"])?;
                distinct(from.which, kind, &model)?;
                match from.list(&format!("{TIME}/{group}/Name"))? {
                    Some(all) => {
                        // The results name them as `line|area`.
                        let parts = |text: &String| match text.rsplit_once('|') {
                            Some((line, area)) => name([area, line]),
                            None => name([text]),
                        };
                        let mut all = in_tables(all.iter().map(parts).collect());
                        let known: BTreeSet<_> = all.iter().map(|(name, _)| name.clone()).collect();
                        let more = model.into_iter().filter(|name| {
                            // One without an area is named by itself in the results.
                            let Place::Name(parts) = name else {
                                return false;
                            };
                            let alone = Place::Name(parts[1..].to_vec());
                            !known.contains(name)
                                && !(parts[0].is_empty() && known.contains(&alone))
                        });
                        all.extend(more.map(|name| (name, None)));
                        all
                    }
                    None => {
                        if !model.is_empty() {
                            return Err(vec![lack(from.which, group, Why::Unknown)].into());
                        }
                        Vec::new()
                    }
                }
            }
            _ => {
                let all =
                    self.geometry_names(file, "Boundary Condition Lines", ["SA-2D", "Name"])?;
                self.boundary_tables(file, group, &all)?;
                all.into_iter().map(|name| (name, None)).collect()
            }
        };
        distinct(from.which, kind, all.iter().map(|(name, _)| name))?;
        if !all.is_empty() {
            return Ok(all);
        }
        let mut held = from.members(&format!("{TIME}/{group}"))?;
        // HEC-RAS 5 writes highest values for two cross sections that a 2D model doesn't have.
        let path = format!("{HIGHEST}/{group}");
        for table in from.members(&path)? {
            if *kind == Kind::CrossSections
                && from.version.starts_with("HEC-RAS 5.")
                && there(from.s.numeric_capability(&format!("{path}/{table}")))
                    .map_err(|e| broken(from, &table, &e))?
                    .is_some_and(|t| matches!(t.shape[..], [_, 2]))
            {
                continue;
            }
            held.push(table);
        }
        if held.is_empty() {
            return Ok(all);
        }
        let file = NAMES[from.which];
        Err(format!("The {file} has results for {kind} and doesn't name them.").into())
    }

    /// An error if a file holds results for a boundary line that its geometry doesn't name.
    fn boundary_tables(&self, file: usize, group: &str, lines: &[Place]) -> Got<()> {
        let from = self.files[file];
        let known: BTreeSet<_> = lines.iter().map(table_of).collect();
        for area in from.groups(&format!("{TIME}/{AREA}"))? {
            for table in from.members(&format!("{TIME}/{AREA}/{area}/{group}"))? {
                // HEC-RAS keeps more beside the table of a line, such as `line - Flow per Face`.
                let mut parts = [" - Flow per Face", " - Stage per Face"]
                    .into_iter()
                    .filter_map(|end| table.strip_suffix(end));
                let own = name([&area, &table]);
                if !known.contains(&own) && !parts.any(|line| known.contains(&name([&*area, line])))
                {
                    let file = NAMES[from.which];
                    let why = "and its geometry doesn't name that line";
                    return Err(
                        format!("The {file} has results for boundary line {own}, {why}.").into(),
                    );
                }
            }
        }
        Ok(())
    }

    pub(super) fn geometry_names<const N: usize>(
        &self,
        file: usize,
        group: &str,
        columns: [&str; N],
    ) -> Got<Vec<Place>> {
        let from = self.files[file];
        let path = format!("Geometry/{group}/Attributes");
        let table = there(from.s.simple_compound(&path, META_BYTES));
        let Some(table) = table.map_err(|e| broken(from, group, &e))? else {
            return Ok(Vec::new());
        };
        let columns = from_each::<_, N>(|i| {
            let column = strings(&table, columns[i]);
            column.ok_or_else(|| bad(from, group, &format!("have no \"{}\"", columns[i])))
        })?;
        let rows = columns.iter().map(Vec::len).min().unwrap_or(0);
        let all = (0..rows).map(|i| name(columns.each_ref().map(|c| &c[i])));
        Ok(all.collect())
    }

    /// The rows of cross sections or storage areas.
    pub(super) fn named(&mut self, kind: &Kind, places: Got<Places>) {
        let level = [
            (Quantity::HighestWaterSurface, MAX_WSE),
            (Quantity::WaterSurface, WSE),
        ];
        let more = [
            (Quantity::HighestVelocity, "Maximum Channel Velocity"),
            (Quantity::Velocity, "Velocity Channel"),
            (Quantity::HighestFlow, "Maximum Flow"),
            (Quantity::HighestFlowTime, "Maximum Flow"),
            (Quantity::Flow, "Flow"),
        ];
        let (group, more) = match kind {
            Kind::CrossSections => ("Cross Sections", &more[..]),
            _ => ("Storage Areas", &[][..]),
        };
        for (quantity, name) in level.iter().chain(more) {
            let got = places.as_ref().map_err(Clone::clone).and_then(|places| {
                let columns = places.all.map(|n| [n]);
                if [Quantity::WaterSurface, Quantity::Velocity, Quantity::Flow].contains(quantity) {
                    self.both_times()?;
                    let path = format!("{TIME}/{group}/{name}");
                    let tables = from_each(|f| self.over_time(f, &path, &columns[f]))?;
                    let sources = places.sources(tables);
                    let largest = match quantity {
                        Quantity::Flow => Some(self.furthest(&sources, places.names.len())?),
                        _ => None,
                    };
                    self.series(*quantity, &sources, places, largest.as_ref())
                } else {
                    let start = self.same_window()?;
                    let path = format!("{HIGHEST}/{group}/{name}");
                    let tables = from_each(|f| self.highest(f, &path, &columns[f]))?;
                    let highest = self.kept(&tables, places, start)?;
                    let more = self
                        .repeats
                        .iter()
                        .map(|r| {
                            let read = || {
                                let (columns, n) = r.match_names(places)?;
                                let table = r.highest(1, &path, &[n])?;
                                let mut out = Highest::new(columns.len());
                                let cols: Vec<_> = columns.iter().flatten().map(|c| [*c]).collect();
                                let to: Vec<_> = columns
                                    .iter()
                                    .enumerate()
                                    .filter_map(|(i, c)| c.map(|_| i))
                                    .collect();
                                let last = table.rows - 1;
                                r.through(
                                    [&table],
                                    Side::Of(&[[0], [last]]),
                                    Side::Of(&cols),
                                    |tile| {
                                        tile.each(|row, i, [value]| {
                                            if row == 0 {
                                                out.values[to[i]][1] = value;
                                            } else if last > 0 {
                                                out.ms[to[i]][1] =
                                                    moment(start, value, table.single);
                                            }
                                        });
                                        Ok(())
                                    },
                                )?;
                                Ok(out)
                            };
                            r.usable(read())
                        })
                        .collect::<Vec<_>>();
                    self.at_highest(*quantity, &highest, places, start, &more)
                }
            });
            let beside = places.as_ref().ok().map(|p| &p.beside);
            self.push(*quantity, kind.clone(), got, beside);
        }
    }

    /// The rows of reference lines or boundary lines. `other` are the areas that aren't compared.
    pub(super) fn lines(
        &mut self,
        kind: &Kind,
        mut places: Got<Places>,
        other: &BTreeMap<String, Not>,
    ) {
        let sources = places.as_mut().map_err(|not| not.clone());
        let sources = sources.and_then(|places| {
            places.leave_out(|_, name| {
                let area = match name {
                    Place::Name(parts) if parts.len() == 2 => &parts[0],
                    _ => return None,
                };
                other.get(area).map(|why| Not {
                    reason: why.reason.clone(),
                    detail: why.detail.clone(),
                    ..Not::default()
                })
            });
            match kind {
                Kind::BoundaryLines => self.boundary_flows(places),
                _ => {
                    let path = format!("{TIME}/Reference Lines/Flow");
                    let columns = places.all.map(|n| [n]);
                    let tables = from_each(|f| self.over_time(f, &path, &columns[f]))?;
                    let has: Vec<_> = places
                        .columns
                        .iter()
                        .map(|c| c.map(|c| c.is_some()))
                        .collect();
                    places.without(&has)?;
                    Ok(places.sources(tables))
                }
            }
        });
        let count = places.as_ref().map_or(0, |p| p.names.len());
        let ready = sources.and_then(|sources| {
            let highest = self.furthest(&sources, count)?;
            Ok((sources, highest))
        });
        let more = match &places {
            Ok(p) if ready.is_ok() => self
                .repeats
                .iter()
                .map(|r| r.usable(r.line_highs(p)))
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        for quantity in [
            Quantity::HighestFlow,
            Quantity::HighestFlowTime,
            Quantity::Flow,
        ] {
            let got = places.as_ref().map_err(Clone::clone).and_then(|places| {
                let (sources, highest) = ready.as_ref().map_err(Clone::clone)?;
                if quantity == Quantity::Flow {
                    return self.series(quantity, sources, places, Some(highest));
                }
                self.at_highest(quantity, highest, places, self.same_window()?, &more)
            });
            let beside = places.as_ref().ok().map(|p| &p.beside);
            self.push(quantity, kind.clone(), got, beside);
        }
    }

    fn match_names(&self, places: &Places) -> Got<(Vec<Option<usize>>, usize)> {
        let names = self.names(1, &places.kind)?;
        let n = names.iter().filter(|(_, c)| c.is_some()).count();
        let columns: BTreeMap<_, _> = names.into_iter().collect();
        let aligned = places
            .names
            .iter()
            .map(|p| columns.get(p).copied().flatten())
            .collect();
        Ok((aligned, n))
    }

    fn line_highs(&self, places: &Places) -> Got<Highest> {
        let mut sources = Vec::new();
        if places.kind == Kind::BoundaryLines {
            let names: BTreeSet<_> = self
                .names(1, &places.kind)?
                .into_iter()
                .map(|(p, _)| p)
                .collect();
            for (i, name) in places.names.iter().enumerate() {
                if names.contains(name)
                    && let Some((table, c)) = self.boundary_flow(1, name)?
                {
                    sources.push(Source {
                        tables: [None, Some(table)],
                        places: vec![i],
                        columns: vec![[0, c]],
                    });
                }
            }
        } else {
            let (columns, n) = self.match_names(places)?;
            let table = self.over_time(1, &format!("{TIME}/Reference Lines/Flow"), &[n])?;
            let (places, columns) = columns
                .into_iter()
                .enumerate()
                .filter_map(|(i, c)| Some((i, [0, c?])))
                .unzip();
            sources.push(Source {
                tables: [None, Some(table)],
                places,
                columns,
            });
        }
        self.furthest(&sources, places.names.len())
    }

    /// Each boundary line has a table of its own.
    fn boundary_flows(&self, places: &mut Places) -> Got<Vec<Source<'a>>> {
        let mut flows = Vec::new();
        for name in &places.names {
            flows.push(from_each(|file| self.boundary_flow(file, name))?);
        }
        let has: Vec<_> = flows
            .iter()
            .map(|f: &[_; 2]| f.each_ref().map(Option::is_some))
            .collect();
        places.without(&has)?;
        let some = flows.into_iter().filter(|f| f.iter().any(Option::is_some));
        let sources = some.enumerate().map(|(place, flows)| {
            let columns = flows
                .each_ref()
                .map(|f| f.as_ref().map_or(0, |(_, column)| *column));
            Source {
                tables: flows.map(|f| f.map(|(table, _)| table)),
                places: vec![place],
                columns: vec![columns],
            }
        });
        Ok(sources.collect())
    }

    /// The table of a boundary line and its column of flows. `None` if the file has no such table.
    fn boundary_flow(&self, file: usize, line: &Place) -> Got<Option<(Table<'a>, usize)>> {
        self.go_on()?;
        let Place::Name(parts) = line else {
            return Ok(None);
        };
        let (area, name) = (&parts[0], &parts[1]);
        let path = format!("{TIME}/{AREA}/{area}/Boundary Conditions/{name}");
        let from = self.files[file];
        let about = there(from.s.typed_dataset_attributes(&path, META_BYTES));
        let about = about.map_err(|e| broken(from, name, &e))?;
        if about.as_ref().is_none_or(|a| a.is_unavailable()) {
            return Ok(None);
        }
        let columns = about.as_ref().and_then(|a| a.value());
        let columns = columns.map_or(&[][..], |a| texts(a, "Columns"));
        let table = self.over_time(file, &path, &[columns.len()]);
        let flows: Vec<_> = (0..columns.len())
            .filter(|i| columns[*i].trim() == "Flow")
            .collect();
        match flows[..] {
            [column] => Ok(Some((table?, column))),
            _ => Err(bad(from, name, "doesn't say which column is the flow")),
        }
    }

    /// The value furthest from zero at each place, with its sign, and when it was: among all times
    /// of each file that lie in the time that both cover. The earliest if there are several.
    fn furthest(&self, sources: &[Source], places: usize) -> Got<Highest> {
        let mut out = Highest::new(places);
        for file in [0, 1] {
            let times = self.covered(file)?;
            let rows: Vec<_> = times.iter().map(|(row, _)| [*row]).collect();
            for source in sources {
                let Some(table) = &source.tables[file] else {
                    continue;
                };
                let columns: Vec<_> = source.columns.iter().map(|c| [c[file]]).collect();
                self.through([table], Side::Of(&rows), Side::Of(&columns), |tile| {
                    tile.each(|time, i, [value]| {
                        let place = source.places[i];
                        let most = &mut out.values[place][file];
                        if value.is_finite() && (most.is_nan() || value.abs() > most.abs()) {
                            *most = value;
                            out.ms[place][file] = Some(times[time].1);
                        }
                    });
                    Ok(())
                })?;
                for place in &source.places {
                    out.single[*place][file] = table.single;
                }
            }
        }
        Ok(out)
    }

    /// The highest values that the files keep, and when they were.
    fn kept(&self, tables: &[Table; 2], places: &Places, start: i64) -> Got<Highest> {
        let columns = places.paired();
        let mut out = Highest::new(columns.len());
        out.single.fill(tables.each_ref().map(|t| t.single));
        let last = tables.each_ref().map(|t| t.rows - 1);
        let (rows, columns) = ([[0; 2], last], Side::Of(&columns));
        self.through([&tables[0], &tables[1]], Side::Of(&rows), columns, |tile| {
            tile.each(|row, place, pair| match row {
                0 => out.values[place] = pair,
                // With a single row the file doesn't say when.
                _ => {
                    let when =
                        |f: usize| moment(start, pair[f], tables[f].single).filter(|_| last[f] > 0);
                    out.ms[place] = [0, 1].map(when);
                }
            });
            Ok(())
        })?;
        Ok(out)
    }

    /// The differences of places with a name, at each time. `largest` are their highest flows, of
    /// which the tolerance may be a share.
    fn series(
        &self,
        quantity: Quantity,
        sources: &[Source],
        places: &Places,
        largest: Option<&Highest>,
    ) -> Got<Found> {
        let n = places.names.len();
        let times = self.both_times()?;
        let mut tally = Tally::with(n, times.ms.len(), self.sizes);
        let tolerance = self.counted_against(quantity)?;
        let tolerance = |i| tolerance.at(largest.map_or([0.0; 2], |l| l.values[i]));
        let tolerances: Vec<_> = (0..n).map(tolerance).collect();
        let mut span = Ranges::default();
        let aligned: Vec<_> = self
            .repeats
            .iter()
            .map(|r| r.usable(r.match_names(places)))
            .collect();
        loop {
            for source in sources {
                let single = source.tables.each_ref();
                let single = single.map(|t| t.as_ref().is_some_and(|t| t.single));
                let tables: Vec<_> = self
                    .repeats
                    .iter()
                    .zip(&aligned)
                    .map(|(r, aligned)| {
                        let (columns, n) = aligned.as_ref()?;
                        if places.kind == Kind::BoundaryLines {
                            let name = &places.names[source.places[0]];
                            let (table, column) = r.usable(r.boundary_flow(1, name))??;
                            Some(Extra {
                                table,
                                columns: vec![Some(column)],
                            })
                        } else {
                            let a = source.tables[0].as_ref()?;
                            let table = r.usable(r.over_time(1, &a.path, &[*n]))?;
                            let columns = source.places.iter().map(|&i| columns[i]).collect();
                            Some(Extra { table, columns })
                        }
                    })
                    .collect();
                let mut see =
                    |time: usize, i: usize, pair: [f64; 2], more: &[Vec<f64>], at: usize| {
                        let place = source.places[i];
                        let seen = Seen::Values(pair, single);
                        tally.see(time, place, seen, tolerances[place]);
                        if !more.is_empty() {
                            let ends = span.see(
                                pair[0],
                                more.iter().map(|v| v[at]),
                                (times.ms[time], place),
                                || Some(places.names[place].clone()),
                                |_| [Some(times.ms[time]); 2],
                            );
                            span.check(ends, pair, single, tolerances[place]);
                        }
                    };
                let both = Side::Of(&source.columns);
                match &source.tables {
                    [Some(a), Some(b)] => {
                        self.through([a, b], Side::Of(&times.rows), both, |tile| {
                            let more = tile.extra(self, &tables, Some(&times.ms));
                            tile.each(|time, i, pair| {
                                see(time, i, pair, &more, tile.offset(time, i));
                            });
                            Ok(())
                        })?;
                    }
                    // Its numbers are missing in the other file.
                    [Some(table), None] | [None, Some(table)] => {
                        let file = usize::from(source.tables[0].is_none());
                        let of =
                            |all: &[[usize; 2]]| all.iter().map(|i| [i[file]]).collect::<Vec<_>>();
                        let (rows, columns) = (of(&times.rows), of(&source.columns));
                        self.through([table], Side::Of(&rows), Side::Of(&columns), |tile| {
                            let more = tile.extra(self, &tables, Some(&times.ms));
                            tile.each(|time, i, [value]| {
                                let mut pair = [f64::NAN; 2];
                                pair[file] = value;
                                see(time, i, pair, &more, tile.offset(time, i));
                            });
                            Ok(())
                        })?;
                    }
                    [None, None] => {}
                }
            }
            if !tally.more() {
                break;
            }
        }
        let when = tally.most().map(|(time, _)| times.ms[time]);
        let name = |i: usize| places.names[i].clone();
        Ok(span.finish(tally.done(quantity, &places.kind, name, [when; 2])))
    }

    /// The differences of places with a name between their highest values, or the times of them.
    fn at_highest(
        &self,
        quantity: Quantity,
        highest: &Highest,
        places: &Places,
        start: i64,
        more: &[Option<Highest>],
    ) -> Got<Found> {
        let mut span = Ranges::default();
        let tolerance = self.counted_against(quantity)?;
        let mut tally = Tally::new(places.names.len(), 1);
        for (i, (values, ms)) in highest.values.iter().zip(&highest.ms).enumerate() {
            let number = |v: f64, t: Option<i64>| match quantity {
                Quantity::HighestVelocity => v.abs(),
                Quantity::HighestFlowTime => t
                    .filter(|_| v.is_finite())
                    .map_or(f64::NAN, |t| (t - start) as f64 / 1000.),
                _ => v,
            };
            let pair = [0, 1].map(|f| number(values[f], ms[f]));
            let single = highest.single[i];
            if !more.is_empty() {
                let at = |run: usize| {
                    if run == 0 {
                        return (values[0], ms[0]);
                    }
                    more[run - 1]
                        .as_ref()
                        .map_or((f64::NAN, None), |h| (h.values[i][1], h.ms[i][1]))
                };
                let other = (1..=more.len()).map(|run| {
                    let (v, t) = at(run);
                    number(v, t)
                });
                let ends = span.see(
                    pair[0],
                    other,
                    (0, i),
                    || Some(places.names[i].clone()),
                    |runs| runs.map(|run| at(run).1),
                );
                let digits = if quantity == Quantity::HighestFlowTime {
                    [false; 2]
                } else {
                    single
                };
                span.check(ends, pair, digits, tolerance.at(*values));
            }
            match quantity {
                Quantity::HighestFlowTime => {
                    let seen = Seen::Values(pair, [false; 2]);
                    tally.see(0, i, seen, tolerance.at([0.0; 2]));
                }
                Quantity::HighestVelocity => {
                    tally.see_sizes(i, *values, single, tolerance.at(*values));
                }
                _ => tally.see(0, i, Seen::Values(*values, single), tolerance.at(*values)),
            }
        }
        let when = tally.most().map_or([None; 2], |(_, i)| highest.ms[i]);
        let name = |i: usize| places.names[i].clone();
        Ok(span.finish(tally.done(quantity, &places.kind, name, when)))
    }
}

/// The area and the name of the table of a boundary line, or of the group it is in, because a slash
/// in a name makes a path of it.
fn table_of(line: &Place) -> Place {
    match line {
        Place::Name(parts) => {
            let parts = parts
                .iter()
                .map(|part| part.split('/').next().unwrap_or(part).trim());
            Place::Name(parts.map(ToOwned::to_owned).collect())
        }
        Place::Number(_) => line.clone(),
    }
}

fn name<T: AsRef<str>, const N: usize>(parts: [T; N]) -> Place {
    Place::Name(parts.iter().map(|p| p.as_ref().trim().to_owned()).collect())
}

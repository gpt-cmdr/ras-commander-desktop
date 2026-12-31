//! The rows of places with a name: cross sections, storage areas, reference lines, boundary lines.

use super::job::{Got, Highest, Job, Not, fits, from_both, lack};
use super::read::{Table, texts, there, unreadable};
use super::tally::{Seen, Tally};
use super::{AREA, HIGHEST, Kind, NAMES, Numbers, Place, Quantity, TIME, WSE, Why};
use crate::layers::strings;
use crate::results::{MAX_WSE, floats};
use crate::{META_BYTES, VALUE_BYTES};
use std::collections::BTreeMap;

/// The places of a kind that both files have, matched by name and in the order of the names.
pub(super) struct Places {
    names: Vec<Place>,
    /// The columns of each place in the tables of both files, and how many there are in all.
    columns: Vec<[usize; 2]>,
    all: [usize; 2],
    pub(super) left_out: [Vec<Place>; 2],
    /// Why some that both files name are left out.
    pub(super) reason: String,
}

impl Places {
    /// From the names that each file gives its places, in the order of its tables.
    pub(super) fn new(names: &[Got<Vec<Place>>; 2], kind: &Kind) -> Got<Self> {
        let names = from_both(|i| names[i].as_ref().map_err(Clone::clone))?;
        let absent = (0..2).filter(|i| names[*i].is_empty());
        let absent = absent.map(|i| lack(i, kind.to_string(), Why::NotInModel));
        let mut not = Not::from(absent.collect::<Vec<_>>());
        if !not.lacks.is_empty() {
            not.places = names.map(Clone::clone);
            return Err(not);
        }
        let mut columns = [BTreeMap::new(), BTreeMap::new()];
        for (file, columns) in columns.iter_mut().enumerate() {
            for (column, name) in names[file].iter().enumerate() {
                if columns.insert(name, column).is_some() {
                    let file = NAMES[file];
                    return Err(format!("The {file} has two {kind} of the same name.").into());
                }
            }
        }
        let [first, mut second] = columns;
        let mut out = Self {
            names: Vec::new(),
            columns: Vec::new(),
            all: names.map(Vec::len),
            left_out: Default::default(),
            reason: String::new(),
        };
        for (name, column) in first {
            match second.remove(name) {
                Some(other) => {
                    out.names.push(name.clone());
                    out.columns.push([column, other]);
                }
                None => out.left_out[0].push(name.clone()),
            }
        }
        out.left_out[1] = second.into_keys().cloned().collect();
        Ok(out)
    }

    /// Leaves out a place that both files name, counted for the files that `has` says.
    fn leave_out(&mut self, at: usize, has: [bool; 2]) {
        let name = self.names.remove(at);
        self.columns.remove(at);
        for (left_out, has) in self.left_out.iter_mut().zip(has) {
            left_out.extend(has.then(|| name.clone()));
            left_out.sort();
        }
    }

    fn because(&mut self, reason: &str) {
        if !self.reason.contains(reason) {
            self.reason = format!("{} {reason}", self.reason).trim().into();
        }
    }
}

impl<'a> Job<'a> {
    /// The names that a file gives its places of a kind, in the order of its tables. None if its
    /// model has no such place.
    pub(super) fn names(&self, file: usize, kind: &Kind) -> Got<Vec<Place>> {
        let s = &self.files[file].s;
        match kind {
            Kind::CrossSections => {
                let read = there(s.cross_sections(META_BYTES));
                let read = read.map_err(|e| unreadable(file, &e))?;
                let all = read.iter().flat_map(|r| &r.sections);
                // Their own names can be empty.
                let all = all.map(|x| name([&x.river, &x.reach, &x.station]));
                Ok(all.collect())
            }
            Kind::StorageAreas => self.geometry_names(file, "Storage Areas", ["Name"]),
            Kind::ReferenceLines => {
                let read = there(s.read_strings(&format!("{TIME}/Reference Lines/Name")));
                if let Some(all) = read.map_err(|e| unreadable(file, &e))? {
                    // The results name them as `line|area`.
                    let parts = |text: &String| match text.rsplit_once('|') {
                        Some((line, area)) => name([area, line]),
                        None => name([text]),
                    };
                    return Ok(all.iter().map(parts).collect());
                }
                let all = self.geometry_names(file, "Reference Lines", ["Name"])?;
                if all.is_empty() {
                    return Ok(all);
                }
                Err(vec![lack(file, "Reference Lines", Why::Unknown)].into())
            }
            _ => self.geometry_names(file, "Boundary Condition Lines", ["SA-2D", "Name"]),
        }
    }

    fn geometry_names<const N: usize>(
        &self,
        file: usize,
        group: &str,
        columns: [&str; N],
    ) -> Got<Vec<Place>> {
        let path = format!("Geometry/{group}/Attributes");
        let table = there(self.files[file].s.simple_compound(&path, META_BYTES));
        let Some(table) = table.map_err(|e| unreadable(file, &e))? else {
            return Ok(Vec::new());
        };
        let columns = columns.map(|c| strings(&table, c).unwrap_or_default());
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
                let columns = places.all.each_ref().map(std::slice::from_ref);
                if [Quantity::WaterSurface, Quantity::Velocity, Quantity::Flow].contains(quantity) {
                    self.both_times()?;
                    let mut tables = self.over_time(&format!("{TIME}/{group}/{name}"), columns)?;
                    let largest = match quantity {
                        Quantity::Flow => Some(self.furthest(&mut tables, places)?),
                        _ => None,
                    };
                    self.series(*quantity, &mut tables, places, largest.as_ref())
                } else {
                    let path = format!("{HIGHEST}/{group}/{name}");
                    let highest = self.highest(&path, columns, &places.columns)?;
                    self.at_highest(*quantity, &highest, places)
                }
            });
            self.push(*quantity, kind.clone(), got, places.as_ref().ok());
        }
    }

    /// The rows of reference lines or boundary lines. `other` are the areas that aren't compared.
    pub(super) fn lines(
        &mut self,
        kind: &Kind,
        mut places: Got<Places>,
        other: &BTreeMap<String, String>,
    ) {
        let flows = match &mut places {
            Ok(places) => {
                for i in (0..places.names.len()).rev() {
                    let Place::Name(parts) = &places.names[i] else {
                        continue;
                    };
                    if let Some(why) = other.get(&parts[0]) {
                        places.leave_out(i, [true; 2]);
                        places.because(why);
                    }
                }
                self.flows(kind, places)
            }
            Err(not) => Err(not.clone()),
        };
        let (mut tables, highest) = match flows {
            Ok((tables, highest)) => (tables, Ok(highest)),
            Err(not) => (Vec::new(), Err(not)),
        };
        let highest = highest.as_ref().map_err(Clone::clone);
        for quantity in [
            Quantity::HighestFlow,
            Quantity::HighestFlowTime,
            Quantity::Flow,
        ] {
            let got = places.as_ref().map_err(Clone::clone).and_then(|places| {
                if quantity == Quantity::Flow {
                    return self.series(quantity, &mut tables, places, Some(highest.clone()?));
                }
                self.same_window()?;
                self.at_highest(quantity, highest.clone()?, places)
            });
            self.push(quantity, kind.clone(), got, places.as_ref().ok());
        }
    }

    /// The flows of lines over time, and the highest of them.
    fn flows(&self, kind: &Kind, places: &mut Places) -> Got<(Vec<Table<'a>>, Highest)> {
        self.both_times()?;
        let mut tables = if *kind == Kind::BoundaryLines {
            self.boundary_flows(places)?
        } else {
            let columns = places.all.each_ref().map(std::slice::from_ref);
            self.over_time(&format!("{TIME}/Reference Lines/Flow"), columns)?
        };
        let highest = self.furthest(&mut tables, places)?;
        Ok((tables, highest))
    }

    /// Each boundary line has a table of its own. This puts them together as one for each file.
    fn boundary_flows(&self, places: &mut Places) -> Got<Vec<Table<'a>>> {
        let flows = from_both(|file| {
            let each = places
                .names
                .iter()
                .map(|name| self.boundary_flow(file, name));
            each.collect::<Got<Vec<_>>>()
        })?;
        let mut lacks = Vec::new();
        for (file, flows) in flows.iter().enumerate() {
            let without = places
                .names
                .iter()
                .zip(flows)
                .filter(|(_, flow)| flow.is_none());
            let which = match &without.collect::<Vec<_>>()[..] {
                [] => continue,
                [(name, _)] => name.to_string(),
                more => format!("{} lines", more.len()),
            };
            let what = format!("Boundary Conditions: {which}");
            lacks.push(lack(file, what, Why::Unknown));
        }
        let mut both = Vec::new();
        for i in (0..places.names.len()).rev() {
            match [&flows[0][i], &flows[1][i]] {
                [Some(a), Some(b)] => both.insert(0, [a, b]),
                [None, None] => places.leave_out(i, [true; 2]),
                has => places.leave_out(i, has.map(Option::is_some)),
            }
        }
        let not = Not::from(lacks);
        if both.is_empty() && !not.lacks.is_empty() {
            return Err(not);
        }
        places.because(&not.reason);
        places.columns = (0..both.len()).map(|i| [i; 2]).collect();
        let tables = [0, 1].map(|file| {
            let rows = self.rows_of(file);
            let line = |row: usize| both.iter().map(move |flows| flows[file][row]);
            let values = (0..rows).flat_map(line).collect();
            Table::made(&self.files[file], rows, both.len(), values)
        });
        Ok(tables.into())
    }

    /// The flow of a boundary line at each time. `None` if the file has no table for it.
    fn boundary_flow(&self, file: usize, line: &Place) -> Got<Option<Vec<f64>>> {
        self.go_on()?;
        let Place::Name(parts) = line else {
            return Ok(None);
        };
        let (area, name) = (&parts[0], &parts[1]);
        let path = format!("{TIME}/{AREA}/{area}/Boundary Conditions/{name}");
        let s = &self.files[file].s;
        let table = there(s.read_numeric_bounded(&path, None, VALUE_BYTES));
        let Some(table) = table.map_err(|e| unreadable(file, &e))? else {
            return Ok(None);
        };
        let about = there(s.typed_dataset_attributes(&path, META_BYTES));
        let about = about.map_err(|e| unreadable(file, &e))?;
        let columns = about.as_ref().and_then(|a| a.value());
        let columns = columns.map_or(&[][..], |a| texts(a, "Columns"));
        let Some(column) = columns.iter().position(|c| c.trim() == "Flow") else {
            let why = format!("\"{name}\" doesn't say which column is the flow");
            return Err(unreadable(file, &why).into());
        };
        let values = floats(&table).map_err(|e| unreadable(file, &e))?;
        let all = self.rows_of(file) * columns.len();
        fits(file, &path, values.len(), &[all], "values")?;
        let flows = values.into_iter().skip(column).step_by(columns.len());
        Ok(Some(flows.collect()))
    }

    /// The value furthest from zero at each place, with its sign, among the times that both files
    /// have. The earliest if there are several.
    fn furthest(&self, tables: &mut [Table], places: &Places) -> Got<Highest> {
        let n = places.names.len();
        let mut out = Highest {
            values: vec![[f64::NAN; 2]; n],
            ms: vec![[None; 2]; n],
        };
        for time in self.both_times()?.iter().take_while(|_| n > 0) {
            self.read_rows(tables, time.rows)?;
            for file in [0, 1] {
                let line = tables[file].line(time.rows[file]);
                for (i, column) in places.columns.iter().enumerate() {
                    let (value, most) = (line.at(column[file]), &mut out.values[i][file]);
                    if value.is_finite() && (most.is_nan() || value.abs() > most.abs()) {
                        *most = value;
                        out.ms[i][file] = Some(time.ms);
                    }
                }
            }
        }
        Ok(out)
    }

    /// The differences of places with a name, at each time. `largest` are their highest flows, of
    /// which the tolerance may be a share.
    fn series(
        &self,
        quantity: Quantity,
        tables: &mut [Table],
        places: &Places,
        largest: Option<&Highest>,
    ) -> Got<Numbers> {
        let n = places.names.len();
        let times = self.both_times()?;
        let mut tally = Tally::new(n, times.len());
        let tolerance = self.counted_against(quantity)?;
        let tolerance = |i| tolerance.at(largest.map_or([0.0; 2], |l| l.values[i]));
        let tolerances: Vec<_> = (0..n).map(tolerance).collect();
        for time in times.iter().take_while(|_| n > 0) {
            self.read_rows(tables, time.rows)?;
            let lines = [0, 1].map(|file| tables[file].line(time.rows[file]));
            for (i, column) in places.columns.iter().enumerate() {
                let pair = [0, 1].map(|file| lines[file].at(column[file]));
                tally.see(i, Seen::Values(pair), [Some(time.ms); 2], tolerances[i]);
            }
        }
        Ok(tally.done(|i| places.names[i].clone()))
    }

    /// The differences of places with a name between their highest values, or the times of them.
    fn at_highest(&self, quantity: Quantity, highest: &Highest, places: &Places) -> Got<Numbers> {
        let start = self.same_window()?;
        let tolerance = self.counted_against(quantity)?;
        let mut tally = Tally::new(places.names.len(), 1);
        for (i, (values, ms)) in highest.values.iter().zip(&highest.ms).enumerate() {
            let seconds = |file: usize| match ms[file] {
                Some(ms) if values[file].is_finite() => (ms - start) as f64 / 1000.0,
                _ => f64::NAN,
            };
            let time = quantity == Quantity::HighestFlowTime;
            let pair = if time { [0, 1].map(seconds) } else { *values };
            tally.see(i, Seen::Values(pair), *ms, tolerance.at(pair));
        }
        Ok(tally.done(|i| places.names[i].clone()))
    }
}

fn name<T: AsRef<str>, const N: usize>(parts: [T; N]) -> Place {
    Place::Name(parts.iter().map(|p| p.as_ref().trim().to_owned()).collect())
}

//! What the HEC-RAS runs span at the same place and time.
use super::job::{Found, Got, Job, Not};
use super::table::{Side, Table, Tile};
use super::{Moment, Numbers, Place, Refused, Spread};
use std::path::Path;

pub(super) fn refusal(path: &Path, why: Not) -> Refused {
    let mut refused = Refused::from(why);
    let name = path.display().to_string();
    if !refused.reason.starts_with(&name) {
        refused.reason = format!("{name}: {}", refused.reason);
    }
    refused
}

impl Job<'_> {
    pub(super) fn check_repeat(&self) -> Got<()> {
        self.same_window()?;
        self.both_times()?;
        let (first, listed) = self.areas(0)?;
        listed?;
        let (other, listed) = self.areas(1)?;
        listed?;
        if first != other {
            return Err("The two runs have different 2D areas.".to_owned().into());
        }
        for area in first {
            // If the first mesh fails on its own, its rows will say why.
            if let Err(why) = self.check_mesh(&area)
                && self.first_only().check_mesh(&area).is_ok()
            {
                return Err(why);
            }
        }
        Ok(())
    }

    pub(super) fn reject(&self, why: Not) {
        self.rejected.borrow_mut().get_or_insert(why);
    }

    pub(super) fn usable<T>(&self, result: Got<T>) -> Option<T> {
        result.map_err(|why| self.reject(why)).ok()
    }
}

/// The widest span and whether any difference was outside its local span.
#[derive(Default)]
pub(super) struct Ranges {
    pub widest: Option<Spread>,
    first: (i64, usize),
    pub outside: bool,
}

impl Ranges {
    pub fn see(
        &mut self,
        first: f64,
        more: impl Iterator<Item = f64>,
        order: (i64, usize),
        place: impl FnOnce() -> Option<Place>,
        times: impl FnOnce([usize; 2]) -> [Option<i64>; 2],
    ) -> Option<[f64; 2]> {
        let mut ends = [f64::INFINITY, f64::NEG_INFINITY];
        let mut runs = [0; 2];
        let mut count = 0;
        for (i, value) in std::iter::once(first).chain(more).enumerate() {
            if !value.is_finite() {
                continue;
            }
            count += 1;
            if value < ends[0] {
                ends[0] = value;
                runs[0] = i;
            }
            if value >= ends[1] {
                ends[1] = value;
                runs[1] = i;
            }
        }
        if count < 2 {
            return None;
        }
        let distance = ends[1] - ends[0];
        if self
            .widest
            .as_ref()
            .is_none_or(|s| distance > s.distance || (distance == s.distance && order < self.first))
        {
            self.first = order;
            self.widest = Some(Spread {
                distance,
                unit: String::new(),
                place: place(),
                times: times(runs).map(|t| t.map(Moment)),
                runs,
            });
        }
        Some(ends)
    }

    pub fn check(
        &mut self,
        ends: Option<[f64; 2]>,
        pair: [f64; 2],
        single: [bool; 2],
        tolerance: f64,
    ) {
        // Missing numbers have their own counts. Only a difference can fall outside the range.
        if pair.into_iter().all(f64::is_finite)
            && !super::tally::inside(pair, single, tolerance)
            && !ends.is_some_and(|[low, high]| low <= pair[1] && pair[1] <= high)
        {
            self.outside = true;
        }
    }

    pub fn finish(self, (numbers, not): (Numbers, Not)) -> Found {
        (numbers, not, self)
    }
}

/// One repeat's table, with the columns of named places in comparison order.
/// For cells and faces the column is the number itself.
pub(super) struct Extra<'a> {
    pub table: Table<'a>,
    pub columns: Vec<Option<usize>>,
}

impl<const N: usize> Tile<'_, N> {
    /// Read just this tile from each repeat, matching even sparse times and reordered columns.
    pub fn extra(
        &self,
        job: &Job,
        tables: &[Option<Extra>],
        times: Option<&[i64]>,
    ) -> Vec<Vec<f64>> {
        job.repeats
            .iter()
            .zip(tables)
            .map(|(repeat, extra)| {
                let mut values = vec![f64::NAN; self.numbers()];
                let Some(extra) = extra else { return values };
                let table = &extra.table;
                let mut read = || -> Got<()> {
                    let all = table.file.times.as_ref().map_err(Clone::clone)?;
                    let rows = self.rows.clone().filter_map(|r| {
                        let i = match times {
                            Some(ms) => all.all.binary_search(&ms[r]).ok()?,
                            None => 0,
                        };
                        Some((r, [i]))
                    });
                    let (at, rows): (Vec<_>, Vec<_>) = rows.unzip();
                    if rows.is_empty() {
                        return Ok(());
                    }
                    let offset = |r: usize, c: usize| {
                        (at[r] - self.rows.start) * self.columns.len() + c - self.columns.start
                    };
                    if extra.columns.is_empty() {
                        let cols = self.columns.clone();
                        let from = rows[0][0];
                        let last = rows[rows.len() - 1][0];
                        if last - from + 1 == rows.len() {
                            let held = table.read([from..last + 1, cols], &|| repeat.go_on())?;
                            for (r, time) in at.iter().enumerate() {
                                let start = (time - self.rows.start) * self.columns.len();
                                for c in 0..self.columns.len() {
                                    values[start + c] = held.at(r * self.columns.len() + c);
                                }
                            }
                            return Ok(());
                        }
                    }
                    let cols = self.columns.clone().filter_map(|c| {
                        let i = if extra.columns.is_empty() {
                            c
                        } else {
                            extra.columns[c]?
                        };
                        Some((c, [i]))
                    });
                    let (to, cols): (Vec<_>, Vec<_>) = cols.unzip();
                    repeat.through([table], Side::Of(&rows), Side::Of(&cols), |part| {
                        part.each(|r, c, [v]| values[offset(r, to[c])] = v);
                        Ok(())
                    })
                };
                repeat.usable(read());
                values
            })
            .collect()
    }

    pub fn offset(&self, row: usize, column: usize) -> usize {
        (row - self.rows.start) * self.columns.len() + column - self.columns.start
    }
}

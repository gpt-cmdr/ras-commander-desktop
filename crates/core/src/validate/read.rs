//! Reading two results side by side: their times, and tables with a row for each time, in blocks.

use super::{HIGHEST, Moment, NAMES, RESULTS, TIME, Window};
use crate::{META_BYTES, VALUE_BYTES};
use ras_commander_fast_hdf::hdf::metadata::{MetadataValue, TypedAttribute};
use ras_commander_fast_hdf::hdf::time::{parse_hec_ms_stamp, parse_hec_stamp};
use ras_commander_fast_hdf::hdf::{NumericValues, ReadOnlyHdfSession, Slice};
use ras_commander_fast_hdf::{Error, ErrorKind};
use std::path::Path;

/// What isn't there is `None`. What is there and can't be read stays an error.
pub(super) fn there<T>(read: Result<T, Error>) -> Result<Option<T>, String> {
    match read {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// `None` also for a value that is no number.
pub(super) fn number(attributes: &[TypedAttribute], name: &str) -> Option<f64> {
    let number = match &attributes.iter().find(|a| a.name == name)?.value {
        MetadataValue::Float(v) => *v.first()?,
        MetadataValue::Signed(v) => *v.first()? as f64,
        _ => return None,
    };
    number.is_finite().then_some(number)
}

pub(super) fn texts<'a>(attributes: &'a [TypedAttribute], name: &str) -> &'a [String] {
    match attributes.iter().find(|a| a.name == name).map(|a| &a.value) {
        Some(MetadataValue::Strings(v)) => v,
        _ => &[],
    }
}

pub(super) fn last_part(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// When a file's values over time were written.
pub(super) struct Times {
    /// In milliseconds since 1970, each later than the one before.
    pub all: Vec<i64>,
    /// How many rows the file made room for. HEC-RAS can write fewer times than that.
    pub rows: usize,
}

impl Times {
    fn read(s: &ReadOnlyHdfSession) -> Result<Self, String> {
        let stamps = |name: &str| there(s.read_strings(&format!("{TIME}/{name}")));
        let exact = stamps("Time Date Stamp (ms)")?;
        let parse = match exact {
            Some(_) => parse_hec_ms_stamp,
            None => parse_hec_stamp,
        };
        let stamps = match exact {
            Some(stamps) => stamps,
            None => {
                let none = "it doesn't say when its values were written";
                stamps("Time Date Stamp")?.ok_or(none)?
            }
        };
        let about = s.typed_dataset_attributes(&format!("{TIME}/Time"), META_BYTES);
        let about = there(about)?;
        let about = about.as_ref().and_then(|a| a.value());
        let written = about.and_then(|a| number(a, "Number of actual Time Steps"));
        let rows = stamps.len();
        let written = written.map_or(rows, |n| rows.min(n as usize));
        let all = stamps[..written].iter().map(|text| match parse(text) {
            Ok(stamp) => Ok(stamp.timestamp.ms_since_epoch()),
            Err(e) => Err(e.to_string()),
        });
        let all = all.collect::<Result<Vec<_>, String>>()?;
        if all.is_empty() {
            return Err("none was written".into());
        }
        if !all.is_sorted_by(|a, b| a < b) {
            return Err("they don't follow each other".into());
        }
        Ok(Self { all, rows })
    }

    /// The time between two outputs: the middle one, because the last can be shorter. `None` with a
    /// single time.
    pub fn interval(&self) -> Option<i64> {
        let mut steps: Vec<_> = self.all.windows(2).map(|t| t[1] - t[0]).collect();
        steps.sort_unstable();
        steps.get(steps.len() / 2).copied()
    }
}

/// One of the two results.
pub(super) struct File {
    pub s: ReadOnlyHdfSession,
    pub times: Result<Times, String>,
    pub window: Result<Window, String>,
    /// How many bytes of a table are held at a time.
    block: usize,
}

impl File {
    pub fn open(path: &Path, block: usize) -> Result<Self, String> {
        // Every block is read once, so the reader needn't keep any.
        let s = ReadOnlyHdfSession::with_cache_options(path, 1, false, 0, 1)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if there(s.group_members(TIME))?.is_none() && there(s.group_members(HIGHEST))?.is_none() {
            return Err(format!("{} holds no unsteady results", path.display()));
        }
        let times = Times::read(&s);
        let window = window(&s, &times);
        Ok(Self {
            s,
            times,
            window,
            block,
        })
    }
}

fn window(s: &ReadOnlyHdfSession, times: &Result<Times, String>) -> Result<Window, String> {
    let times = times.as_ref().map_err(Clone::clone)?;
    let last = times.all[times.all.len() - 1];
    let plan = there(s.typed_group_attributes("Plan Data/Plan Information"))?.unwrap_or_default();
    let planned = |name: &str| {
        let text = texts(&plan, name).first();
        let text = text.ok_or_else(|| format!("it has no \"{name}\""))?;
        let stamp = parse_hec_stamp(text).map_err(|e| e.to_string())?;
        Ok::<_, String>(stamp.timestamp.ms_since_epoch())
    };
    let start = planned("Simulation Start Time")?;
    let end = planned("Simulation End Time")?;
    let summary = there(s.typed_group_attributes(&format!("{RESULTS}/Summary")))?;
    let summary = summary.unwrap_or_default();
    let solution = texts(&summary, "Solution").first();
    let failed = solution.is_some_and(|s| !s.contains("Successfully"));
    // The planned end can lie between two outputs. Then the last one before it is no early end.
    let one_more = times.interval().is_none_or(|step| last + step <= end);
    let ended_early = last < end && (one_more || failed);
    Ok(Window {
        start: Moment(start),
        end: Moment(if ended_early { last } else { end }),
        ended_early,
    })
}

/// One row of a table.
#[derive(Clone, Copy)]
pub(super) enum Line<'a> {
    F32(&'a [f32]),
    F64(&'a [f64]),
}

impl Line<'_> {
    pub fn at(self, column: usize) -> f64 {
        match self {
            Self::F32(v) => f64::from(v[column]),
            Self::F64(v) => v[column],
        }
    }
}

/// A table with a row for each time, of which one block is held at a time.
pub(super) struct Table<'a> {
    file: &'a File,
    path: String,
    pub rows: usize,
    pub columns: usize,
    /// How many rows are read together.
    together: usize,
    first: usize,
    held: NumericValues,
}

/// Whole packages of the file, because it can only be unpacked one package at a time.
fn rows_together(packed: usize, row_bytes: usize, block: usize) -> usize {
    packed * (block / (packed * row_bytes).max(1)).max(1)
}

impl<'a> Table<'a> {
    pub fn open(file: &'a File, path: String) -> Result<Option<Self>, String> {
        let Some(about) = there(file.s.numeric_capability(&path))? else {
            return Ok(None);
        };
        let [rows, columns] = about.shape[..] else {
            return Err(format!("\"{}\" has no rows and columns", last_part(&path)));
        };
        let packed = about.chunks.map_or(1, |c| c[0].max(1) as usize);
        Ok(Some(Self {
            file,
            path,
            rows: rows as usize,
            columns: columns as usize,
            together: rows_together(packed, 4 * columns as usize, file.block),
            first: 0,
            held: NumericValues::F32(Vec::new()),
        }))
    }

    /// A table put together in memory.
    pub fn made(file: &'a File, rows: usize, columns: usize, values: Vec<f64>) -> Self {
        Self {
            file,
            path: String::new(),
            rows,
            columns,
            together: rows,
            first: 0,
            held: NumericValues::F64(values),
        }
    }

    fn holds(&self, row: usize) -> bool {
        let values = match &self.held {
            NumericValues::F32(v) => v.len(),
            NumericValues::F64(v) => v.len(),
            _ => 0,
        };
        (self.first..self.first + values / self.columns.max(1)).contains(&row)
    }

    fn read(&mut self, row: usize) -> Result<(), String> {
        // Let go of the last block first, so that two are never held.
        self.held = NumericValues::F32(Vec::new());
        self.first = row - row % self.together;
        let end = self.rows.min(self.first + self.together);
        let part = [(self.first, end), (0, self.columns)];
        let part = part.map(|(from, to)| Slice::new(from as u64, to as u64, 1));
        let read = self
            .file
            .s
            .read_numeric_bounded(&self.path, Some(&part), VALUE_BYTES);
        self.held = read.map_err(|e| e.to_string())?.values;
        if !self.holds(row) {
            return Err(format!(
                "\"{}\" holds no decimal numbers",
                last_part(&self.path)
            ));
        }
        Ok(())
    }

    /// A row of the block that is held.
    pub fn line(&self, row: usize) -> Line<'_> {
        let from = (row - self.first) * self.columns;
        let part = from..from + self.columns;
        match &self.held {
            NumericValues::F32(v) => Line::F32(&v[part]),
            NumericValues::F64(v) => Line::F64(&v[part]),
            _ => Line::F64(&[]),
        }
    }
}

/// Reads the blocks with these rows, all at once. The tables of the first and of the second result
/// take turns. An error says whose table it is.
pub(super) fn load(tables: &mut [Table], rows: [usize; 2]) -> Result<(), (usize, String)> {
    let next = tables.iter_mut().enumerate();
    let mut next: Vec<_> = next.filter(|(i, t)| !t.holds(rows[i % 2])).collect();
    // For a small table a thread costs more than it saves.
    if next
        .iter()
        .all(|(_, t)| t.rows.min(t.together) * t.columns < 100_000)
    {
        let mut each = next.iter_mut().map(|(i, table)| (*i % 2, table));
        return each.try_for_each(|(file, table)| table.read(rows[file]).map_err(|e| (file, e)));
    }
    std::thread::scope(|scope| {
        let read = next.iter_mut().map(|(i, table)| {
            let file = *i % 2;
            (file, scope.spawn(move || table.read(rows[file])))
        });
        let read: Vec<_> = read.collect();
        for (file, read) in read {
            let read = read.join().unwrap_or(Err("the reader broke off".into()));
            read.map_err(|e| (file, e))?;
        }
        Ok(())
    })
}

/// Why a file's numbers can't be used.
pub(super) fn unreadable(file: usize, why: &str) -> String {
    format!("The {} can't be read here: {why}.", NAMES[file])
}

/// A time given in days after the start. HEC-RAS keeps them in 32 bits, and after three days those
/// are up to a hundredth of a second off. So a time that close to a whole minute or second is that.
pub(super) fn moment(start: i64, days: f64) -> Option<i64> {
    let ms = days * 86_400_000.0;
    let off = ms.abs() * f64::from(f32::EPSILON) / 2.0 + 0.5;
    let near = [60_000.0, 1_000.0].map(|unit| (ms / unit).round() * unit);
    let near = near.into_iter().find(|n| (n - ms).abs() <= off);
    let ms = near.unwrap_or(ms.round());
    ms.is_finite()
        .then(|| start.checked_add(ms as i64))
        .flatten()
}

/// Writes small files. The tests of the whole comparison use more of it.
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../tests/data/hdf.rs"]
mod made_up;

#[cfg(test)]
mod tests {
    use super::made_up::Values;
    use super::*;

    #[test]
    fn every_row_comes_out_whatever_the_size_of_a_block() {
        let mut made = made_up::File::default();
        let all: Vec<_> = (0..30).map(|i| i as f32).collect();
        made.put(&format!("{TIME}/Flow"), &[10, 3], Values::F32(all));
        let path = std::env::temp_dir().join(format!("validate-blocks-{}.hdf", std::process::id()));
        std::fs::write(&path, made.bytes()).unwrap();
        // One row, two, three and a bit, and more than there are.
        for (block, together) in [(1, 1), (24, 2), (40, 3), (1000, 83)] {
            let file = File::open(&path, block).unwrap();
            let table = || Table::open(&file, format!("{TIME}/Flow")).unwrap().unwrap();
            let mut tables = [table(), table()];
            assert_eq!(tables[0].together, together);
            // The second result has every row one later, so their blocks end at other times.
            for row in 0..9 {
                load(&mut tables, [row, row + 1]).unwrap();
                for (table, row) in tables.iter().zip([row, row + 1]) {
                    let line: Vec<_> = (0..3).map(|c| table.line(row).at(c)).collect();
                    let first = 3.0 * row as f64;
                    assert_eq!(line, [first, first + 1.0, first + 2.0], "{block} bytes");
                    let NumericValues::F32(held) = &table.held else {
                        panic!()
                    };
                    assert!(held.len() <= 3 * together);
                }
            }
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_block_is_whole_packages_of_the_file() {
        // Four rows of 100 bytes to a package.
        assert_eq!(rows_together(4, 100, 1000), 8);
        assert_eq!(rows_together(4, 100, 10), 4, "at least one, however large");
        assert_eq!(rows_together(1, 100, 1000), 10);
        assert_eq!(rows_together(1, 0, 1000), 1000, "a table without columns");
    }

    #[test]
    fn a_time_in_32_bits_is_the_minute_it_was() {
        for minutes in 0..200_000 {
            let days = f64::from((f64::from(minutes) / 1440.0) as f32);
            assert_eq!(moment(0, days), Some(i64::from(minutes) * 60_000));
        }
        // What isn't near a whole second stays as it is.
        assert_eq!(moment(5, 0.000_01), Some(869));
        assert_eq!(moment(0, f64::NAN), None);
        assert_eq!(moment(1, 1e300), None);
    }
}

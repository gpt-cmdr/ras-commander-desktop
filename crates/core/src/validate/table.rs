//! The tables of the files, read side by side in tiles. Every number that is compared comes through
//! here. So what holds here holds for all of them: only a little is held at a time, it can be
//! stopped, and what a file never wrote is no number.

use super::TILES;
use super::job::{Got, Job, Not, from_each, stopped};
use super::read::{File, bad, broken, last_part, there};
use ras_commander_fast_hdf::hdf::{NumericKind, NumericValues, Slice};
use std::array::from_fn;
use std::ops::Range;
use std::sync::mpsc::sync_channel;

/// A tile grows up to this many bytes, unless a single chunk is larger.
const TILE: usize = 2 << 20;
/// How many chunks are unpacked, and how many bytes, before it is asked again whether to stop.
const CHUNKS: usize = 1000;
const UNPACKED: usize = 16 << 20;
/// To find some chunks, the library goes through the list of all that a table has. So a table with
/// very many of them is read in this many parts at most, or that would take longer than the rest.
const PARTS: usize = 200;
/// With fewer numbers than this a thread costs more than it saves.
const FEW: usize = 100_000;

/// What a table has to hold.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Holds {
    Decimals,
    Whole,
}

/// A table with rows and columns, or a list, which has one column. Nothing of it is held.
#[derive(Clone)]
pub(super) struct Table<'a> {
    pub file: &'a File,
    pub path: String,
    pub rows: usize,
    pub columns: usize,
    list: bool,
    /// Its numbers have 32 bits.
    pub single: bool,
    /// Bytes of a number in the file.
    wide: usize,
    /// Rows and columns of a chunk. A file can only be unpacked one chunk at a time.
    chunk: Option<[usize; 2]>,
    /// It is stored in one piece, which was never written.
    unwritten: bool,
}

impl<'a> Table<'a> {
    /// `None` if the file has no such table.
    pub fn open(file: &'a File, path: &str, holds: Holds) -> Got<Option<Self>> {
        let name = last_part(path);
        let about = there(file.s.numeric_capability(path)).map_err(|e| broken(file, name, &e))?;
        let Some(about) = about else {
            return Ok(None);
        };
        let (rows, columns) = match about.shape[..] {
            [rows] => (rows, 1),
            [rows, columns] => (rows, columns),
            _ => return Err(bad(file, name, "has no rows and columns")),
        };
        let wide = about.kind.and_then(|kind| match kind {
            NumericKind::I8 | NumericKind::U8 => Some((1, Holds::Whole)),
            NumericKind::I16 | NumericKind::U16 => Some((2, Holds::Whole)),
            NumericKind::I32 | NumericKind::U32 => Some((4, Holds::Whole)),
            NumericKind::I64 | NumericKind::U64 => Some((8, Holds::Whole)),
            NumericKind::F32 => Some((4, Holds::Decimals)),
            NumericKind::F64 => Some((8, Holds::Decimals)),
            _ => None,
        });
        let wide = match wide {
            Some((wide, what)) if what == holds => wide,
            _ => {
                let mut not = match holds {
                    Holds::Decimals => bad(file, name, "holds no decimal numbers"),
                    Holds::Whole => bad(file, name, "holds no whole numbers"),
                };
                not.detail = Some(format!("{path}: {:?}", about.encoding));
                return Err(not);
            }
        };
        // No file holds so many, and what is worked out from it would overflow.
        let bytes = rows.checked_mul(columns).and_then(|n| n.checked_mul(8));
        if bytes.is_none_or(|n| n > i64::MAX as u64) {
            let why = format!("says it has {rows} rows and {columns} columns, which can't be");
            return Err(bad(file, name, &why));
        }
        let chunk = about.chunks.map(|c| {
            let side = |i: usize| c.get(i).map_or(1, |n| (*n).max(1) as usize);
            [side(0), side(1)]
        });
        Ok(Some(Self {
            file,
            path: path.into(),
            rows: rows as usize,
            columns: columns as usize,
            list: about.shape.len() == 1,
            single: about.kind == Some(NumericKind::F32),
            wide,
            chunk,
            unwritten: chunk.is_none() && !file.stored(path)?,
        }))
    }

    pub fn name(&self) -> &str {
        last_part(&self.path)
    }

    /// Says what is wrong with it.
    pub fn bad(&self, why: &str) -> Not {
        bad(self.file, self.name(), why)
    }

    /// An error unless it has as many rows or columns, `what`, as one of these.
    pub fn fits(&self, found: usize, wanted: &[usize], what: &str) -> Got<()> {
        if wanted.contains(&found) {
            return Ok(());
        }
        let mut wanted: Vec<_> = wanted.iter().map(ToString::to_string).collect();
        wanted.dedup();
        let why = format!("has {found} {what} instead of {}", wanted.join(" or "));
        Err(self.bad(&why))
    }

    /// Bytes of a number once it is read. Whole numbers are held as decimals of 64 bits.
    pub fn held(&self) -> usize {
        if self.single { 4 } else { 8 }
    }

    /// How many rows are packed together.
    pub fn high(&self) -> usize {
        self.chunk.map_or(1, |c| c[0])
    }

    /// How many chunks so many rows and columns have, if they begin with one.
    fn chunks(&self, rows: usize, columns: usize) -> usize {
        let [high, across] = self.chunk.unwrap_or([usize::MAX; 2]);
        rows.div_ceil(high).saturating_mul(columns.div_ceil(across))
    }

    /// How many of its chunks are unpacked before it is asked again whether to stop.
    fn at_once(&self) -> usize {
        CHUNKS.max(self.chunks(self.rows, self.columns) / PARTS)
    }

    /// The numbers of these rows and columns. `go_on` is an error once it is stopped.
    pub fn read(&self, part: [Range<usize>; 2], go_on: &impl Fn() -> Got<()>) -> Got<Held> {
        if self.unwritten {
            let all = part[0].len() * part[1].len();
            return Ok(Held::new(self.single, all, f64::NAN));
        }
        let Some([high, across]) = self.chunk else {
            return self.take(&part, go_on);
        };
        let [rows, columns] = part;
        // Whole chunks, as many as may be unpacked together.
        let bytes = high.saturating_mul(across).saturating_mul(self.wide);
        let most = (UNPACKED / bytes.max(1)).clamp(1, self.at_once());
        let begin = [rows.start / high * high, columns.start / across * across];
        let beside = (columns.end - begin[1]).div_ceil(across).min(most);
        let below = most / beside;
        let mut out: Option<Held> = None;
        for row in (begin[0]..rows.end).step_by(high * below) {
            for column in (begin[1]..columns.end).step_by(across * beside) {
                let part = [
                    row.max(rows.start)..rows.end.min(row + high * below),
                    column.max(columns.start)..columns.end.min(column + across * beside),
                ];
                let held = self.take(&part, go_on)?;
                if part == [rows.clone(), columns.clone()] {
                    return Ok(held);
                }
                let all = rows.len() * columns.len();
                let out = out.get_or_insert_with(|| Held::new(self.single, all, f64::NAN));
                for (i, row) in part[0].clone().enumerate() {
                    let to = (row - rows.start) * columns.len() + part[1].start - columns.start;
                    out.copy(to, &held, i * part[1].len(), part[1].len());
                }
            }
        }
        Ok(out.unwrap_or_else(|| Held::new(self.single, 0, 0.0)))
    }

    /// Reads a part at once. The library gives zeros for a chunk that was never written. Only how
    /// many it unpacks tells them from numbers.
    fn take(&self, part: &[Range<usize>; 2], go_on: &impl Fn() -> Got<()>) -> Got<Held> {
        go_on()?;
        let Some(chunk) = self.chunk else {
            return Ok(self.numbers(part)?.0);
        };
        let of = [0, 1].map(|i| part[i].start / chunk[i]..part[i].end.div_ceil(chunk[i]));
        let chunks = of[0].len() * of[1].len();
        // It doesn't count those of a whole table.
        let whole = *part == [0..self.rows, 0..self.columns];
        if !whole || chunks == 1 {
            let (mut held, mut seen) = self.numbers(part)?;
            if whole {
                seen = self.numbers(&[0..1, 0..1])?.1;
            }
            if seen == 0 {
                held.clear();
            }
            if seen == 0 || seen >= chunks as u64 {
                return Ok(held);
            }
        }
        // Which ones were written shows when each half is read by itself.
        let side = usize::from(of[1].len() > of[0].len());
        let middle = (of[side].start + of[side].len() / 2) * chunk[side];
        let mut halves = [part.clone(), part.clone()];
        halves[0][side].end = middle;
        halves[1][side].start = middle;
        let across = part[1].len();
        let mut held = Held::new(self.single, part[0].len() * across, f64::NAN);
        for half in halves {
            let read = self.take(&half, go_on)?;
            for (i, row) in half[0].clone().enumerate() {
                let to = (row - part[0].start) * across + half[1].start - part[1].start;
                held.copy(to, &read, i * half[1].len(), half[1].len());
            }
        }
        Ok(held)
    }

    /// What the library gives for a part, and how many chunks it unpacked.
    fn numbers(&self, part: &[Range<usize>; 2]) -> Got<(Held, u64)> {
        let unpacked = || {
            let count = self.file.s.chunk_cache_stats();
            count.hits + count.misses
        };
        // A step after the only one changes nothing, but a table of one row or column isn't taken
        // for a whole one then.
        let slices = part.clone().map(|side| {
            let step = if side.len() == 1 { 2 } else { 1 };
            Slice::new(side.start as u64, side.end as u64, step)
        });
        let slices = &slices[..if self.list { 1 } else { 2 }];
        let before = unpacked();
        let read = &self.file.s;
        let read = read.read_numeric_bounded(&self.path, Some(slices), usize::MAX);
        let unread = |why: &str| broken(self.file, self.name(), why);
        let read = read.map_err(|e| unread(&e.to_string()))?;
        let held = Held::of(read.values).ok_or_else(|| unread("no such numbers"))?;
        Ok((held, unpacked() - before))
    }
}

/// Numbers as they were read.
pub(super) enum Held {
    Single(Vec<f32>),
    Double(Vec<f64>),
}

impl Held {
    pub fn new(single: bool, all: usize, value: f64) -> Self {
        match single {
            true => Self::Single(vec![value as f32; all]),
            false => Self::Double(vec![value; all]),
        }
    }

    pub fn at(&self, i: usize) -> f64 {
        match self {
            Self::Single(v) => f64::from(v[i]),
            Self::Double(v) => v[i],
        }
    }

    pub fn set(&mut self, i: usize, value: f64) {
        match self {
            Self::Single(v) => v[i] = value as f32,
            Self::Double(v) => v[i] = value,
        }
    }

    fn clear(&mut self) {
        match self {
            Self::Single(v) => v.fill(f32::NAN),
            Self::Double(v) => v.fill(f64::NAN),
        }
    }

    /// Both come from the same table, so they are of one type.
    fn copy(&mut self, to: usize, other: &Self, from: usize, count: usize) {
        let (to, from) = (to..to + count, from..from + count);
        match (self, other) {
            (Self::Single(a), Self::Single(b)) => a[to].copy_from_slice(&b[from]),
            (Self::Double(a), Self::Double(b)) => a[to].copy_from_slice(&b[from]),
            _ => {}
        }
    }

    fn of(values: NumericValues) -> Option<Self> {
        fn whole<T: Copy>(v: &[T], as_decimal: impl Fn(T) -> f64) -> Held {
            Held::Double(v.iter().map(|x| as_decimal(*x)).collect())
        }
        Some(match values {
            NumericValues::F32(v) => Self::Single(v),
            NumericValues::F64(v) => Self::Double(v),
            NumericValues::I8(v) => whole(&v, f64::from),
            NumericValues::I16(v) => whole(&v, f64::from),
            NumericValues::I32(v) => whole(&v, f64::from),
            NumericValues::I64(v) => whole(&v, |x| x as f64),
            NumericValues::U8(v) => whole(&v, f64::from),
            NumericValues::U16(v) => whole(&v, f64::from),
            NumericValues::U32(v) => whole(&v, f64::from),
            NumericValues::U64(v) => whole(&v, |x| x as f64),
            _ => return None,
        })
    }
}

/// Rows or columns that belong together: which one it is in each file.
#[derive(Clone, Copy)]
pub(super) enum Side<'a, const N: usize> {
    /// So many from the first on, the same in every file.
    First(usize),
    Of(&'a [[usize; N]]),
}

impl<const N: usize> Side<'_, N> {
    pub fn len(&self) -> usize {
        match self {
            Self::First(all) => *all,
            Self::Of(all) => all.len(),
        }
    }

    fn at(&self, i: usize) -> [usize; N] {
        match self {
            Self::First(_) => [i; N],
            Self::Of(all) => all[i],
        }
    }

    /// Cuts it into pieces that no file has to read more than `most` rows or columns for. Where
    /// possible a piece ends where a chunk of the file with the larger ones does, because a chunk
    /// that is cut is unpacked again for the next piece.
    pub fn pieces(&self, chunk: [usize; N], most: usize) -> Vec<Range<usize>> {
        let largest = (0..N).max_by_key(|f| chunk[*f]).unwrap_or(0);
        let whole = most / chunk[largest] * chunk[largest];
        let (all, most) = (self.len(), most.max(1));
        if let Self::First(all) = *self {
            let step = if whole > 0 { whole } else { most };
            let starts = (0..all).step_by(step);
            return starts.map(|i| i..all.min(i + step)).collect();
        }
        let mut out = Vec::new();
        let mut from = 0;
        while from < all {
            let (mut low, mut high) = (self.at(from), self.at(from));
            let (mut to, mut border) = (from + 1, from);
            while to < all {
                let (was, now) = (self.at(to - 1), self.at(to));
                let entered = |f: usize| now[f] / chunk[f] != was[f] / chunk[f];
                if entered(largest) {
                    border = to;
                }
                // A chunk that lies between the two needn't be read.
                if (0..N).any(|f| now[f] / chunk[f] > was[f] / chunk[f] + 1) {
                    break;
                }
                low = from_fn(|f| low[f].min(now[f]));
                high = from_fn(|f| high[f].max(now[f]));
                if (0..N).any(|f| high[f] - low[f] >= most) {
                    to = if border > from { border } else { to };
                    break;
                }
                to += 1;
            }
            out.push(from..to);
            from = to;
        }
        out
    }

    /// From the first to behind the last one that a file has in this piece.
    fn span(&self, file: usize, piece: &Range<usize>) -> Range<usize> {
        if let Self::First(_) = self {
            return piece.clone();
        }
        let all = piece.clone().map(|i| self.at(i)[file]);
        let ends = all.fold((usize::MAX, 0), |(a, b), i| (a.min(i), b.max(i + 1)));
        ends.0..ends.1
    }
}

/// Some rows and columns that belong together, with the numbers of every file.
pub(super) struct Tile<'a, const N: usize> {
    pub rows: Range<usize>,
    pub columns: Range<usize>,
    sides: [Side<'a, N>; 2],
    /// The rows and columns of each file that are held.
    parts: [[Range<usize>; 2]; N],
    held: [Held; N],
}

impl<const N: usize> Tile<'_, N> {
    /// How many each file has here.
    pub fn numbers(&self) -> usize {
        self.rows.len() * self.columns.len()
    }

    /// Hands over the numbers of every file for each row and column, row by row.
    pub fn each(&self, mut see: impl FnMut(usize, usize, [f64; N])) {
        for row in self.rows.clone() {
            let at = self.sides[0].at(row);
            let begin: [usize; N] = from_fn(|f| {
                let [rows, columns] = &self.parts[f];
                (at[f] - rows.start) * columns.len()
            });
            for column in self.columns.clone() {
                let at = self.sides[1].at(column);
                let number = |f: usize| {
                    let from = self.parts[f][1].start;
                    self.held[f].at(begin[f] + at[f] - from)
                };
                see(row, column, from_fn(number));
            }
        }
    }
}

/// The rows and the columns of a tile.
type Cut = [Range<usize>; 2];

/// How the rows and columns are cut into tiles that together stay below `room` bytes. For every
/// file one tile is counted while the next one is read, and a chunk is there packed and unpacked.
fn cut<const N: usize>(
    tables: &[&Table; N],
    sides: [Side<N>; 2],
    room: usize,
    repeats: usize,
) -> Got<Vec<Cut>> {
    let chunk = tables.map(|t| t.chunk.unwrap_or([1; 2]));
    let bytes = |f: usize| match tables[f].chunk {
        Some([high, across]) => high.saturating_mul(across).saturating_mul(tables[f].wide),
        None => 0,
    };
    let unpacked = (0..N).map(bytes).fold(0, usize::saturating_add);
    let held = tables.iter().map(|t| t.held()).max().unwrap_or(8);
    let most = room.saturating_sub(unpacked.saturating_mul(2)) / (2 * N * held + 8 * repeats);
    if most < 1000 {
        let largest = (0..N).max_by_key(|f| bytes(*f)).unwrap_or(0);
        let why = format!(
            "is stored in chunks of {} MB, more than this program unpacks",
            bytes(largest) >> 20
        );
        return Err(tables[largest].bad(&why));
    }
    // One chunk of the file with the larger ones, or as much of it as there is room for.
    let largest = [0, 1].map(|side| chunk.iter().map(|c| c[side]).max().unwrap_or(1));
    let [rows, columns] = sides.each_ref().map(Side::len);
    let mut high = largest[0].min(rows).min(most);
    let mut across = largest[1].min(columns).min(most / high);
    // Then more of them, first beside each other and then below, while a tile stays small. A table
    // with very many chunks gets larger ones.
    let many = tables
        .iter()
        .zip(chunk)
        .map(|(t, [a, b])| match t.at_once() {
            CHUNKS => 0,
            many => many.saturating_mul(a * b),
        });
    let small = (TILE / held).max(many.max().unwrap_or(0)).min(most);
    let grow = |high: usize, across: usize| {
        let chunks = tables.iter();
        let chunks = chunks.map(|t| t.at_once() / t.chunks(high, across).max(1));
        chunks
            .min()
            .unwrap_or(1)
            .min(small / (high * across))
            .max(1)
    };
    across = columns.min(across * grow(high, across));
    if across == columns {
        high = rows.min(high * grow(high, across));
    }
    let across = sides[1].pieces(chunk.map(|c| c[1]), across);
    let high = sides[0].pieces(chunk.map(|c| c[0]), high);
    let of = |rows: Range<usize>| across.iter().map(move |c| [rows.clone(), c.clone()]);
    Ok(high.into_iter().flat_map(of).collect())
}

impl Job<'_> {
    /// Goes through one table of every file side by side and hands over tile after tile. The rows
    /// of a column always come in their order. A later part can take more files than two, or have
    /// one time drawn, by giving other tables and other rows.
    pub(super) fn through<const N: usize>(
        &self,
        tables: [&Table; N],
        rows: Side<N>,
        columns: Side<N>,
        see: impl FnMut(&Tile<N>) -> Got<()>,
    ) -> Got<()> {
        self.within(TILES, tables, [rows, columns], see)
    }

    fn within<const N: usize>(
        &self,
        room: usize,
        tables: [&Table; N],
        sides: [Side<N>; 2],
        mut see: impl FnMut(&Tile<N>) -> Got<()>,
    ) -> Got<()> {
        self.go_on()?;
        let [rows, columns] = sides.each_ref().map(Side::len);
        if rows == 0 || columns == 0 {
            return Ok(());
        }
        // A repeat contributes one f64 per value of a pair tile.
        let repeats = if N == 2 { self.repeats.len() } else { 0 };
        let cuts = cut(&tables, sides, room, repeats)?;
        let part = |f: usize, cut: &Cut| [0, 1].map(|side| sides[side].span(f, &cut[side]));
        let mut seen = |cut: &Cut, held: [Held; N]| {
            see(&Tile {
                rows: cut[0].clone(),
                columns: cut[1].clone(),
                sides,
                parts: from_fn(|f| part(f, cut)),
                held,
            })?;
            self.go_on()
        };
        let cancel = self.cancel;
        let read = |f: usize, cut: &Cut| tables[f].read(part(f, cut), &|| stopped(cancel));
        if rows.saturating_mul(columns) < FEW {
            return cuts
                .iter()
                .try_for_each(|cut| seen(cut, from_each(|f| read(f, cut))?));
        }
        std::thread::scope(|scope| {
            let readers: [_; N] = from_fn(|f| {
                let (give, take) = sync_channel(0);
                let (cuts, read) = (&cuts, &read);
                let reader = scope.spawn(move || {
                    for cut in cuts {
                        let got = read(f, cut);
                        let last = got.is_err();
                        // Nobody takes it once another file has failed.
                        if give.send(got).is_err() || last {
                            return;
                        }
                    }
                });
                (take, reader)
            });
            let broke = |f: usize| {
                let mut not = bad(tables[f].file, tables[f].name(), "can't be read");
                not.detail = Some("the reader broke off".into());
                not
            };
            let done = cuts.iter().try_for_each(|cut| {
                let held = from_each(|f| readers[f].0.recv().unwrap_or_else(|_| Err(broke(f))));
                seen(cut, held?)
            });
            for (take, reader) in readers {
                drop(take);
                // It has said so by breaking off.
                let _ = reader.join();
            }
            done
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::Settings;
    use super::super::job::Not;
    use super::super::read::made_up::{self, Values};
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    const ROWS: usize = 30;
    const COLUMNS: usize = 200;

    /// Two files with a table of the numbers 0, 1, 2 ... in chunks of these sizes.
    struct Made([std::path::PathBuf; 2]);

    impl Drop for Made {
        fn drop(&mut self) {
            for path in &self.0 {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    fn made(chunks: [Option<[usize; 2]>; 2], unwritten: &[usize]) -> Made {
        large(chunks, unwritten, [ROWS, COLUMNS])
    }

    fn large(chunks: [Option<[usize; 2]>; 2], unwritten: &[usize], size: [usize; 2]) -> Made {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        Made(chunks.map(|chunk| {
            let mut file = made_up::File::default();
            let path = format!("{}/Flow", super::super::TIME);
            let all = (0..size[0] * size[1]).map(|i| i as f32).collect();
            file.put(&path, &size, Values::F32(all));
            file.put("Geometry/Something", &[1], Values::F32(vec![0.0]));
            if let Some(chunk) = chunk {
                file.cut(&path, &chunk, unwritten);
            }
            let count = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("validate-tiles-{}-{count}.hdf", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, file.bytes()).unwrap();
            path
        }))
    }

    fn with<T>(made: &Made, cancel: &AtomicBool, go: impl Fn(&Job, [&Table; 2]) -> T) -> T {
        let files = File::both(made.0.each_ref().map(|p| &**p), cancel, &|_| {}).unwrap();
        let path = format!("{}/Flow", super::super::TIME);
        let tables = files.each_ref().map(|f| {
            let table = Table::open(f, &path, Holds::Decimals);
            table.unwrap().unwrap()
        });
        let job = Job::new(files.each_ref(), "ft", Settings::of("ft"), cancel, &|_| {});
        go(&job, tables.each_ref())
    }

    const LAYOUTS: [Option<[usize; 2]>; 7] = [
        None,
        Some([1, 1]),
        Some([ROWS, 1]),
        Some([1, COLUMNS]),
        Some([7, 60]),
        Some([4, 33]),
        Some([ROWS, COLUMNS]),
    ];

    /// As little room as it works with: 1000 numbers for each tile, besides the chunks.
    fn tight(tables: &[&Table; 2]) -> usize {
        let chunk = |f: usize| tables[f].chunk.map_or(0, |[a, b]| a * b * 4);
        2 * (chunk(0) + chunk(1)) + 4 * 4 * 1000
    }

    #[test]
    fn a_rejected_repeat_ends_the_pass_after_this_tile() {
        let go = AtomicBool::new(false);
        let files = made([None; 2], &[]);
        with(&files, &go, |parent, tables| {
            let mut job = parent.first_only();
            job.repeats.push(parent.first_only());
            let sides = [Side::First(ROWS), Side::First(COLUMNS)];
            let mut tiles = 0;
            // One more f64 per value for the repeat.
            let room = tight(&tables) + 8 * 1000;
            let seen = job.within(room, tables, sides, |_| {
                tiles += 1;
                job.repeats[0].reject(Not::default());
                Ok(())
            });
            assert!(seen.is_err() && tiles == 1, "{tiles}");
        });
    }

    #[test]
    fn every_number_comes_once_whatever_the_chunks_and_the_room() {
        let go = AtomicBool::new(false);
        // The second file has every row one later, and its columns the other way round.
        let rows: Vec<_> = (0..ROWS - 1).map(|row| [row, row + 1]).collect();
        let columns: Vec<_> = (0..COLUMNS).map(|c| [c, COLUMNS - 1 - c]).collect();
        for first in LAYOUTS {
            for second in LAYOUTS {
                let files = made([first, second], &[]);
                with(&files, &go, |job, tables| {
                    for room in [TILES, tight(&tables)] {
                        let mut last = vec![None; COLUMNS];
                        let mut count = 0;
                        let sides = [Side::Of(&rows), Side::Of(&columns)];
                        let seen = job.within(room, tables, sides, |tile| {
                            tile.each(|row, column, [a, b]| {
                                let of = |r: usize, c: usize| (r * COLUMNS + c) as f64;
                                assert_eq!(a, of(row, column));
                                assert_eq!(b, of(row + 1, COLUMNS - 1 - column));
                                assert!(last[column] < Some(row), "the rows come in their order");
                                last[column] = Some(row);
                                count += 1;
                            });
                            Ok(())
                        });
                        seen.unwrap();
                        assert_eq!(count, rows.len() * COLUMNS, "{first:?} {second:?}");
                    }
                });
            }
        }
    }

    #[test]
    fn no_tile_is_larger_than_its_share_of_the_room() {
        let go = AtomicBool::new(false);
        for first in LAYOUTS {
            for second in LAYOUTS {
                with(&made([first, second], &[]), &go, |_, tables| {
                    let sides = [Side::First(ROWS), Side::First(COLUMNS)];
                    let room = tight(&tables);
                    let tiles = cut(&tables, sides, room, 0).unwrap();
                    let numbers = |tile: &Cut| tile.iter().map(Range::len).product::<usize>();
                    assert!(tiles.iter().all(|t| numbers(t) <= 1000), "{tiles:?}");
                    let all: usize = tiles.iter().map(numbers).sum();
                    assert_eq!(all, ROWS * COLUMNS, "{first:?} {second:?}");
                    let why = cut(&tables, sides, room - 1, 0).err().unwrap().reason;
                    assert!(why.contains("more than this program unpacks"), "{why}");
                });
            }
        }
    }

    #[test]
    fn a_piece_ends_where_a_chunk_does_and_skips_what_nobody_needs() {
        let every: Vec<_> = (0..10).map(|i| [i, i]).collect();
        let pieces = |all: &[[usize; 2]], chunk, most| Side::Of(all).pieces(chunk, most);
        assert_eq!(pieces(&every, [3, 1], 7), [0..6, 6..10]);
        assert_eq!(Side::<2>::First(10).pieces([3, 1], 7), [0..6, 6..10]);
        assert_eq!(pieces(&every, [3, 4], 4), [0..4, 4..8, 8..10]);
        // A chunk that is too large is cut.
        assert_eq!(pieces(&every, [100, 1], 6), [0..6, 6..10]);
        // The second file has five times as many rows, two in a chunk.
        let fifth: Vec<_> = (0..4).map(|i| [i, 5 * i]).collect();
        assert_eq!(pieces(&fifth, [1, 2], 100), [0..1, 1..2, 2..3, 3..4]);
        assert_eq!(pieces(&fifth, [1, 5], 11), [0..3, 3..4]);
    }

    #[test]
    fn an_unwritten_chunk_holds_no_number_and_the_others_do() {
        let go = AtomicBool::new(false);
        const ALL: [usize; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
        // Three rows of four chunks, the last of which are cut off by the table's end.
        for unwritten in [&[][..], &[0], &[6, 11], &[3, 4, 5], &ALL[1..], &ALL[..]] {
            let files = made([Some([13, 60]), None], unwritten);
            with(&files, &go, |job, tables| {
                let sides = [Side::First(ROWS), Side::First(COLUMNS)];
                let seen = job.through(tables, sides[0], sides[1], |tile| {
                    tile.each(|row, column, [a, b]| {
                        let gone = unwritten.contains(&(row / 13 * 4 + column / 60));
                        assert_eq!(a.is_nan(), gone, "{unwritten:?} at {row}, {column}");
                        assert!(gone || a == b);
                    });
                    Ok(())
                });
                seen.unwrap();
            });
        }
    }

    /// The library doesn't count the chunks when it is asked for a whole table.
    #[test]
    fn a_table_that_is_read_whole_is_known_to_be_written() {
        let go = AtomicBool::new(false);
        for size in [[1, 1], [1, 5], [5, 1], [4, 6]] {
            for chunk in [[1, 1], [2, 3], [4, 6]] {
                let chunk = [0, 1].map(|i| chunk[i].min(size[i]));
                for unwritten in [&[][..], &[0]] {
                    let files = large([Some(chunk), None], unwritten, size);
                    with(&files, &go, |_, [table, _]| {
                        let all = table.read([0..size[0], 0..size[1]], &|| Ok(())).unwrap();
                        for (row, column) in
                            (0..size[0]).flat_map(|r| (0..size[1]).map(move |c| (r, c)))
                        {
                            let gone = !unwritten.is_empty() && row < chunk[0] && column < chunk[1];
                            let i = row * size[1] + column;
                            let expected = if gone { None } else { Some(i as f64) };
                            let found = Some(all.at(i)).filter(|n| !n.is_nan());
                            assert_eq!(found, expected, "{size:?} in {chunk:?}, {unwritten:?}");
                        }
                    });
                }
            }
        }
    }

    #[test]
    fn how_far_it_is_is_not_said_after_stop() {
        let go = AtomicBool::new(false);
        let files = made([None; 2], &[]);
        let files = File::both(files.0.each_ref().map(|p| &**p), &go, &|_| {}).unwrap();
        let said = AtomicUsize::new(0);
        let say = |_| _ = said.fetch_add(1, Ordering::Relaxed);
        let job = Job::new(files.each_ref(), "ft", Settings::of("ft"), &go, &say);
        job.told(1);
        go.store(true, Ordering::Relaxed);
        job.told(1);
        assert_eq!(said.into_inner(), 1);
    }

    /// The reader is asked before every thousand chunks, so a tile of many small ones doesn't have
    /// to be finished first.
    #[test]
    fn a_tile_can_be_stopped_halfway() {
        let go = AtomicBool::new(false);
        with(&made([Some([1, 1]), None], &[]), &go, |_, [table, _]| {
            // Six thousand chunks, five rows at a time.
            for allowed in 0..7 {
                let asked = AtomicUsize::new(0);
                let go_on = || match asked.fetch_add(1, Ordering::Relaxed) {
                    n if n < allowed => Ok(()),
                    _ => Err(Not::from("Stopped.".to_owned())),
                };
                let unpacked = || {
                    let count = table.file.s.chunk_cache_stats();
                    count.hits + count.misses
                };
                let before = unpacked();
                let read = table.read([0..ROWS, 0..COLUMNS], &go_on);
                assert_eq!(asked.into_inner(), 6.min(allowed + 1));
                let each_once = 1000 * allowed.min(6) as u64;
                assert_eq!(unpacked() - before, each_once);
                // What comes out of several calls is the same as out of one.
                match read {
                    Ok(all) => assert!((0..ROWS * COLUMNS).all(|i| all.at(i) == i as f64)),
                    Err(_) => assert!(allowed < 6),
                }
            }
        });
    }

    #[test]
    fn a_table_of_very_many_chunks_is_read_in_a_few_hundred_parts() {
        let go = AtomicBool::new(false);
        with(&made([Some([7, 60]), None], &[]), &go, |_, [table, _]| {
            let [rows, columns] = [289, 1_000_000];
            for (chunk, tiles, numbers) in [
                ([64, 8], 160..240, 1 << 21),
                ([289, 1], 160..240, 1 << 21),
                // Usually it is their size that counts.
                ([64, 1000], 500..1000, TILE / 4),
                ([1, 1_000_000], 289..290, 1_000_000),
            ] {
                let table = Table {
                    rows,
                    columns,
                    chunk: Some(chunk),
                    ..table.clone()
                };
                let sides = [Side::First(rows), Side::First(columns)];
                let all = cut(&[&table, &table], sides, TILES, 0).unwrap();
                assert!(tiles.contains(&all.len()), "{chunk:?}: {}", all.len());
                for [rows, columns] in all {
                    assert!(rows.len() * columns.len() <= numbers, "{chunk:?}");
                    let chunks = table.chunks(rows.len(), columns.len());
                    assert!(chunks <= table.at_once(), "{chunk:?}: {chunks}");
                }
            }
        });
    }

    /// Then every file has a thread of its own.
    #[test]
    fn a_large_table_comes_whole_and_can_be_stopped() {
        let go = AtomicBool::new(false);
        let size = [300, 400];
        let files = large([Some([30, 50]), Some([1, 400])], &[], size);
        with(&files, &go, |job, tables| {
            let sides = [Side::First(size[0]), Side::First(size[1])];
            // With tiles as small as they can be, so that there are many of them.
            let all = |see: &mut dyn FnMut(&Tile<2>) -> Got<()>| {
                job.within(tight(&tables), tables, sides, see)
            };
            let mut count = 0;
            let mut tiles = 0;
            let seen = all(&mut |tile| {
                tiles += 1;
                tile.each(|row, column, pair| {
                    assert_eq!(pair, [(row * size[1] + column) as f64; 2]);
                    count += 1;
                });
                Ok(())
            });
            seen.unwrap();
            assert_eq!(count, size[0] * size[1]);
            assert!(tiles > 100, "{tiles}");
            // What is wrong with a tile ends it, and so does Stop.
            let mut tiles = 0;
            let seen = all(&mut |_| {
                tiles += 1;
                match tiles {
                    3 => Err(Not::from("Enough.".to_owned())),
                    _ => Ok(()),
                }
            });
            assert_eq!((seen.unwrap_err().reason.as_str(), tiles), ("Enough.", 3));
            let mut tiles = 0;
            let seen = all(&mut |_| {
                tiles += 1;
                go.store(true, Ordering::Relaxed);
                Ok(())
            });
            // The next one could be there already.
            assert!(seen.is_err() && tiles <= 2, "{tiles}");
        });
        assert!(File::both(files.0.each_ref().map(|p| &**p), &go, &|_| {}).is_err());
    }
}

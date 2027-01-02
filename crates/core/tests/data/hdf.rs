//! Writes small HDF5 files for the tests: groups, tables and attributes, without compression. So a
//! test can say in its own words what is in a file, and change it. A table can be stored in chunks,
//! of which some were never written.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
pub enum Values {
    F32(Vec<f32>),
    F64(Vec<f64>),
    I32(Vec<i32>),
    /// Whole numbers of so many bytes, with a sign or without.
    Whole(usize, bool, Vec<i64>),
    Text(Vec<String>),
    /// Named columns of text, one row for each value.
    Columns(Vec<(&'static str, Vec<String>)>),
    /// The same with a type for each column.
    Record(Vec<(&'static str, Values)>),
}

#[derive(Debug, Clone)]
pub struct Table {
    /// None for a single value.
    pub size: Vec<usize>,
    pub values: Values,
    pub chunks: Option<Chunks>,
    /// Its place in the file was never given out. Only for one that isn't in chunks.
    pub unwritten: bool,
}

/// How a table is cut up in the file.
#[derive(Debug, Clone)]
pub struct Chunks {
    pub size: Vec<usize>,
    /// The numbers of those that were never written, counted row by row.
    pub unwritten: Vec<usize>,
    /// The number of one that the file promises behind its own end.
    pub lost: Option<usize>,
}

/// A program that has a file open for writing says so with this in the newer versions of the
/// format, here one that lets others read it meanwhile.
pub const OPEN: u8 = 5;

/// What a file holds, by path. The groups are those the paths name.
#[derive(Debug, Clone, Default)]
pub struct File {
    pub tables: BTreeMap<String, Table>,
    pub attributes: BTreeMap<(String, String), Table>,
}

pub fn texts(all: &[&str]) -> Vec<String> {
    all.iter().map(ToString::to_string).collect()
}

impl File {
    pub fn put(&mut self, path: &str, size: &[usize], values: Values) {
        let table = Table {
            size: size.to_vec(),
            values,
            chunks: None,
            unwritten: false,
        };
        self.tables.insert(path.into(), table);
    }

    /// Stores the table at `path` in chunks of this size. A table without any numbers has none.
    pub fn cut(&mut self, path: &str, size: &[usize], unwritten: &[usize]) {
        self.table(path).chunks = Some(Chunks {
            size: size.to_vec(),
            unwritten: unwritten.to_vec(),
            lost: None,
        });
    }

    /// Stores the table at `path` in chunks of this size, one of which can't be read.
    pub fn lose(&mut self, path: &str, size: &[usize], lost: usize) {
        self.cut(path, size, &[]);
        self.table(path).chunks.as_mut().unwrap().lost = Some(lost);
    }

    pub fn say(&mut self, path: &str, name: &str, size: &[usize], values: Values) {
        let value = Table {
            size: size.to_vec(),
            values,
            chunks: None,
            unwritten: false,
        };
        self.attributes.insert((path.into(), name.into()), value);
    }

    /// Takes a table away with all that is said of it.
    pub fn remove(&mut self, path: &str) {
        self.tables.remove(path).expect("no such table");
        self.attributes.retain(|(of, _), _| of != path);
    }

    /// The table at `path`, which has to be there.
    pub fn table(&mut self, path: &str) -> &mut Table {
        let there = self.tables.get_mut(path);
        there.unwrap_or_else(|| panic!("no table {path}"))
    }

    /// Changes one number of a table.
    pub fn set(&mut self, path: &str, [row, column]: [usize; 2], value: f64) {
        let table = self.table(path);
        let at = row * table.size.get(1).copied().unwrap_or(1) + column;
        match &mut table.values {
            Values::F32(v) => v[at] = value as f32,
            Values::F64(v) => v[at] = value,
            Values::I32(v) => v[at] = value as i32,
            Values::Whole(_, _, v) => v[at] = value as i64,
            _ => panic!("{path} holds text"),
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut paths = BTreeSet::from([""]);
        for path in self
            .tables
            .keys()
            .chain(self.attributes.keys().map(|k| &k.0))
        {
            let mut path = path.as_str();
            while !path.is_empty() {
                paths.insert(path);
                path = parent(path);
            }
        }
        let mut out = vec![0; 96];
        let mut at = BTreeMap::new();
        // Backwards, so that what a group holds is written before the group.
        for &path in paths.iter().rev() {
            let mut messages = Vec::new();
            if let Some(table) = self.tables.get(path) {
                let data = data(&table.values);
                let layout = match &table.chunks {
                    Some(chunks) => in_chunks(&mut out, &table.size, &data, chunks),
                    None => {
                        let mut layout = vec![3, 1];
                        let at = match table.unwritten {
                            true => u64::MAX,
                            false => out.len() as u64,
                        };
                        layout.extend(at.to_le_bytes());
                        layout.extend((data.len() as u64).to_le_bytes());
                        if !table.unwritten {
                            out.extend(data);
                        }
                        layout
                    }
                };
                pad(&mut out);
                messages.push((1, space(&table.size)));
                messages.push((3, kind(&table.values)));
                messages.push((5, vec![2, 2, 2, 0]));
                messages.push((8, layout));
            } else {
                messages.push((2, [vec![0, 0], vec![0xff; 16]].concat()));
                let own = at.iter().filter(|(p, _): &(&&str, _)| parent(p) == path);
                for (child, address) in own {
                    let name = child.rsplit('/').next().unwrap();
                    let mut link = vec![1, 0, name.len() as u8];
                    link.extend(name.bytes());
                    link.extend(u64::to_le_bytes(*address));
                    messages.push((6, link));
                }
            }
            for ((_, name), value) in self.attributes.iter().filter(|(k, _)| k.0 == path) {
                let (kind, space) = (kind(&value.values), space(&value.size));
                let mut text = vec![3, 0];
                for size in [name.len() + 1, kind.len(), space.len()] {
                    text.extend((size as u16).to_le_bytes());
                }
                text.push(0);
                text.extend(name.bytes());
                text.push(0);
                messages.push((12, [text, kind, space, data(&value.values)].concat()));
            }
            at.insert(path, out.len() as u64);
            let mut body = Vec::new();
            for (kind, mut message) in messages.iter().cloned() {
                pad(&mut message);
                body.extend(u16::to_le_bytes(kind));
                body.extend((message.len() as u16).to_le_bytes());
                body.extend([0; 4]);
                body.extend(message);
            }
            out.extend([1, 0]);
            out.extend((messages.len() as u16).to_le_bytes());
            out.extend(1_u32.to_le_bytes());
            out.extend((body.len() as u32).to_le_bytes());
            out.extend([0; 4]);
            out.extend(body);
        }
        let mut head = b"\x89HDF\r\n\x1a\n\0\0\0\0\0\x08\x08\0\x04\0\x10\0\0\0\0\0".to_vec();
        for number in [0, u64::MAX, out.len() as u64, u64::MAX, 0, at[""]] {
            head.extend(number.to_le_bytes());
        }
        out[..head.len()].copy_from_slice(&head);
        out
    }

    /// The same in version 3 of the format, which says whether a program has it open.
    pub fn newer(&self, open: u8) -> Vec<u8> {
        let mut out = self.bytes();
        let mut head = b"\x89HDF\r\n\x1a\n\x03\x08\x08".to_vec();
        head.push(open);
        head.extend(0_u64.to_le_bytes());
        head.extend(u64::MAX.to_le_bytes());
        head.extend((out.len() as u64).to_le_bytes());
        // Where the first group is.
        head.extend(&out[64..72]);
        head.extend(hdf5_reader::checksum::jenkins_lookup3(&head).to_le_bytes());
        out[..head.len()].copy_from_slice(&head);
        out
    }
}

/// Writes the chunks and the list of them, and gives back where that is.
fn in_chunks(out: &mut Vec<u8>, size: &[usize], data: &[u8], chunks: &Chunks) -> Vec<u8> {
    let wide = match data.len() {
        0 => 4,
        all => all / size.iter().product::<usize>(),
    };
    let mut layout = vec![3, 2, size.len() as u8 + 1];
    let mut list = Vec::new();
    // The numbers a chunk begins with, with rows and columns also for a list.
    let two = |of: &[usize]| [of[0], of.get(1).copied().unwrap_or(1)];
    let ([rows, columns], [high, across]) = (two(size), two(&chunks.size));
    let starts = (0..rows).step_by(high).flat_map(|row| {
        let columns = (0..columns).step_by(across);
        columns.map(move |column| [row, column])
    });
    let starts = starts.enumerate().take_while(|_| !data.is_empty());
    for (number, start) in starts {
        if chunks.unwritten.contains(&number) {
            continue;
        }
        let place = match chunks.lost == Some(number) {
            true => 1 << 40,
            false => out.len() as u64,
        };
        list.push((start, place));
        for row in start[0]..start[0] + high {
            let held = if row < rows {
                across.min(columns - start[1])
            } else {
                0
            };
            let from = (row * columns + start[1]) * wide;
            out.extend(data.iter().skip(from).take(held * wide));
            out.resize(out.len() + (across - held) * wide, 0);
        }
    }
    pad(out);
    let at = if list.is_empty() {
        u64::MAX
    } else {
        out.len() as u64
    };
    out.extend(b"TREE\x01\0");
    out.extend((list.len() as u16).to_le_bytes());
    out.extend([0xff; 16]);
    // The last key stands behind the last chunk.
    for (start, address) in list.iter().copied().chain([([rows, columns], 0)]) {
        out.extend(((high * across * wide) as u32).to_le_bytes());
        out.extend([0; 4]);
        for number in start.iter().take(size.len()).chain([&0]) {
            out.extend((*number as u64).to_le_bytes());
        }
        out.extend(address.to_le_bytes());
    }
    layout.extend(at.to_le_bytes());
    for number in chunks.size.iter().chain([&wide]) {
        layout.extend((*number as u32).to_le_bytes());
    }
    layout
}

fn parent(path: &str) -> &str {
    if path.is_empty() {
        return "-";
    }
    path.rsplit_once('/').map_or("", |p| p.0)
}

fn pad(bytes: &mut Vec<u8>) {
    bytes.resize(bytes.len().next_multiple_of(8), 0);
}

fn space(size: &[usize]) -> Vec<u8> {
    let mut out = vec![1, size.len() as u8, 0, 0, 0, 0, 0, 0];
    out.extend(size.iter().flat_map(|n| (*n as u64).to_le_bytes()));
    out
}

fn width(texts: &[String]) -> usize {
    texts.iter().map(String::len).max().unwrap_or(0).max(1)
}

fn record(columns: &[(&'static str, Vec<String>)]) -> Values {
    let text = columns
        .iter()
        .map(|(name, v)| (*name, Values::Text(v.clone())));
    Values::Record(text.collect())
}

/// Bytes of one value, which its kind says.
fn wide(values: &Values) -> usize {
    u32::from_le_bytes(kind(values)[4..8].try_into().unwrap()) as usize
}

fn text(width: usize) -> Vec<u8> {
    [vec![0x13, 1, 0, 0], (width as u32).to_le_bytes().to_vec()].concat()
}

fn kind(values: &Values) -> Vec<u8> {
    match values {
        Values::F32(_) => b"\x11\x20\x1f\0\x04\0\0\0\0\0\x20\0\x17\x08\0\x17\x7f\0\0\0".to_vec(),
        Values::F64(_) => b"\x11\x20\x3f\0\x08\0\0\0\0\0\x40\0\x34\x0b\0\x34\xff\x03\0\0".to_vec(),
        Values::I32(v) => kind(&Values::Whole(4, true, vec![0; v.len()])),
        Values::Whole(wide, signed, _) => {
            let (wide, signed) = (*wide as u8, 8 * u8::from(*signed));
            vec![0x10, signed, 0, 0, wide, 0, 0, 0, 0, 0, 8 * wide, 0]
        }
        Values::Text(v) => text(width(v)),
        Values::Columns(all) => kind(&record(all)),
        Values::Record(all) => {
            let size: usize = all.iter().map(|(_, v)| wide(v)).sum();
            let mut out = vec![0x36, all.len() as u8, 0, 0];
            out.extend((size as u32).to_le_bytes());
            let mut from = 0;
            for (name, v) in all {
                assert!(size < 256, "one byte says where a column is");
                out.extend(name.bytes().chain([0, from as u8]));
                out.extend(kind(v));
                from += wide(v);
            }
            out
        }
    }
}

fn data(values: &Values) -> Vec<u8> {
    let filled = |text: &String, width: usize| {
        let mut bytes = text.clone().into_bytes();
        bytes.resize(width, 0);
        bytes
    };
    match values {
        Values::F32(v) => v.iter().flat_map(|x| x.to_le_bytes()).collect(),
        Values::F64(v) => v.iter().flat_map(|x| x.to_le_bytes()).collect(),
        Values::I32(v) => v.iter().flat_map(|x| x.to_le_bytes()).collect(),
        Values::Whole(wide, _, v) => {
            let each = v.iter().map(|x| x.to_le_bytes());
            each.flat_map(|x| x.into_iter().take(*wide)).collect()
        }
        Values::Text(v) => v.iter().flat_map(|t| filled(t, width(v))).collect(),
        Values::Columns(all) => data(&record(all)),
        Values::Record(all) => {
            let columns: Vec<_> = all.iter().map(|(_, v)| (data(v), wide(v))).collect();
            let rows = columns.first().map_or(0, |(all, wide)| all.len() / wide);
            (0..rows)
                .flat_map(|row| {
                    columns
                        .iter()
                        .map(move |(all, wide)| &all[row * wide..][..*wide])
                })
                .flatten()
                .copied()
                .collect()
        }
    }
}

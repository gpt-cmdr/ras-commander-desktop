//! Writes small HDF5 files for the tests: groups, tables and attributes, without compression. So a
//! test can say in its own words what is in a file, and change it.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
pub enum Values {
    F32(Vec<f32>),
    F64(Vec<f64>),
    I32(Vec<i32>),
    Text(Vec<String>),
    /// Named columns of text, one row for each value.
    Columns(Vec<(&'static str, Vec<String>)>),
}

#[derive(Debug, Clone)]
pub struct Table {
    /// None for a single value.
    pub size: Vec<usize>,
    pub values: Values,
}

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
        let size = size.to_vec();
        self.tables.insert(path.into(), Table { size, values });
    }

    pub fn say(&mut self, path: &str, name: &str, size: &[usize], values: Values) {
        let size = size.to_vec();
        self.attributes
            .insert((path.into(), name.into()), Table { size, values });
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
                let mut layout = vec![3, 1];
                layout.extend((out.len() as u64).to_le_bytes());
                layout.extend((data.len() as u64).to_le_bytes());
                out.extend(data);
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

fn text(width: usize) -> Vec<u8> {
    [vec![0x13, 1, 0, 0], (width as u32).to_le_bytes().to_vec()].concat()
}

fn kind(values: &Values) -> Vec<u8> {
    match values {
        Values::F32(_) => b"\x11\x20\x1f\0\x04\0\0\0\0\0\x20\0\x17\x08\0\x17\x7f\0\0\0".to_vec(),
        Values::F64(_) => b"\x11\x20\x3f\0\x08\0\0\0\0\0\x40\0\x34\x0b\0\x34\xff\x03\0\0".to_vec(),
        Values::I32(_) => b"\x10\x08\0\0\x04\0\0\0\0\0\x20\0".to_vec(),
        Values::Text(v) => text(width(v)),
        Values::Columns(all) => {
            let size: usize = all.iter().map(|(_, v)| width(v)).sum();
            let mut out = vec![0x36, all.len() as u8, 0, 0];
            out.extend((size as u32).to_le_bytes());
            let mut from = 0;
            for (name, v) in all {
                assert!(size < 256, "one byte says where a column is");
                out.extend(name.bytes().chain([0, from as u8]));
                out.extend(text(width(v)));
                from += width(v);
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
        Values::Text(v) => v.iter().flat_map(|t| filled(t, width(v))).collect(),
        Values::Columns(all) => (0..all.first().map_or(0, |c| c.1.len()))
            .flat_map(|row| all.iter().map(move |(_, v)| (row, v)))
            .flat_map(|(row, v)| filled(&v[row], width(v)))
            .collect(),
    }
}

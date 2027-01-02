//! The rows of a 2D area: its cells and faces, which only count if both files have the same mesh.

use super::job::{Found, Got, Job, Not, from_each, lack};
use super::repeats::{Extra, Ranges};
use super::table::{Held, Holds, Side, Table};
use super::tally::{Seen, Tally, levels};
use super::{
    AREA, Flooded, HIGHEST, Kind, MESH, NAMES, Numbers, Place, Quantity, TIME, WET, WSE, Why,
};
use super::{Frame, Sample, State};
use crate::results::{AREAS, MAX_WSE};
use std::sync::Arc;

/// What the rows of a 2D area need of its mesh, which is the same in both files.
pub(super) struct Mesh<'a> {
    /// The real cells.
    cells: usize,
    /// With the ghost cells of each file.
    all: [usize; 2],
    faces: usize,
    /// The cells beside each face.
    beside: Table<'a>,
    /// Where the faces of each real cell begin when they are listed cell by cell, and at last where
    /// that list ends.
    first: Vec<u32>,
    /// Lowest ground and surface area of the real cells, or why they aren't known. Left out where only
    /// tables are compared.
    ground: Got<Held>,
    ground_single: [bool; 2],
    surface: Got<Held>,
}

impl Mesh<'_> {
    /// How many real cells and faces it has, each with the rows of a whole list in the two files.
    pub(super) fn size(&self) -> [(usize, [usize; 2]); 2] {
        [(self.cells, self.all), (self.faces, [self.faces; 2])]
    }
}

/// What decides where velocities count.
struct Faces {
    /// Where the faces of each cell begin in `of`.
    first: Vec<u32>,
    of: Vec<u32>,
    lowest: Held,
}

/// Which faces are under water in each file, at a few times.
struct Wet {
    faces: usize,
    /// Two beside each other for each face and time, one of each file.
    bits: Vec<u64>,
}

impl Wet {
    fn new(faces: usize, times: usize) -> Self {
        let bits = vec![0; (2 * faces * times).div_ceil(64)];
        Self { faces, bits }
    }

    fn marked(&self, time: usize, face: usize) -> bool {
        let i = 2 * (time * self.faces + face);
        self.bits[i / 64] & (1 << (i % 64)) != 0
    }

    /// Why the velocities of a face aren't compared, if it isn't under water in both files. What
    /// stands on the dry side can be left over from earlier.
    fn against(&self, time: usize, face: usize) -> Option<Seen> {
        let i = 2 * (time * self.faces + face);
        match self.bits[i / 64] >> (i % 64) & 3 {
            0 => Some(Seen::TooShallow),
            3 => None,
            _ => Some(Seen::WetInOne),
        }
    }

    /// Marks the faces of a cell that are under water: the cell is deeper than the wet depth, and
    /// its water surface is more than that above the lowest point of the face.
    fn mark(
        &mut self,
        time: usize,
        cell: usize,
        levels: [f64; 2],
        ground: f64,
        by: &Faces,
        depth: f64,
    ) {
        for (file, level) in levels.into_iter().enumerate() {
            if !level.is_finite() || level - ground <= depth {
                continue;
            }
            for face in &by.of[by.first[cell] as usize..by.first[cell + 1] as usize] {
                let face = *face as usize;
                if level - by.lowest.at(face) > depth {
                    let i = 2 * (time * self.faces + face) + file;
                    self.bits[i / 64] |= 1 << (i % 64);
                }
            }
        }
    }
}

/// The two tables of a row.
type Pair<'a> = [Table<'a>; 2];

fn against_itself(list: &Table, what: &str) -> Not {
    list.bad(&format!("doesn't agree with itself: {what}"))
}

fn other(area: &str, what: String) -> Not {
    format!("2D area {area} has another mesh: {what}.").into()
}

impl<'a> Job<'a> {
    pub(super) fn check_mesh(&self, area: &str) -> Got<()> {
        let issues = self.mesh_issues(area);
        if matches!(issues, Ok([None, None, None])) {
            return Ok(());
        }
        // Check the first mesh on its own only after a failure. A broken mesh costs
        // the whole area, but a broken table costs only the rows that need it.
        let Ok(first) = self.first_only().mesh_issues(area) else {
            return Ok(());
        };
        for (both, own) in issues?.into_iter().zip(first) {
            if let (Some(why), None) = (both, own) {
                return Err(why);
            }
        }
        Ok(())
    }

    fn mesh_issues(&self, area: &str) -> Got<[Option<Not>; 3]> {
        let mesh = self.mesh(area)?;
        let faces = if mesh.faces > 0 {
            self.faces(area, &mesh).err()
        } else {
            None
        };
        Ok([faces, mesh.ground.err(), mesh.surface.err()])
    }

    fn area_repeats(
        &self,
        area: &str,
        first: &Table,
        columns: usize,
        highest: bool,
    ) -> Vec<Option<Extra<'a>>> {
        self.repeats
            .iter()
            .map(|r| {
                let read = || {
                    let all = if first.path.ends_with(WSE) {
                        r.table(
                            1,
                            &format!("{AREAS}/{area}/Cells Face and Orientation Info"),
                            Holds::Whole,
                        )?
                        .rows
                    } else {
                        columns
                    };
                    let table = if highest {
                        r.highest(1, &first.path, &[columns, all])?
                    } else {
                        r.over_time(1, &first.path, &[columns, all])?
                    };
                    if highest {
                        r.check_times(&table, columns)?;
                    }
                    Ok(Extra {
                        table,
                        columns: Vec::new(),
                    })
                };
                r.usable(read())
            })
            .collect()
    }

    /// The mesh of an area, or why the two aren't the same, or why one doesn't agree with itself.
    pub(super) fn mesh(&self, area: &str) -> Got<Mesh<'a>> {
        let mut mesh = self.joined(area, [area; 2])?;
        // Only of the real cells. What stands behind them isn't compared.
        let of_cells = |name: &str, what: &str| {
            let open = || {
                let tables = self.both([area; 2], name, Holds::Decimals, 1)?;
                for (table, all) in tables.iter().zip(mesh.all) {
                    table.fits(table.rows, &[all, mesh.cells], "cells")?;
                }
                Ok(tables)
            };
            let lists = open();
            let single = lists
                .as_ref()
                .map_or([false; 2], |l| l.each_ref().map(|t| t.single));
            self.agreed(lists, mesh.cells, "cell", |i| {
                other(area, format!("the {what} of cell {i} is different"))
            })
            .map(|held| (held, single))
        };
        let (ground, ground_single) = of_cells("Cells Minimum Elevation", "lowest ground")?;
        let (mut surface, _) = of_cells("Cells Surface Area", "surface area")?;
        if let Ok(area_of) = &surface
            && let Some(cell) = (0..mesh.cells).find(|cell| area_of.at(*cell) < 0.0)
        {
            let what = format!("The surface area of cell {cell} of 2D area {area}");
            surface = Err(format!("{what} is negative.").into());
        }
        (mesh.ground, mesh.ground_single, mesh.surface) = (ground, ground_single, surface);
        Ok(mesh)
    }

    /// A table of an area, whose groups in the two files have these names.
    fn both(&self, groups: [&str; 2], name: &str, holds: Holds, columns: usize) -> Got<Pair<'a>> {
        from_each(|file| {
            let table = self.table(file, &format!("{AREAS}/{}/{name}", groups[file]), holds)?;
            table.fits(table.columns, &[columns], "columns")?;
            Ok(table)
        })
    }

    /// The mesh without the numbers of its cells: only how cells, faces and corner points join has to
    /// be the same.
    pub(super) fn joined(&self, area: &str, groups: [&str; 2]) -> Got<Mesh<'a>> {
        let left = NAMES[self.files[0].which];
        let right = self.files[1].short_name();
        let other = |what: String| other(area, what);
        let open = |name: &str, holds, columns| self.both(groups, name, holds, columns);
        let list = open("Cells Face and Orientation Info", Holds::Whole, 2)?;
        let beside = open("Faces Cell Indexes", Holds::Whole, 2)?;
        let all = list.each_ref().map(|t| t.rows);
        // Before anything is read there has to be room for the three lists of numbers, where the
        // faces of a cell are listed, that list with two cells for each face, and a mark for each
        // face that is compared.
        let wide = |name: &str| open(name, Holds::Decimals, 1).map_or(8, |t| t[0].held());
        let cell = wide("Cells Minimum Elevation") + wide("Cells Surface Area") + 4;
        let face = wide("Faces Minimum Elevation") + 9;
        let (n, m) = (all[0].max(all[1]), beside[0].rows.max(beside[1].rows));
        if cell
            .saturating_mul(n)
            .saturating_add(face.saturating_mul(m))
            > MESH
        {
            let what = format!("{n} cells and {m} faces, more than this program compares");
            return Err(format!("2D area {area} has {what}.").into());
        }
        // An error unless both files say the same of each of these. If they name others, of which
        // there are so many, it comes back how often each is named.
        let same = |tables: &Pair, what: &str, differs: &str, others: Option<usize>| {
            let [n, m] = tables.each_ref().map(|t| t.rows);
            if n != m {
                let what = format!("{n} {what}s in the {left} and {m} in the {right}");
                return Err(other(what));
            }
            let name = tables[0].name();
            let mut named = vec![0_u32; others.unwrap_or(0)];
            let both = [&tables[0], &tables[1]];
            self.through(both, Side::First(n), Side::First(2), |tile| {
                let mut found = Ok(());
                tile.each(|row, _, [a, b]| {
                    if found.is_err() {
                    } else if !a.is_finite() || !b.is_finite() {
                        let file = usize::from(a.is_finite());
                        let what = format!("{name} for {what} {row}");
                        found = Err(vec![lack(self.files[file].which, what, Why::Unknown)].into());
                    } else if a != b {
                        found = Err(other(format!("{what} {row} {differs}")));
                    } else if others.is_some() {
                        match named.get_mut(a as usize).filter(|_| a >= 0.0) {
                            Some(count) => *count += 1,
                            None => {
                                let item = if name == "Faces Cell Indexes" {
                                    "cell"
                                } else {
                                    "corner point"
                                };
                                let why = format!("names {item} {a}, which isn't listed");
                                let why = format!("{what} {row} {why}: \"{name}\"");
                                found = Err(format!("In 2D area {area} {why}.").into());
                            }
                        }
                    }
                });
                found
            })?;
            Ok(named)
        };
        // The real cells of each file, and how many faces it lists for each cell.
        let [first, second] = from_each(|file| self.cells(&list[file], groups[file]))?;
        let (cells, faces) = (first.0, beside[0].rows);
        let there = Some(all[0].min(all[1]));
        let named = same(&beside, "face", "lies between other cells", there);
        for (file, (_, listed)) in [&first, &second].into_iter().enumerate() {
            let named = named.iter().flatten().zip(listed).enumerate();
            if let Some((cell, (n, listed))) = { named }.find(|(_, (n, listed))| n > listed) {
                let what = format!("cell {cell} has {listed} faces, and {n} join it");
                return Err(against_itself(&list[file], &what));
            }
        }
        if cells != second.0 {
            let what = format!(
                "{cells} cells in the {left} and {} in the {right}",
                second.0
            );
            return Err(other(what));
        }
        let mut first = vec![0];
        for named in &named?[..cells] {
            first.push(first[first.len() - 1] + named);
        }
        let ends = open("Faces FacePoint Indexes", Holds::Whole, 2)?;
        let corners = open("FacePoints Coordinate", Holds::Decimals, 2)?;
        for (ends, corners) in ends.iter().zip(&corners) {
            ends.fits(ends.rows, &[faces], "faces")?;
            if corners.rows > 2 * faces {
                let what = format!(
                    "{} corner points, but {faces} faces have only {} ends",
                    corners.rows,
                    2 * faces
                );
                return Err(format!("2D area {area} has {what}.").into());
            }
        }
        same(&corners, "corner point", "has a different place", None)?;
        let there = Some(corners[0].rows);
        same(&ends, "face", "lies between other corner points", there)?;
        let [beside, _] = beside;
        Ok(Mesh {
            cells,
            all,
            faces,
            beside,
            first,
            ground: Err("not read".to_owned().into()),
            ground_single: [false; 2],
            surface: Err("not read".to_owned().into()),
        })
    }

    /// How many real cells a file has, and how many faces each cell has with the ghost cells. The
    /// list says for each cell where its faces begin in another list, and how many there are. The
    /// real cells come first. Those after them have one face. If the list doesn't agree with
    /// itself, nobody knows which cells count.
    fn cells(&self, list: &Table, area: &str) -> Got<(usize, Vec<u32>)> {
        // A chunk may hold only one column. Keep each start until its count arrives.
        let mut real = 0;
        let mut next = 0.0;
        let mut faces = vec![0_u32; list.rows];
        self.through([list], Side::First(list.rows), Side::First(2), |tile| {
            let mut found = Ok(());
            tile.each(|cell, column, [number]| {
                if found.is_err() {
                } else if column == 0 {
                    if !(0.0..=u32::MAX as f64).contains(&number) {
                        found = Err(against_itself(
                            list,
                            &format!("cell {cell} has no starting face"),
                        ));
                    } else {
                        faces[cell] = number as u32;
                    }
                } else if f64::from(faces[cell]) != next || number < 1.0 || number.is_nan() {
                    let what =
                        format!("the faces of cell {cell} don't follow those of the one before");
                    found = Err(against_itself(list, &what));
                } else {
                    next += number;
                    if number > 1.0 && cell > real {
                        let what = format!("cell {cell} has several faces, after one that has one");
                        found = Err(against_itself(list, &what));
                    }
                    real += usize::from(number > 1.0);
                    faces[cell] = number as u32;
                }
            });
            found
        })?;
        // Not every program writes the other list.
        let path = format!("{AREAS}/{area}/Cells Face and Orientation Values");
        let values = Table::open(list.file, &path, Holds::Whole)?;
        if let Some(values) = values
            && values.rows as f64 != next
        {
            let what = format!(
                "its cells have {next} faces, and {} are listed",
                values.rows
            );
            return Err(against_itself(list, &what));
        }
        Ok((real, faces))
    }

    /// The first so many numbers of two lists that have to be the same. The outer error is that
    /// they differ, the inner one that they aren't known.
    fn agreed(
        &self,
        lists: Got<Pair>,
        all: usize,
        what: &str,
        differs: impl Fn(usize) -> Not,
    ) -> Got<Got<Held>> {
        let lists = match lists {
            Ok(lists) => lists,
            Err(not) => return Ok(Err(not)),
        };
        let mut held = Held::new(lists[0].single && lists[1].single, all, 0.0);
        let mut lacks = [None; 2];
        let mut other = None;
        let both = [&lists[0], &lists[1]];
        let read = self.through(both, Side::First(all), Side::First(1), |tile| {
            tile.each(|i, _, pair| {
                for (lack, number) in lacks.iter_mut().zip(pair) {
                    if !number.is_finite() {
                        lack.get_or_insert(i);
                    }
                }
                if pair[0] != pair[1] && pair.iter().all(|n| n.is_finite()) {
                    other.get_or_insert(i);
                }
                held.set(i, pair[0]);
            });
            Ok(())
        });
        if let Err(not) = read {
            return Ok(Err(not));
        }
        if let Some(i) = other {
            return Err(differs(i));
        }
        let name = lists[0].name();
        let lacks = lacks.iter().enumerate();
        let lacks = lacks.filter_map(|(file, i)| {
            Some(lack(
                self.files[file].which,
                format!("{name} for {what} {}", (*i)?),
                Why::Unknown,
            ))
        });
        let lacks: Vec<_> = lacks.collect();
        Ok(match lacks.is_empty() {
            true => Ok(held),
            false => Err(lacks.into()),
        })
    }

    /// The faces of each cell, and how low each face reaches.
    fn faces(&self, area: &str, mesh: &Mesh) -> Got<Faces> {
        let name = "Faces Minimum Elevation";
        let tables = from_each(|file| {
            let table = self.table(file, &format!("{AREAS}/{area}/{name}"), Holds::Decimals)?;
            table.fits(table.columns, &[1], "columns")?;
            table.fits(table.rows, &[mesh.faces], "faces")?;
            Ok(table)
        });
        let lowest = self.agreed(tables, mesh.faces, "face", |i| {
            format!("The lowest point of face {i} of 2D area {area} is different.").into()
        })??;
        let mut of = vec![0; mesh.first[mesh.cells] as usize];
        let mut next = mesh.first.clone();
        let (rows, columns) = (Side::First(mesh.faces), Side::First(2));
        self.through([&mesh.beside], rows, columns, |tile| {
            tile.each(|face, _, [cell]| {
                let cell = cell as usize;
                // There is always room, unless somebody writes to the file meanwhile.
                if cell < mesh.cells
                    && let Some(to) = of.get_mut(next[cell] as usize)
                {
                    *to = face as u32;
                    next[cell] += 1;
                }
            });
            Ok(())
        })?;
        next.copy_from_slice(&mesh.first);
        Ok(Faces {
            first: next,
            of,
            lowest,
        })
    }

    /// The rows of a 2D area.
    pub(super) fn area(&mut self, area: &str, mesh: Got<Mesh>) {
        let ([highest, highest_speed, flooded], [level, speed]) = match &mesh {
            Ok(mesh) => self.compared(area, mesh),
            Err(not) => (
                [0; 3].map(|_| Err(not.clone())),
                [0; 2].map(|_| Err(not.clone())),
            ),
        };
        let (cells, faces) = (Kind::Cells(area.into()), Kind::Faces(area.into()));
        for (quantity, kind, got) in [
            (Quantity::HighestWaterSurface, &cells, highest),
            (Quantity::WaterSurface, &cells, level),
            (Quantity::HighestVelocity, &faces, highest_speed),
            (Quantity::Velocity, &faces, speed),
            (Quantity::FloodedCells, &cells, flooded),
        ] {
            self.push(quantity, kind.clone(), got, None);
        }
        let kind = Kind::Area(area.into());
        match mesh {
            Ok(_) => self.volume(kind, &format!("/Volume Accounting 2D/{area}")),
            Err(not) => self.push(Quantity::VolumeError, kind, Err(not), None),
        }
    }

    fn compared(&self, area: &str, mesh: &Mesh) -> ([Got<Found>; 3], [Got<Found>; 2]) {
        let path = |group: &str, name: &str| format!("{group}/{AREA}/{area}/{name}");
        let cells = |file: usize| [mesh.all[file], mesh.cells];
        // First only what the files say of the sizes of these tables. If a table can't be used,
        // what it would need isn't read either.
        let high = |name: &str| path(HIGHEST, name);
        let over_time = |name: &str| path(TIME, name);
        let window = || self.same_window().map(|_| ());
        let times = || self.both_times().map(|_| ());
        let highest =
            window().and_then(|()| from_each(|f| self.highest(f, &high(MAX_WSE), &cells(f))));
        let highest_speed = window().and_then(|()| {
            from_each(|f| self.highest(f, &high("Maximum Face Velocity"), &[mesh.faces]))
        });
        let level =
            times().and_then(|()| from_each(|f| self.over_time(f, &over_time(WSE), &cells(f))));
        let speed = times().and_then(|()| {
            from_each(|f| self.over_time(f, &over_time("Face Velocity"), &[mesh.faces]))
        });
        let faces = match highest_speed.is_ok() || speed.is_ok() {
            true => self.faces(area, mesh),
            false => Err(Not::default()),
        };
        (
            self.area_highest(area, mesh, highest, highest_speed, &faces),
            self.area_over_time(area, mesh, level, speed, &faces),
        )
    }

    /// Highest water surface, highest velocity and flooded cells.
    fn area_highest(
        &self,
        area: &str,
        mesh: &Mesh,
        level: Got<Pair>,
        speed: Got<Pair>,
        faces: &Got<Faces>,
    ) -> [Got<Found>; 3] {
        let ready =
            level.and_then(|level| Ok((level, mesh.ground.as_ref().map_err(Clone::clone)?)));
        let (level, ground) = match ready {
            Ok(ready) => ready,
            Err(not) => return [0; 3].map(|_| Err(not.clone())),
        };
        let mut peak_read = Ok(());
        for table in &level {
            match self.peak_outside(table, mesh.cells) {
                Ok(Some(not)) => return [0; 3].map(|_| Err(not.clone())),
                Ok(None) => {}
                Err(not) => peak_read = Err(not),
            }
        }
        let row = Side::Of(&[[0; 2]]);
        let mut tally = Tally::new(mesh.cells, 1);
        let mut flooded = Flooded::default();
        let mut wet = Wet::new(mesh.faces, 1);
        let mut masks: Vec<_> = self
            .repeats
            .iter()
            .map(|_| Wet::new(mesh.faces, 1))
            .collect();
        let mut levels_span = Ranges::default();
        let mut flood_span = Ranges::default();
        let extra = self.area_repeats(area, &level[0], mesh.cells, true);
        flooded.same_wetness = !extra.is_empty();
        let single = level.each_ref().map(|t| t.single);
        let (tolerance, depth) = (self.set.water_surface, self.set.wet_depth);
        let read = self.through(
            [&level[0], &level[1]],
            row,
            Side::First(mesh.cells),
            |tile| {
                let more = tile.extra(self, &extra, None);
                tile.each(|_, cell, pair| {
                    let low = ground.at(cell);
                    let seen = levels(pair, single, low, mesh.ground_single);
                    let within = seen.state(tolerance) == State::Inside;
                    if !more.is_empty() {
                        let i = tile.offset(0, cell);
                        let ends = levels_span.levels(
                            cell,
                            None,
                            (pair, single),
                            (low, mesh.ground_single),
                            more.iter().map(|v| v[i]),
                            tolerance,
                        );
                        flooded.same_wetness &= pair[0].is_finite()
                            && more.iter().all(|v| {
                                v[i].is_finite() && (v[i] - low > depth) == (pair[0] - low > depth)
                            });
                        if ends.is_some_and(|[a, b]| a - low <= depth && b - low > depth) {
                            flood_span.see(
                                surface(pair[0], low),
                                more.iter().map(|v| surface(v[i], low)),
                                (0, cell),
                                || Some(Place::Number(cell)),
                                |_| [None; 2],
                            );
                        } else if !within
                            && pair.into_iter().all(f64::is_finite)
                            && (pair[0] - low > depth) != (pair[1] - low > depth)
                        {
                            flood_span.outside = true;
                        }
                        if let Ok(faces) = faces {
                            for (mask, v) in masks.iter_mut().zip(&more) {
                                mask.mark(0, cell, [v[i], f64::NAN], low, faces, depth);
                            }
                        }
                    }
                    if let Ok(surface) = &mesh.surface {
                        flooded.see(State::flood(pair, low, depth, within), surface.at(cell));
                    }
                    tally.see(0, cell, seen, tolerance);
                    if let Ok(faces) = faces {
                        wet.mark(0, cell, pair, low, faces, depth);
                    }
                });
                Ok(())
            },
        );
        if let Err(not) = read {
            return [0; 3].map(|_| Err(not.clone()));
        }
        let speed = speed.and_then(|speed| {
            faces.as_ref().map_err(Clone::clone)?;
            from_each::<_, 2>(|i| self.check_times(&speed[i], mesh.faces))?;
            let mut tally = Tally::new(mesh.faces, 1);
            let single = speed.each_ref().map(|t| t.single);
            let speeds = self.area_repeats(area, &speed[0], mesh.faces, true);
            let mut span = Ranges::default();
            self.through(
                [&speed[0], &speed[1]],
                row,
                Side::First(mesh.faces),
                |tile| {
                    let more = tile.extra(self, &speeds, None);
                    tile.each(|_, face, pair| {
                        let why = wet.against(0, face);
                        if !more.is_empty() {
                            let i = tile.offset(0, face);
                            let values = more.iter().zip(&masks).map(|(v, m)| {
                                if m.marked(0, face) {
                                    v[i].abs()
                                } else {
                                    f64::NAN
                                }
                            });
                            span.velocity(
                                face,
                                None,
                                (pair.map(f64::abs), single),
                                (&wet, 0),
                                values,
                                self.set.velocity,
                            );
                        }
                        match why {
                            None => tally.see_sizes(face, pair, single, self.set.velocity),
                            Some(why) => tally.see(0, face, why, 0.0),
                        }
                    });
                    Ok(())
                },
            )?;
            let kind = Kind::Faces(area.into());
            self.peak_times(&mut span, &speed[0], &speeds, false)?;
            self.highest_done(Quantity::HighestVelocity, &kind, tally, &speed)
                .map(|f| span.finish(f))
        });
        let kind = Kind::Cells(area.into());
        let most = tally.most();
        let (mut numbers, beside) = tally.done(
            Quantity::HighestWaterSurface,
            &kind,
            Place::Number,
            [None; 2],
        );
        let checked = peak_read.and_then(|()| {
            self.peak_times(&mut levels_span, &level[0], &extra, false)?;
            if let Some((_, place)) = most
                && let Numbers::Differences(d) = &mut numbers
                && let Some(largest) = &mut d.largest
            {
                largest.times =
                    from_each(|i| self.when(&level[i], place).map(|ms| ms.map(super::Moment)))?;
            }
            Ok(())
        });
        let flooded = mesh.surface.as_ref().map_err(Clone::clone).and_then(|_| {
            self.peak_times(&mut flood_span, &level[0], &extra, true)?;
            Ok(flood_span.finish((Numbers::Flooded(flooded), beside.clone())))
        });
        let level = checked.map(|()| (numbers, beside, levels_span));
        [level, speed, flooded]
    }

    fn peak_times(
        &self,
        span: &mut Ranges,
        first: &Table,
        more: &[Option<Extra>],
        flooded: bool,
    ) -> Got<()> {
        if let Some(s) = &mut span.widest
            && let Some(Place::Number(place)) = s.place
        {
            for (time, run) in s.times.iter_mut().zip(s.runs) {
                if run == 0 {
                    // The count of flooded cells needs only the highest levels.
                    let at = self.when(first, place);
                    *time = if flooded { at.unwrap_or(None) } else { at? }.map(super::Moment);
                } else if let Some(extra) = &more[run - 1] {
                    let repeat = &self.repeats[run - 1];
                    *time = repeat
                        .usable(repeat.when(&extra.table, place))
                        .flatten()
                        .map(super::Moment);
                }
            }
        }
        Ok(())
    }

    /// The numbers of a row of highest values. Only the time of the largest difference is read.
    fn highest_done(
        &self,
        quantity: Quantity,
        kind: &Kind,
        tally: Tally,
        tables: &Pair,
    ) -> Got<(Numbers, Not)> {
        let when = match tally.most() {
            Some((_, place)) => from_each(|file| self.when(&tables[file], place))?,
            None => [None; 2],
        };
        Ok(tally.done(quantity, kind, Place::Number, when))
    }

    /// Water surface and velocity over time. A few times are gone through together, first with
    /// their water surfaces, because these decide which velocities count.
    fn area_over_time(
        &self,
        area: &str,
        mesh: &Mesh,
        level: Got<Pair>,
        speed: Got<Pair>,
        faces: &Got<Faces>,
    ) -> [Got<Found>; 2] {
        let ready = level.and_then(|level| {
            let ground = mesh.ground.as_ref().map_err(Clone::clone)?;
            Ok((self.both_times()?, level, ground))
        });
        let (times, level, ground) = match ready {
            Ok(ready) => ready,
            Err(not) => return [0; 2].map(|_| Err(not.clone())),
        };
        let mut speed = speed.and_then(|speed| {
            faces.as_ref().map_err(Clone::clone)?;
            let tally = Tally::with(mesh.faces, times.ms.len(), self.sizes);
            Ok((speed, tally))
        });
        // As many times as the largest chunks hold, if there is room: a cut chunk is unpacked twice.
        let chunk = [0, 1].map(|f| {
            let speed = speed.as_ref().map_or(1, |(speed, _)| speed[f].high());
            level[f].high().max(speed)
        });
        let levels_more = self.area_repeats(area, &level[0], mesh.cells, false);
        let speeds_more = speed
            .as_ref()
            .map(|(s, _)| self.area_repeats(area, &s[0], mesh.faces, false))
            .unwrap_or_default();
        let mut levels_span = Ranges::default();
        let mut speeds_span = Ranges::default();
        let most = (WET * 4 / mesh.faces.max(1) / (1 + self.repeats.len()))
            .min(chunk[0].max(chunk[1]).max(32));
        let bands = Side::Of(&times.rows).pieces(chunk, most);
        let mut tally = Tally::with(mesh.cells, times.ms.len(), self.sizes);
        let single = level.each_ref().map(|t| t.single);
        let depth = self.set.wet_depth;
        loop {
            for band in &bands {
                let rows = Side::Of(&times.rows[band.clone()]);
                let mut wet = Wet::new(mesh.faces, band.len());
                let mut masks: Vec<_> = self
                    .repeats
                    .iter()
                    .map(|_| Wet::new(mesh.faces, band.len()))
                    .collect();
                let level = [&level[0], &level[1]];
                let read = self.through(level, rows, Side::First(mesh.cells), |tile| {
                    let more = tile.extra(self, &levels_more, Some(&times.ms[band.clone()]));
                    tile.each(|row, cell, pair| {
                        let low = ground.at(cell);
                        if !more.is_empty() {
                            let i = tile.offset(row, cell);
                            levels_span.levels(
                                cell,
                                Some(times.ms[band.start + row]),
                                (pair, single),
                                (low, mesh.ground_single),
                                more.iter().map(|v| v[i]),
                                self.set.water_surface,
                            );
                            if let Ok(faces) = faces {
                                for (mask, v) in masks.iter_mut().zip(&more) {
                                    mask.mark(row, cell, [v[i], f64::NAN], low, faces, depth);
                                }
                            }
                        }
                        let seen = levels(pair, single, low, mesh.ground_single);
                        tally.see(band.start + row, cell, seen, self.set.water_surface);
                        if let Ok(faces) = faces {
                            wet.mark(row, cell, pair, low, faces, depth);
                        }
                    });
                    self.told(tile.numbers());
                    Ok(())
                });
                if let Err(not) = read {
                    return [0; 2].map(|_| Err(not.clone()));
                }
                let Ok((tables, tally)) = &mut speed else {
                    continue;
                };
                let single = tables.each_ref().map(|t| t.single);
                let both = [&tables[0], &tables[1]];
                let read = self.through(both, rows, Side::First(mesh.faces), |tile| {
                    let more = tile.extra(self, &speeds_more, Some(&times.ms[band.clone()]));
                    tile.each(|row, face, pair| {
                        if !more.is_empty() {
                            let i = tile.offset(row, face);
                            let values = more
                                .iter()
                                .zip(&masks)
                                .map(|(v, m)| if m.marked(row, face) { v[i] } else { f64::NAN });
                            speeds_span.velocity(
                                face,
                                Some(times.ms[band.start + row]),
                                (pair, single),
                                (&wet, row),
                                values,
                                self.set.velocity,
                            );
                        }
                        let why = wet.against(row, face);
                        let seen = why.unwrap_or(Seen::Values(pair, single));
                        tally.see(band.start + row, face, seen, self.set.velocity);
                    });
                    self.told(tile.numbers());
                    Ok(())
                });
                if let Err(not) = read {
                    speed = Err(not);
                }
            }
            let more = tally.more();
            let more = speed.as_mut().is_ok_and(|(_, tally)| tally.more()) || more;
            if !more {
                break;
            }
        }
        let done = |tally: Tally, quantity: Quantity, kind: Kind| {
            let when = tally.most().map(|(time, _)| times.ms[time]);
            tally.done(quantity, &kind, Place::Number, [when; 2])
        };
        let level = done(tally, Quantity::WaterSurface, Kind::Cells(area.into()));
        let speed =
            speed.map(|(_, tally)| done(tally, Quantity::Velocity, Kind::Faces(area.into())));
        [
            Ok(levels_span.finish(level)),
            speed.map(|s| speeds_span.finish(s)),
        ]
    }
}

impl Flooded {
    /// Counts a cell with these highest water surfaces, wet or not in each file.
    fn see(&mut self, state: State, area: f64) {
        let cells = match state {
            State::MissingBoth => return self.missing_in_both += 1,
            State::MissingFirst => return self.missing[0] += 1,
            State::MissingSecond => return self.missing[1] += 1,
            State::DryInBoth => return self.in_neither += 1,
            State::WetInBoth => &mut self.in_both,
            State::OnlyFirst { within } | State::OnlySecond { within } => {
                self.within += u64::from(within);
                &mut self.in_one[usize::from(matches!(state, State::OnlySecond { .. }))]
            }
            _ => unreachable!("only wetness and missing numbers count here"),
        };
        cells.number += 1;
        cells.area += area;
    }
}

fn surface(value: f64, low: f64) -> f64 {
    if value.is_finite() {
        value.max(low)
    } else {
        value
    }
}

impl Ranges {
    fn levels(
        &mut self,
        cell: usize,
        time: Option<i64>,
        (pair, single): ([f64; 2], [bool; 2]),
        (low, digits): (f64, [bool; 2]),
        more: impl Iterator<Item = f64>,
        tolerance: f64,
    ) -> Option<[f64; 2]> {
        let ends = self.see(
            surface(pair[0], low),
            more.map(|v| surface(v, low)),
            (time.unwrap_or_default(), cell),
            || Some(Place::Number(cell)),
            |_| [time; 2],
        );
        if let Seen::Values(values, digits) = levels(pair, single, low, digits) {
            self.check(ends, values, digits, tolerance);
        }
        ends
    }

    fn velocity(
        &mut self,
        face: usize,
        time: Option<i64>,
        (pair, single): ([f64; 2], [bool; 2]),
        (wet, row): (&Wet, usize),
        more: impl Iterator<Item = f64>,
        tolerance: f64,
    ) {
        let first = if wet.marked(row, face) {
            pair[0]
        } else {
            f64::NAN
        };
        let ends = self.see(
            first,
            more,
            (time.unwrap_or_default(), face),
            || Some(Place::Number(face)),
            |_| [time; 2],
        );
        if wet.against(row, face).is_none() {
            self.check(ends, pair, single, tolerance);
        }
    }
}

#[test]
fn tied_repeat_distances_use_earliest_time_then_first_place_in_any_order() {
    let mut span = Ranges::default();
    for (time, cell) in [(8, 1), (2, 9), (2, 3), (8, 0)] {
        span.levels(
            cell,
            Some(time),
            ([1., 1.], [false; 2]),
            (0., [false; 2]),
            std::iter::once(2.),
            0.,
        );
    }
    let widest = span.widest.unwrap();
    assert_eq!(widest.place, Some(Place::Number(3)));
    assert_eq!(widest.times, [Some(super::Moment(2)); 2]);
}

/// Only the geometry needed while stepping through one area.
pub(super) struct MapArea {
    area: String,
    cells: usize,
    all: [usize; 2],
    ground: Held,
    single: [bool; 2],
    faces: usize,
    by: Option<Faces>,
}

impl Job<'_> {
    pub(super) fn area_frame(
        &mut self,
        cache: &mut Option<Arc<MapArea>>,
        area: &str,
        q: Quantity,
        over: bool,
        rows: [usize; 2],
        out: &mut Frame,
    ) -> Got<()> {
        let speed = matches!(q, Quantity::Velocity | Quantity::HighestVelocity);
        if cache
            .as_ref()
            .is_none_or(|m| m.area != area || speed && m.by.is_none())
        {
            *cache = None;
            let mesh = self.mesh(area)?;
            let by = if speed {
                Some(self.faces(area, &mesh)?)
            } else {
                None
            };
            *cache = Some(Arc::new(MapArea {
                area: area.into(),
                cells: mesh.cells,
                all: mesh.all,
                ground: mesh.ground?,
                single: mesh.ground_single,
                faces: mesh.faces,
                by,
            }));
        }
        let m = cache.as_ref().unwrap();
        let group = format!("{AREA}/{area}");
        let name = if over { WSE } else { MAX_WSE };
        let cols = m.all.map(|n| [n, m.cells]);
        let levels_in = self.frame_tables(&group, name, over, [&cols[0], &cols[1]])?;
        let single = levels_in.each_ref().map(|t| t.single);
        let rows = Side::Of(&[rows]);
        let faces = if speed { m.faces } else { 0 };
        self.total = m.cells + faces;
        out.samples.reserve(if speed { faces } else { m.cells });
        let mut wet = Wet::new(faces, 1);
        let depth = self.set.wet_depth;
        self.through(levels_in.each_ref(), rows, Side::First(m.cells), |tile| {
            tile.each(|_, cell, pair| {
                let low = m.ground.at(cell);
                if speed {
                    wet.mark(0, cell, pair, low, m.by.as_ref().unwrap(), depth);
                    return;
                }
                let seen = levels(pair, single, low, m.single);
                let mut state = seen.state(out.tolerance);
                if q == Quantity::FloodedCells {
                    state = State::flood(pair, low, depth, state == State::Inside);
                }
                let values = match seen {
                    Seen::Values(v, _) => v,
                    _ => pair,
                };
                out.samples
                    .push(Sample::new(Place::Number(cell), values, seen, state));
            });
            self.told(tile.numbers());
            Ok(())
        })?;
        if speed {
            let name = if over {
                "Face Velocity"
            } else {
                "Maximum Face Velocity"
            };
            let tables = self.frame_tables(&group, name, over, [&[faces]; 2])?;
            let single = tables.each_ref().map(|t| t.single);
            self.through(tables.each_ref(), rows, Side::First(faces), |tile| {
                tile.each(|_, face, pair| {
                    let place = Place::Number(face);
                    let sample = match wet.against(0, face) {
                        Some(why) => Sample::new(place, pair, why, why.state(out.tolerance)),
                        None => Sample::number(place, pair, single, q, out.tolerance),
                    };
                    out.samples.push(sample);
                });
                self.told(tile.numbers());
                Ok(())
            })?;
        }
        Ok(())
    }
}

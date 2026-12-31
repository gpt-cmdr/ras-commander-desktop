//! The rows of a 2D area: its cells and faces, which only count if both files have the same mesh.

use super::job::{Got, Job, Not, from_each, lack};
use super::read::bad;
use super::table::{Held, Holds, Side, Table};
use super::tally::{Seen, Tally, inside, levels};
use super::{AREA, Flooded, HIGHEST, Kind, MESH, Numbers, Place, Quantity, TIME, WET, WSE, Why};
use crate::results::{AREAS, MAX_WSE};

/// What the rows of a 2D area need of its mesh, which is the same in both files.
pub(super) struct Mesh<'a> {
    /// The real cells.
    cells: usize,
    /// With the ghost cells of each file.
    all: [usize; 2],
    faces: usize,
    /// The cells beside each face.
    beside: Table<'a>,
    /// Lowest ground and surface area of the real cells, or why they aren't known.
    ground: Got<Held>,
    surface: Got<Held>,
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

impl<'a> Job<'a> {
    /// The mesh of an area, or why the two aren't the same.
    pub(super) fn mesh(&self, area: &str) -> Got<Mesh<'a>> {
        let other = |what: String| Not::from(format!("2D area {area} has another mesh: {what}."));
        let open = |name: &str, holds: Holds| {
            from_each(|file| self.table(file, &format!("{AREAS}/{area}/{name}"), holds))
        };
        let [first, second] = from_each(|file| self.cells(file, area))?;
        if first.0 != second.0 {
            let (n, m) = (first.0, second.0);
            let what = format!("{n} cells in the first result and {m} in the second");
            return Err(other(what));
        }
        let (cells, all) = (first.0, [first.1, second.1]);
        let same = |name: &str, holds: Holds, what: &str, differs: &str| {
            let tables: Pair = open(name, holds)?;
            for table in &tables {
                table.fits(table.columns, &[2], "columns")?;
            }
            let [n, m] = [tables[0].rows, tables[1].rows];
            if n != m {
                let what = format!("{n} {what}s in the first result and {m} in the second");
                return Err(other(what));
            }
            self.through(
                [&tables[0], &tables[1]],
                Side::First(n),
                Side::First(2),
                |tile| {
                    let mut found = Ok(());
                    tile.each(|row, _, pair| {
                        if found.is_ok() && !pair[0].is_finite() | !pair[1].is_finite() {
                            let file = usize::from(pair[0].is_finite());
                            let what = format!("{name} for {what} {row}");
                            found = Err(vec![lack(file, what, Why::Unknown)].into());
                        } else if found.is_ok() && pair[0] != pair[1] {
                            found = Err(other(format!("{what} {row} {differs}")));
                        }
                    });
                    found
                },
            )?;
            Ok::<_, Not>(tables)
        };
        same(
            "FacePoints Coordinate",
            Holds::Decimals,
            "corner point",
            "has a different place",
        )?;
        let [beside, _] = same(
            "Faces Cell Indexes",
            Holds::Whole,
            "face",
            "lies between other cells",
        )?;
        let ends = same(
            "Faces FacePoint Indexes",
            Holds::Whole,
            "face",
            "lies between other corner points",
        )?;
        ends[0].fits(ends[0].rows, &[beside.rows], "faces")?;
        // Only of the real cells. What stands behind them isn't compared.
        let of_cells = |name: &str, what: &str| {
            let open = || {
                let tables: Pair = open(name, Holds::Decimals)?;
                for (table, all) in tables.iter().zip(all) {
                    table.fits(table.columns, &[1], "columns")?;
                    table.fits(table.rows, &[all, cells], "cells")?;
                }
                Ok(tables)
            };
            self.agreed(open(), cells, "cell", |i| {
                other(format!("the {what} of cell {i} is different"))
            })
        };
        let faces = beside.rows;
        // The three lists of numbers, where the faces of a cell are listed, that list with two
        // cells for each face, and a mark for each face that is compared.
        let wide = |name: &str| open(name, Holds::Decimals).map_or(8, |t| t[0].held());
        let cell = wide("Cells Minimum Elevation") + wide("Cells Surface Area") + 4;
        let face = wide("Faces Minimum Elevation") + 9;
        let bytes = cell.saturating_mul(cells);
        if bytes.saturating_add(face.saturating_mul(faces)) > MESH {
            let why = format!("2D area {area} has {cells} cells, more than this program compares.");
            return Err(why.into());
        }
        Ok(Mesh {
            cells,
            all,
            faces,
            beside,
            ground: of_cells("Cells Minimum Elevation", "lowest ground")?,
            surface: of_cells("Cells Surface Area", "surface area")?,
        })
    }

    /// How many real cells an area has, and how many with the ghost cells. The list says for each
    /// cell where its faces begin in another list, and how many there are. The real cells come
    /// first. Those after them have one face. If the list doesn't agree with itself, nobody knows
    /// which cells count.
    fn cells(&self, file: usize, area: &str) -> Got<(usize, usize)> {
        let path = |name: &str| format!("{AREAS}/{area}/Cells Face and Orientation {name}");
        let list = self.table(file, &path("Info"), Holds::Whole)?;
        list.fits(list.columns, &[2], "columns")?;
        let wrong = |what: String| {
            let why = format!("doesn't agree with itself: {what}");
            bad(&self.files[file], list.name(), &why)
        };
        let (mut real, mut next, mut begins) = (0, 0.0, 0.0);
        self.through([&list], Side::First(list.rows), Side::First(2), |tile| {
            let mut found = Ok(());
            tile.each(|cell, column, [number]| {
                if found.is_err() {
                } else if column == 0 {
                    begins = number;
                } else if begins != next || number < 1.0 || number.is_nan() {
                    let what = "the faces of cell {cell} don't follow those of the one before";
                    found = Err(wrong(what.replace("{cell}", &cell.to_string())));
                } else {
                    next += number;
                    if number > 1.0 && cell > real {
                        let what = format!("cell {cell} has several faces, after one that has one");
                        found = Err(wrong(what));
                    }
                    real += usize::from(number > 1.0);
                }
            });
            found
        })?;
        // Not every program writes the other list.
        let faces = Table::open(&self.files[file], &path("Values"), Holds::Whole)?;
        if let Some(faces) = faces
            && faces.rows as f64 != next
        {
            let what = format!("its cells have {next} faces, and {} are listed", faces.rows);
            return Err(wrong(what));
        }
        Ok((real, list.rows))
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
                file,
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
        // Counts first how many faces each cell has, and so where they begin.
        let mut first = vec![0_u32; mesh.cells + 1];
        let each = |see: &mut dyn FnMut(usize, usize)| {
            let (rows, columns) = (Side::First(mesh.faces), Side::First(2));
            self.through([&mesh.beside], rows, columns, |tile| {
                let mut found = Ok(());
                tile.each(|face, _, [cell]| {
                    if cell < 0.0 || cell >= mesh.all[0].min(mesh.all[1]) as f64 {
                        let what = format!("face {face} lies beside a cell that isn't there");
                        found = Err(format!("In 2D area {area}, {what}.").into());
                    } else if (cell as usize) < mesh.cells {
                        see(face, cell as usize);
                    }
                });
                found
            })
        };
        each(&mut |_, cell| first[cell + 1] += 1)?;
        for cell in 0..mesh.cells {
            first[cell + 1] += first[cell];
        }
        let mut of = vec![0; first[mesh.cells] as usize];
        let mut next = first.clone();
        each(&mut |face, cell| {
            of[next[cell] as usize] = face as u32;
            next[cell] += 1;
        })?;
        Ok(Faces { first, of, lowest })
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

    fn compared(&self, area: &str, mesh: &Mesh) -> ([Got<Numbers>; 3], [Got<Numbers>; 2]) {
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
            self.area_highest(mesh, highest, highest_speed, &faces),
            self.area_over_time(mesh, level, speed, &faces),
        )
    }

    /// Highest water surface, highest velocity and flooded cells.
    fn area_highest(
        &self,
        mesh: &Mesh,
        level: Got<Pair>,
        speed: Got<Pair>,
        faces: &Got<Faces>,
    ) -> [Got<Numbers>; 3] {
        let ready =
            level.and_then(|level| Ok((level, mesh.ground.as_ref().map_err(Clone::clone)?)));
        let (level, ground) = match ready {
            Ok(ready) => ready,
            Err(not) => return [0; 3].map(|_| Err(not.clone())),
        };
        let row = Side::Of(&[[0; 2]]);
        let mut tally = Tally::new(mesh.cells, 1);
        let mut flooded = Flooded::default();
        let mut wet = Wet::new(mesh.faces, 1);
        let single = level.each_ref().map(|t| t.single);
        let (tolerance, depth) = (self.set.water_surface, self.set.wet_depth);
        let read = self.through(
            [&level[0], &level[1]],
            row,
            Side::First(mesh.cells),
            |tile| {
                tile.each(|_, cell, pair| {
                    let low = ground.at(cell);
                    let seen = levels(pair, single, low, ground.is_single());
                    if let Ok(surface) = &mesh.surface {
                        let within = match seen {
                            Seen::Values(both, single) => inside(both, single, tolerance),
                            _ => false,
                        };
                        flooded.see(
                            pair,
                            pair.map(|l| l - low > depth),
                            within,
                            surface.at(cell),
                        );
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
            let mut tally = Tally::new(mesh.faces, 1);
            let single = speed.each_ref().map(|t| t.single);
            self.through(
                [&speed[0], &speed[1]],
                row,
                Side::First(mesh.faces),
                |tile| {
                    tile.each(|_, face, pair| match wet.against(0, face) {
                        None => tally.see_sizes(face, pair, single, self.set.velocity),
                        Some(why) => tally.see(0, face, why, 0.0),
                    });
                    Ok(())
                },
            )?;
            self.highest_done(tally, &speed)
        });
        let flooded = mesh.surface.as_ref().map(|_| Numbers::Flooded(flooded));
        [
            self.highest_done(tally, &level),
            speed,
            flooded.map_err(Clone::clone),
        ]
    }

    /// The numbers of a row of highest values. Only the time of the largest difference is read.
    fn highest_done(&self, tally: Tally, tables: &Pair) -> Got<Numbers> {
        let when = match tally.most() {
            Some((_, place)) => from_each(|file| self.when(&tables[file], place))?,
            None => [None; 2],
        };
        Ok(tally.done(Place::Number, when))
    }

    /// Water surface and velocity over time. A few times are gone through together, first with
    /// their water surfaces, because these decide which velocities count.
    fn area_over_time(
        &self,
        mesh: &Mesh,
        level: Got<Pair>,
        speed: Got<Pair>,
        faces: &Got<Faces>,
    ) -> [Got<Numbers>; 2] {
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
        let most = (WET * 4 / mesh.faces.max(1)).min(chunk[0].max(chunk[1]).max(32));
        let bands = Side::Of(&times.rows).pieces(chunk, most);
        let mut tally = Tally::with(mesh.cells, times.ms.len(), self.sizes);
        let single = level.each_ref().map(|t| t.single);
        let depth = self.set.wet_depth;
        loop {
            for band in &bands {
                let rows = Side::Of(&times.rows[band.clone()]);
                let mut wet = Wet::new(mesh.faces, band.len());
                let level = [&level[0], &level[1]];
                let read = self.through(level, rows, Side::First(mesh.cells), |tile| {
                    tile.each(|row, cell, pair| {
                        let low = ground.at(cell);
                        let seen = levels(pair, single, low, ground.is_single());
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
                    tile.each(|row, face, pair| {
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
        let done = |tally: Tally| {
            let when = tally.most().map(|(time, _)| times.ms[time]);
            tally.done(Place::Number, [when; 2])
        };
        [Ok(done(tally)), speed.map(|(_, tally)| done(tally))]
    }
}

impl Flooded {
    /// Counts a cell with these highest water surfaces, wet or not in each file.
    fn see(&mut self, levels: [f64; 2], wet: [bool; 2], within: bool, area: f64) {
        let cells = match (levels.map(f64::is_finite), wet) {
            ([false, false], _) => return self.missing_in_both += 1,
            ([true, true], [false, false]) => return self.in_neither += 1,
            ([true, true], [true, true]) => &mut self.in_both,
            ([true, true], [first, _]) => {
                self.within += u64::from(within);
                &mut self.in_one[usize::from(!first)]
            }
            ([first, _], _) => return self.missing[usize::from(first)] += 1,
        };
        cells.number += 1;
        cells.area += area;
    }
}

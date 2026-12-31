//! The rows of a 2D area: its cells and faces, which only count if both files have the same mesh.

use super::job::{Got, Job, Not, fits, from_both, lack};
use super::read::{there, unreadable};
use super::tally::{Seen, Tally, levels};
use super::{AREA, Flooded, HIGHEST, Kind, Numbers, Place, Quantity, TIME, WSE, Why};
use crate::VALUE_BYTES;
use crate::results::{AREAS, MAX_WSE, floats, real_cells};
use ras_commander_fast_hdf::hdf::NumericValues;

/// What the rows of a 2D area need of its mesh, which is the same in both files.
pub(super) struct Mesh {
    /// Lowest ground and surface area of the real cells.
    ground: Vec<f64>,
    surface: Vec<f64>,
    /// Real cells and ghost cells.
    cells: usize,
    /// The cells beside each face.
    beside: Vec<[i32; 2]>,
}

impl Mesh {
    /// A face counts if at least one real cell beside it is wet in both results.
    fn speeds(&self, face: usize, wet: &[bool], speeds: [f64; 2]) -> Seen {
        let mut beside = self.beside[face].iter();
        match beside.any(|c| usize::try_from(*c).is_ok_and(|c| wet.get(c) == Some(&true))) {
            true => Seen::Values(speeds),
            false => Seen::TooShallow,
        }
    }
}

/// The first one that isn't the same in both, also where one of the two ends.
fn first_other<T, K: PartialEq>(a: &[T], b: &[T], key: impl Fn(&T) -> K) -> Option<usize> {
    let other = a.iter().zip(b).position(|(a, b)| key(a) != key(b));
    other.or((a.len() != b.len()).then(|| a.len().min(b.len())))
}

impl Job<'_> {
    /// The mesh of an area, or why the two aren't the same.
    pub(super) fn mesh(&self, area: &str) -> Got<Mesh> {
        let other = |what: String| Not::from(format!("2D area {area} has another mesh: {what}."));
        let [n, m] = from_both(|file| {
            self.go_on()?;
            Ok(real_cells(&self.files[file].s, area).map_err(|e| unreadable(file, &e))?)
        })?;
        if n != m {
            let what = format!("{n} cells in the first result and {m} in the second");
            return Err(other(what));
        }
        let read = |name: &str| {
            from_both(|file| {
                self.go_on()?;
                let path = format!("{AREAS}/{area}/{name}");
                let table = self.files[file]
                    .s
                    .read_numeric_bounded(&path, None, VALUE_BYTES);
                let table = there(table).map_err(|e| unreadable(file, &e))?;
                Ok(table.ok_or_else(|| vec![lack(file, name, Why::Unknown)])?)
            })
        };
        let decimals = |name: &str| {
            let tables = read(name)?;
            from_both(|file| Ok(floats(&tables[file]).map_err(|e| unreadable(file, &e))?))
        };
        let pairs = |name: &str| {
            let tables = read(name)?;
            from_both(|file| match &tables[file].values {
                NumericValues::I32(v) => Ok(v.as_chunks::<2>().0.to_vec()),
                _ => Err(unreadable(file, &format!("\"{name}\" holds no whole numbers")).into()),
            })
        };
        // Only the real cells. What stands behind them isn't compared.
        let of_cells = |name: &str, what: &str| {
            let [mut a, mut b] = decimals(name)?;
            let all = a.len();
            for (file, table) in [&mut a, &mut b].into_iter().enumerate() {
                if table.len() < n {
                    fits(file, name, table.len(), &[n], "cells")?;
                }
                table.truncate(n);
            }
            match first_other(&a, &b, |x| x.to_bits()) {
                Some(i) => Err(other(format!("the {what} of cell {i} is another one"))),
                None => Ok((a, all)),
            }
        };

        let [a, b] = decimals("FacePoints Coordinate")?;
        if let Some(i) = first_other(a.as_chunks::<2>().0, b.as_chunks().0, |p| {
            p.map(f64::to_bits)
        }) {
            return Err(other(format!("corner point {i} is elsewhere")));
        }
        let [beside, b] = pairs("Faces Cell Indexes")?;
        if let Some(i) = first_other(&beside, &b, |c| *c) {
            return Err(other(format!("face {i} lies between other cells")));
        }
        let [a, b] = pairs("Faces FacePoint Indexes")?;
        if let Some(i) = first_other(&a, &b, |p| *p) {
            return Err(other(format!("face {i} lies between other corner points")));
        }
        let (ground, cells) = of_cells("Cells Minimum Elevation", "lowest ground")?;
        let (surface, _) = of_cells("Cells Surface Area", "surface area")?;
        Ok(Mesh {
            ground,
            surface,
            cells,
            beside,
        })
    }

    /// The rows of a 2D area.
    pub(super) fn area(&mut self, area: &str, mesh: Got<Mesh>) {
        let volume = match &mesh {
            Ok(_) => self.volume(&format!("/Volume Accounting 2D/{area}")),
            Err(not) => Err(not.clone()),
        };
        let ([highest, highest_speed, flooded], [level, speed]) = match &mesh {
            Ok(mesh) => (
                self.area_highest(area, mesh),
                self.area_over_time(area, mesh),
            ),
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
            (Quantity::VolumeError, &Kind::Area(area.into()), volume),
        ] {
            self.push(quantity, kind.clone(), got, None);
        }
    }

    fn is_wet(&self, level: f64, ground: f64) -> bool {
        level.is_finite() && level - ground > self.set.wet_depth
    }

    /// Highest water surface, highest velocity and flooded cells.
    fn area_highest(&self, area: &str, mesh: &Mesh) -> [Got<Numbers>; 3] {
        let highest = |name: &str, columns: &[usize], places: usize| {
            let same: Vec<_> = (0..places).map(|i| [i; 2]).collect();
            self.highest(
                &format!("{HIGHEST}/{AREA}/{area}/{name}"),
                [columns; 2],
                &same,
            )
        };
        let (n, faces) = (mesh.ground.len(), mesh.beside.len());
        let water = match highest(MAX_WSE, &[mesh.cells, n], n) {
            Ok(water) => water,
            Err(not) => return [0; 3].map(|_| Err(not.clone())),
        };
        let mut level = Tally::new(n, 1);
        let mut flooded = Flooded::default();
        let mut wet = Vec::with_capacity(n);
        for (i, (pair, ground)) in water.values.iter().zip(&mesh.ground).enumerate() {
            let tolerance = self.set.water_surface;
            level.see(i, levels(*pair, *ground), water.ms[i], tolerance);
            let is_wet = pair.map(|l| self.is_wet(l, *ground));
            wet.push(is_wet == [true; 2]);
            let cells = match (pair.map(f64::is_finite), is_wet) {
                ([false, false], _) => {
                    flooded.missing_in_both += 1;
                    continue;
                }
                ([true, true], [false, false]) => {
                    flooded.in_neither += 1;
                    continue;
                }
                ([true, true], [true, true]) => &mut flooded.in_both,
                ([true, true], [first, _]) => {
                    let [a, b] = pair.map(|l| l.max(*ground));
                    flooded.within += u64::from((b - a).abs() <= tolerance);
                    &mut flooded.in_one[usize::from(!first)]
                }
                ([first, _], _) => {
                    flooded.missing[usize::from(first)] += 1;
                    continue;
                }
            };
            cells.number += 1;
            cells.area += mesh.surface[i];
        }
        let speed = highest("Maximum Face Velocity", &[faces], faces).map(|speeds| {
            let mut tally = Tally::new(faces, 1);
            for (face, pair) in speeds.values.iter().enumerate() {
                let seen = mesh.speeds(face, &wet, *pair);
                tally.see(face, seen, speeds.ms[face], self.set.velocity);
            }
            tally.done(Place::Number)
        });
        [
            Ok(level.done(Place::Number)),
            speed,
            Ok(Numbers::Flooded(flooded)),
        ]
    }

    /// Water surface and velocity over time. They are read together, because the water surface at a
    /// time decides which velocities count then.
    fn area_over_time(&self, area: &str, mesh: &Mesh) -> [Got<Numbers>; 2] {
        let (n, faces) = (mesh.ground.len(), mesh.beside.len());
        let read = |name: &str, columns: &[usize]| {
            self.over_time(&format!("{TIME}/{AREA}/{area}/{name}"), [columns; 2])
        };
        let water = self.both_times();
        let water = water.and_then(|times| Ok((times, read(WSE, &[mesh.cells, n])?)));
        let (times, mut tables) = match water {
            Ok(water) => water,
            Err(not) => return [0; 2].map(|_| Err(not.clone())),
        };
        let speeds = read("Face Velocity", &[faces]);
        let speeds = speeds.map(|speeds| tables.extend(speeds));
        let mut level = Tally::new(n, times.len());
        let mut speed = Tally::new(faces, times.len());
        let mut wet = vec![false; n];
        for time in times {
            if let Err(not) = self.read_rows(&mut tables, time.rows) {
                return [0; 2].map(|_| Err(not.clone()));
            }
            let ms = [Some(time.ms); 2];
            let lines = tables.iter().enumerate();
            let lines: Vec<_> = lines.map(|(i, t)| t.line(time.rows[i % 2])).collect();
            for (i, ground) in mesh.ground.iter().enumerate() {
                let pair = [lines[0].at(i), lines[1].at(i)];
                level.see(i, levels(pair, *ground), ms, self.set.water_surface);
                wet[i] = pair.iter().all(|l| self.is_wet(*l, *ground));
            }
            if let [_, _, first, second] = lines[..] {
                for face in 0..faces {
                    let seen = mesh.speeds(face, &wet, [first.at(face), second.at(face)]);
                    speed.see(face, seen, ms, self.set.velocity);
                }
            }
            self.told(tables.iter().step_by(2).map(|t| t.columns).sum());
        }
        let speed = speeds.map(|()| speed.done(Place::Number));
        [Ok(level.done(Place::Number)), speed]
    }
}

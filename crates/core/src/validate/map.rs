//! One row of a finished comparison, place by place.
mod storage;

use super::area::MapArea;
use super::job::{Got, Job, Not, from_each, stopped};
use super::places::Places;
use super::table::{Holds, Side, Table};
use super::tally::Seen;
use super::{
    Check, Comparison, File, HIGHEST, Kind, Moment, Numbers, Place, Quantity, Refused, Row, TIME,
    Tolerance, WSE, Word,
};
use crate::results::{AREAS, MAX_WSE};
use std::sync::{Arc, atomic::AtomicBool};

/// How the table counted a place, with the water surface test for cells flooded in one result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Inside,
    Higher,
    Lower,
    WetInBoth,
    OnlyFirst {
        within: bool,
    },
    OnlySecond {
        within: bool,
    },
    DryInBoth,
    MissingFirst,
    MissingSecond,
    MissingBoth,
    /// Face too shallow in both results.
    TooShallow,
    /// Face too shallow or without water surface in one result.
    WetInOne,
}

impl State {
    pub(super) fn missing(pair: [f64; 2]) -> Option<Self> {
        match pair.map(f64::is_finite) {
            [true, true] => None,
            [false, false] => Some(Self::MissingBoth),
            [false, true] => Some(Self::MissingFirst),
            [true, false] => Some(Self::MissingSecond),
        }
    }

    pub(super) fn flood(pair: [f64; 2], low: f64, depth: f64, within: bool) -> Self {
        Self::missing(pair).unwrap_or_else(|| match pair.map(|l| l - low > depth) {
            [true, true] => Self::WetInBoth,
            [true, false] => Self::OnlyFirst { within },
            [false, true] => Self::OnlySecond { within },
            [false, false] => Self::DryInBoth,
        })
    }
}

/// The two values with signs, and the difference only where the row compares them.
#[derive(Debug)]
pub struct Sample {
    pub place: Place,
    pub values: [Option<f64>; 2],
    pub difference: Option<f64>,
    pub state: State,
}

impl Sample {
    pub(super) fn new(place: Place, raw: [f64; 2], seen: Seen, state: State) -> Self {
        let difference = match (seen, state) {
            (Seen::Values(v, _), State::Inside | State::Higher | State::Lower) => Some(v[1] - v[0]),
            _ => None,
        };
        Self {
            place,
            values: raw.map(|v| v.is_finite().then_some(v)),
            difference,
            state,
        }
    }

    pub(super) fn number(
        place: Place,
        pair: [f64; 2],
        single: [bool; 2],
        q: Quantity,
        tolerance: f64,
    ) -> Self {
        let seen = if q == Quantity::HighestVelocity {
            Seen::sizes(pair, single)
        } else {
            Seen::Values(pair, single)
        };
        Self::new(place, pair, seen, seen.state(tolerance))
    }
}

/// One time or the highest values, in table order with flooded cells showing water levels.
#[derive(Debug)]
pub struct Frame {
    pub samples: Vec<Sample>,
    pub unit: &'static str,
    pub tolerance: f64,
    pub wet_depth: Option<f64>,
    /// The table's explanation, including when all places were dry or missing.
    pub reason: Option<String>,
}

/// Keeps the last area's geometry between pictures of the same comparison.
#[derive(Clone)]
pub struct MapReader {
    comparison: Arc<Comparison>,
    area: Option<Arc<MapArea>>,
}

impl MapReader {
    /// Shares the table with the page without keeping either file open.
    pub fn new(comparison: Arc<Comparison>) -> Self {
        Self {
            comparison,
            area: None,
        }
    }

    /// The times both files have, in order, or None on Stop.
    pub fn times(&self, cancel: &AtomicBool) -> Result<Option<Vec<Moment>>, Refused> {
        self.comparison.read_map(cancel, &|_| {}, |job| {
            Ok(job.both_times()?.ms.iter().copied().map(Moment).collect())
        })
    }

    /// Reads a table row at one common time (None for highest), reporting 0 to 1, or None on Stop.
    pub fn frame(
        &mut self,
        index: usize,
        time: Option<Moment>,
        cancel: &AtomicBool,
        say: &dyn Fn(f64),
    ) -> Result<Option<Frame>, Refused> {
        let c = &self.comparison;
        c.read_map(cancel, say, |job| {
            let requested = c.rows.get(index).ok_or_else(unsupported)?;
            let flood = requested.quantity == Quantity::FloodedCells;
            // Only the highest flood counts require matching windows.
            let source = if flood && time.is_some() {
                c.rows
                    .iter()
                    .position(|r| r.quantity == Quantity::WaterSurface && r.kind == requested.kind)
                    .ok_or_else(|| {
                        format!("No {} row for {}.", Quantity::WaterSurface, requested.kind)
                    })?
            } else {
                index
            };
            let row = c.map_row(source)?;
            let Some(Tolerance::Fixed(tolerance)) = row.tolerance else {
                return Err(unsupported());
            };
            let over = matches!(row.quantity, Quantity::WaterSurface | Quantity::Velocity);
            if over != time.is_some() {
                return Err(
                    "Choose one time for a row over time and no time for highest values."
                        .to_owned()
                        .into(),
                );
            }
            let rows = match time {
                None => [0; 2],
                Some(t) => {
                    let times = job.both_times()?;
                    let i = times
                        .ms
                        .binary_search(&t.0)
                        .map_err(|_| format!("Both results must have the time {t}."))?;
                    times.rows[i]
                }
            };
            let mut frame = Frame {
                samples: Vec::new(),
                unit: if flood { c.unit } else { row.unit },
                tolerance,
                wet_depth: requested.wet_depth,
                reason: row.reason.clone(),
            };
            match &row.kind {
                Kind::Cells(area) | Kind::Faces(area) => {
                    job.area_frame(
                        &mut self.area,
                        area,
                        requested.quantity,
                        time.is_some(),
                        rows,
                        &mut frame,
                    )?;
                }
                Kind::CrossSections | Kind::StorageAreas => {
                    job.named_frame(row, rows, &mut frame)?
                }
                _ => return Err(unsupported()),
            }
            if frame.samples.is_empty() {
                return Err(row
                    .reason
                    .clone()
                    .unwrap_or_else(|| "No places to show.".into())
                    .into());
            }
            Ok(frame)
        })
    }

    /// Outlines from the first result, in the order of this frame. Never shift values
    /// onto neighbouring places when an outline was omitted.
    pub fn outlines(
        &self,
        index: usize,
        frame: &Frame,
        cancel: &AtomicBool,
    ) -> Result<Option<crate::layers::Shapes>, Refused> {
        use crate::layers::{Shapes, close};
        use ras_commander_fast_hdf::{hdf::xs_geometry::OneDLineFamily, mesh::GeometryPolicy};
        self.comparison.read_map(cancel, &|_| {}, |job| {
            let kind = &self.comparison.map_row(index)?.kind;
            let file = job.files[0];
            let damaged = || Not::from(format!("Missing or incomplete outlines for {kind}."));
            let bad = |detail: String| Not {
                detail: Some(detail),
                ..damaged()
            };
            let mut shapes = Shapes::default();
            match kind {
                Kind::Cells(area) | Kind::Faces(area) => {
                    let mesh = file
                        .s
                        .read_topology_bounded(area, crate::VALUE_BYTES)
                        .map_err(|e| bad(e.to_string()))?
                        .topology;
                    job.go_on()?;
                    let cells = matches!(kind, Kind::Cells(_));
                    let mut skipped = Vec::new();
                    let (ids, ends, xy) = if cells {
                        let p = mesh
                            .assemble(GeometryPolicy::QuarantineInvalid, 2)
                            .map_err(|e| bad(e.to_string()))?;
                        for d in p.diagnostics {
                            let i = d.cell_id as usize;
                            // A ghost with one face never has a result of its own.
                            if mesh.cell_info[[i, 1]] > 1 {
                                skipped.push(i);
                            }
                        }
                        (p.cell_ids, p.offsets, p.coordinates)
                    } else {
                        let p = mesh.face_lines().map_err(|e| bad(e.to_string()))?;
                        (p.face_ids, p.offsets, p.coordinates)
                    };
                    if ids.is_empty() || ids.len() + skipped.len() != frame.samples.len() {
                        return Err(damaged());
                    }
                    let mut skipped = skipped.into_iter().peekable();
                    let mut outlines = ids.iter().zip(ends.windows(2));
                    for (i, s) in frame.samples.iter().enumerate() {
                        job.go_on()?;
                        if s.place != Place::Number(i) {
                            return Err(damaged());
                        }
                        // An empty feature keeps the frame index, including on subsequent reads.
                        if skipped.next_if_eq(&i).is_some() {
                            shapes.push(None::<[[f64; 2]; 0]>);
                            continue;
                        }
                        let (id, span) = outlines.next().ok_or_else(damaged)?;
                        if *id as usize != i {
                            return Err(damaged());
                        }
                        let line = &xy[span[0] as usize..span[1] as usize];
                        if cells {
                            shapes.push([close(line)]);
                        } else {
                            shapes.push([line.iter().copied()]);
                        }
                    }
                }
                Kind::CrossSections => {
                    let cuts = file
                        .s
                        .one_d_line_family(OneDLineFamily::CrossSectionCutLines, crate::VALUE_BYTES)
                        .map_err(|e| bad(e.to_string()))?;
                    let lines = cuts.value().ok_or_else(damaged)?;
                    let names = job.names(0, kind)?;
                    let mut by_name = std::collections::BTreeMap::new();
                    for f in &lines.features {
                        let (name, _) = names.get(f.id.row as usize).ok_or_else(damaged)?;
                        by_name.insert(name, f.parts.as_slice());
                    }
                    let parts = frame
                        .samples
                        .iter()
                        .map(|s| by_name.get(&s.place).copied().ok_or_else(damaged))
                        .collect::<Got<Vec<_>>>()?;
                    shapes = crate::layers::lines(
                        "Cross Sections",
                        vec![],
                        &lines.points,
                        parts.into_iter(),
                    )
                    .map_err(bad)?
                    .shapes;
                }
                _ => return Err(unsupported()),
            }
            if shapes.len() != frame.samples.len()
                || shapes
                    .iter()
                    .flatten()
                    .flatten()
                    .flatten()
                    .any(|n| !n.is_finite())
            {
                return Err(damaged());
            }
            Ok(shapes)
        })
    }

    /// Locates the row's largest difference in the first model, giving a reason if absent, or None on Stop.
    pub fn point(&self, index: usize, cancel: &AtomicBool) -> Result<Option<[f64; 2]>, Refused> {
        self.comparison.read_map(cancel, &|_| {}, |job| {
            let row = self.comparison.map_row(index)?;
            if row.word == Some(Word::Identical) {
                return Err(
                    "The results are identical. There is no difference to locate."
                        .to_owned()
                        .into(),
                );
            }
            let Some(Numbers::Differences(d)) = &row.numbers else {
                return Err(no_place());
            };
            let most = d.largest.as_ref().ok_or_else(no_place)?;
            job.middle(&row.kind, &most.place)
        })
    }
}

fn no_place() -> Not {
    "This row has no single place of largest difference."
        .to_owned()
        .into()
}
fn unsupported() -> Not {
    "This row has no map.".to_owned().into()
}

impl Comparison {
    fn map_row(&self, i: usize) -> Got<&Row> {
        let r = self.rows.get(i).ok_or_else(unsupported)?;
        if r.numbers.is_none() && r.word == Some(Word::NotCompared) {
            return Err(Not {
                reason: r.reason.clone().unwrap_or_else(|| "Not compared.".into()),
                detail: r.detail.clone(),
                ..Default::default()
            });
        }
        Ok(r)
    }

    fn read_map<T>(
        &self,
        cancel: &AtomicBool,
        say: &dyn Fn(f64),
        read: impl FnOnce(&mut Job) -> Got<T>,
    ) -> Result<Option<T>, Refused> {
        let check = || -> Got<()> {
            stopped(cancel)?;
            let stale = || Not::from("Out of date. Compare the results again.".to_owned());
            if self.files.len() < 2 {
                return Err(stale());
            }
            for (i, file) in self.files.iter().enumerate() {
                match file.matches(&file.path, Check::SizeAndDate) {
                    Ok(true) => {}
                    Ok(false) => return Err(stale()),
                    Err(e) => {
                        return Err(Not {
                            detail: Some(e.to_string()),
                            ..Not::from(format!("The {} can't be read.", super::NAMES[i.min(2)]))
                        });
                    }
                }
            }
            Ok(())
        };
        let run = || {
            check()?;
            say(0.);
            let paths = [0, 1].map(|i| self.files[i].path.as_path());
            // Even a small file is read by slices. No snapshot or content hash per picture.
            let result = File::pair(paths, cancel, &|_| {}, 0).and_then(|files| {
                let mut job = Job::new(files.each_ref(), self.unit, self.settings, cancel, say);
                read(&mut job)
            });
            if result.is_ok() && stopped(cancel).is_ok() {
                say(1.)
            }
            check()?;
            result
        };
        match run() {
            _ if stopped(cancel).is_err() => Ok(None),
            result => result.map(Some).map_err(Into::into),
        }
    }
}

impl<'a> Job<'a> {
    pub(super) fn frame_tables(
        &self,
        group: &str,
        name: &str,
        over: bool,
        columns: [&[usize]; 2],
    ) -> Got<[Table<'a>; 2]> {
        let base = if over { TIME } else { HIGHEST };
        let path = format!("{base}/{group}/{name}");
        from_each(|i| {
            if over {
                self.over_time(i, &path, columns[i])
            } else {
                self.highest(i, &path, columns[i])
            }
        })
    }

    fn named_frame(&mut self, row: &Row, rows: [usize; 2], out: &mut Frame) -> Got<()> {
        let names = [0, 1].map(|i| self.names(i, &row.kind));
        let places = Places::new(&names, &row.kind)?;
        let group = if row.kind == Kind::CrossSections {
            "Cross Sections"
        } else {
            "Storage Areas"
        };
        let (name, over) = match row.quantity {
            Quantity::HighestWaterSurface => (MAX_WSE, false),
            Quantity::WaterSurface => (WSE, true),
            Quantity::HighestVelocity => ("Maximum Channel Velocity", false),
            Quantity::Velocity => ("Velocity Channel", true),
            _ => return Err(unsupported()),
        };
        let cols = places.all.map(|n| [n]);
        let tables = self.frame_tables(group, name, over, [&cols[0], &cols[1]])?;
        let single = tables.each_ref().map(|t| t.single);
        self.total = places.names.len();
        let columns = places.paired();
        let mut names = places.names.into_iter();
        self.through(
            tables.each_ref(),
            Side::Of(&[rows]),
            Side::Of(&columns),
            |tile| {
                tile.each(|_, _, pair| {
                    out.samples.push(Sample::number(
                        names.next().unwrap(),
                        pair,
                        single,
                        row.quantity,
                        out.tolerance,
                    ));
                });
                self.told(tile.numbers());
                Ok(())
            },
        )
    }
}

impl Job<'_> {
    fn middle(&self, kind: &Kind, place: &Place) -> Got<[f64; 2]> {
        let missing = || {
            Not::from(format!(
                "The position of {place} in {kind} is missing or incomplete."
            ))
        };
        let read = |path: &str, start: usize, count: usize, width: usize, holds: Holds| {
            let t = self.table(0, path, holds)?;
            let end = start.checked_add(count).ok_or_else(missing)?;
            if end > t.rows
                || width > t.columns
                || count > crate::META_BYTES / (8 * width)
                || count == 0
            {
                return Err(missing());
            }
            let numbers = t.read([start..end, 0..width], &|| self.go_on())?;
            let v: Vec<_> = (0..count * width).map(|i| numbers.at(i)).collect();
            if v.iter()
                .any(|x| !x.is_finite() || holds == Holds::Whole && *x < 0.)
            {
                if *kind == Kind::StorageAreas {
                    return Err(format!("The outline of storage area {place} is damaged.").into());
                }
                return Err(missing());
            }
            Ok(v)
        };
        let points = |path: &str, i, n| read(path, i, n, 2, Holds::Decimals);
        let index = |path: &str, i| read(path, i, 1, 2, Holds::Whole);
        let mut lines = Vec::new();
        match (kind, place) {
            (Kind::Cells(a), Place::Number(i)) => {
                let xy = points(&format!("{AREAS}/{a}/Cells Center Coordinate"), *i, 1)?;
                return Ok([xy[0], xy[1]]);
            }
            (Kind::Faces(a), Place::Number(i)) => {
                let base = format!("{AREAS}/{a}");
                let ends = index(&format!("{base}/Faces FacePoint Indexes"), *i)?;
                let end = |j: usize| {
                    points(
                        &format!("{base}/FacePoints Coordinate"),
                        ends[j] as usize,
                        1,
                    )
                };
                let mut line = end(0)?;
                let info = format!("{base}/Faces Perimeter Info");
                if Table::open(self.files[0], &info, Holds::Whole)?.is_some() {
                    let span = index(&info, *i)?;
                    if span[1] > 0. {
                        line.extend(points(
                            &format!("{base}/Faces Perimeter Values"),
                            span[0] as usize,
                            span[1] as usize,
                        )?);
                    }
                }
                line.extend(end(1)?);
                lines.push(line);
            }
            (Kind::CrossSections | Kind::StorageAreas, Place::Name(_)) => {
                let i = self
                    .names(0, kind)?
                    .iter()
                    .position(|(p, _)| p == place)
                    .ok_or_else(missing)?;
                let base = if *kind == Kind::CrossSections {
                    "Geometry/Cross Sections/Polyline"
                } else {
                    "Geometry/Storage Areas/Polygon"
                };
                let span = read(&format!("{base} Info"), i, 1, 4, Holds::Whole)?;
                let parts = read(
                    &format!("{base} Parts"),
                    span[2] as usize,
                    span[3] as usize,
                    2,
                    Holds::Whole,
                )?;
                let xy = points(
                    &format!("{base} Points"),
                    span[0] as usize,
                    span[1] as usize,
                )?;
                let mut next = 0;
                for p in parts.as_chunks::<2>().0 {
                    let end = 2. * (p[0] + p[1]);
                    if 2. * p[0] != next as f64 || end > xy.len() as f64 || p[1] < 2. {
                        return Err(missing());
                    }
                    lines.push(xy[next..end as usize].to_vec());
                    next = end as usize;
                }
                if next != xy.len() {
                    return Err(missing());
                }
                if *kind == Kind::StorageAreas {
                    return storage::inside(&lines).ok_or_else(|| {
                        format!("The outline of storage area {place} has no area.").into()
                    });
                }
            }
            _ => return Err(unsupported()),
        }
        let segments = || lines.iter().flat_map(|l| l.windows(4).step_by(2));
        let length = |v: &[f64]| (v[2] - v[0]).hypot(v[3] - v[1]);
        let mut left = segments().map(length).sum::<f64>() / 2.;
        if !left.is_finite() || left == 0. {
            return Err(missing());
        }
        for v in segments() {
            let n = length(v);
            if left <= n {
                return Ok([0, 1].map(|k| v[k] + (v[k + 2] - v[k]) * (left / n)));
            }
            left -= n;
        }
        Err(missing())
    }
}

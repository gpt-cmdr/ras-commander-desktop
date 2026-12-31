use super::*;
use crate::{
    VALUE_BYTES,
    layers::{self, Column, Layer, LayerKind},
    results,
};

#[derive(Clone, Serialize, Deserialize)]
pub struct Area {
    pub name: String,
    pub count: usize,
    pub missing: usize,
    pub dry: usize,
    pub peak: Option<(f64, i64)>,
    pub top: [f64; 2],
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MapFacts {
    pub areas: Vec<Area>,
    pub quantity: String,
    pub unit: String,
    pub place: String,
    pub value: Option<f64>,
    pub peak: f64,
    pub at: String,
    pub low: f64,
    pub missing: usize,
    pub dry: usize,
    pub count: usize,
    pub centre: [f64; 2],
    pub scale: f64,
    pub legend: Vec<(f64, [u8; 4])>,
}
impl MapFacts {
    pub fn counts(&self) -> String {
        format!(
            "{} {} · {} dry (grey) · {} missing (pink)",
            self.count,
            if self.count == 1 { "value" } else { "values" },
            self.dry,
            self.missing
        )
    }
    pub fn sentence(&self) -> String {
        format!(
            "Highest {} at each location in the run, in {}.",
            self.quantity, self.unit
        )
    }
    pub fn details(&self) -> Vec<String> {
        let mut lines = vec![self.place.clone()];
        if let Some(v) = self.value {
            lines.push(format!("{v:.3} {}", self.unit));
        }
        lines.push(format!(
            "Highest in view: {:.3} {} at {}. Lowest shown: {:.3} {}.",
            self.peak, self.unit, self.at, self.low, self.unit
        ));
        lines.push(self.counts());
        for a in &self.areas {
            let peak = a.peak.map_or_else(String::new, |(v, id)| {
                format!(" Peak {v:.3} {} at cell {id}.", self.unit)
            });
            lines.push(format!(
                "“{}” · {} {}, {} dry, {} missing.{peak}",
                a.name,
                a.count,
                if a.count == 1 { "value" } else { "values" },
                a.dry,
                a.missing
            ));
        }
        lines
    }
}
pub struct Map {
    pub pixels: Vec<usize>,
    pub dry: Vec<bool>,
    pub layer: Layer,
    pub field: usize,
    pub ramp: usize,
    pub facts: MapFacts,
    pub marker: Vec<[f64; 2]>,
    pub notes: Vec<String>,
    pub sections_omitted: bool,
}
#[derive(Clone, Copy)]
struct Bounds {
    min: [f64; 2],
    max: [f64; 2],
}
impl Bounds {
    fn of<'a>(points: impl Iterator<Item = &'a [f64; 2]>) -> Self {
        let mut b = Self {
            min: [f64::INFINITY; 2],
            max: [f64::NEG_INFINITY; 2],
        };
        for p in points {
            for (i, &v) in p.iter().enumerate() {
                b.min[i] = b.min[i].min(v);
                b.max[i] = b.max[i].max(v);
            }
        }
        b
    }
    fn mid(self) -> [f64; 2] {
        [0, 1].map(|i| self.min[i].midpoint(self.max[i]))
    }
    fn size(self) -> [f64; 2] {
        [0, 1].map(|i| self.max[i] - self.min[i])
    }
}
fn contains(ring: &[[f64; 2]], [x, y]: [f64; 2]) -> bool {
    ring.windows(2)
        .filter(|pair| {
            let [[a, b], [c, d]] = [pair[0], pair[1]];
            (b > y) != (d > y) && x < (c - a) * (y - b) / (d - b) + a
        })
        .count()
        % 2
        == 1
}
fn area_name<'a>(areas: &'a [String], name: Option<&str>) -> Result<&'a str, String> {
    match (areas, name) {
        ([], _) => Err("This model has no 2D flow areas.".into()),
        ([only], None) => Ok(only),
        (_, Some(s)) => areas
            .iter()
            .find(|a| a.as_str() == s)
            .map(String::as_str)
            .ok_or("There is no such area.".into()),
        _ => Err("Name the 2D flow area as well.".into()),
    }
}
impl Map {
    /// Record who owns each pixel, including cells cut by the edge of a local view.
    pub fn raster(layer: &Layer, centre: [f64; 2], scale: f64) -> Vec<usize> {
        let mut pixels = vec![usize::MAX; 720 * 600];
        let mut crossings = vec![];
        let xy = |[x, y]: [f64; 2]| {
            (
                (360. + (x - centre[0]) * scale) as f32,
                (300. - (y - centre[1]) * scale) as f32,
            )
        };
        for (i, parts) in layer.shapes.iter().enumerate() {
            for points in parts {
                let mut low = 600.;
                let mut high = 0.;
                for &pt in points {
                    let y = xy(pt).1;
                    low = y.min(low);
                    high = y.max(high);
                }
                let row = |y: f32| (y - 0.5).ceil().clamp(0., 600.) as usize;
                for j in row(low)..row(high) {
                    crossings.clear();
                    let y = j as f32 + 0.5;
                    let (mut a, mut b) = xy(*points.last().unwrap());
                    for &pt in points {
                        let (c, d) = xy(pt);
                        if (b > y) != (d > y) {
                            crossings.push(a + (c - a) * (y - b) / (d - b));
                        }
                        (a, b) = (c, d);
                    }
                    crossings.sort_unstable_by(f32::total_cmp);
                    for pair in crossings.as_chunks::<2>().0 {
                        let col = |x: f32| (x - 0.5).ceil().clamp(0., 720.) as usize;
                        pixels[j * 720 + col(pair[0])..j * 720 + col(pair[1])].fill(i);
                    }
                }
            }
        }
        pixels
    }

    pub fn values(&self) -> &[Option<f64>] {
        let Column::Number(values) = &self.layer.columns[self.field].1 else {
            unreachable!()
        };
        values
    }
    pub fn read(path: &Path, r: &Request) -> Result<Self, String> {
        let session = results::open(path).map_err(|_| "The results file cannot be opened.")?;
        let unit = results::length_unit(&session)
            .map_err(|_| "The results do not say whether lengths are in feet or metres.")?;
        let areas = results::areas(&session).map_err(|_| "The 2D flow areas cannot be read.")?;
        let mut layers =
            layers::read(path).map_err(|_| "The layers of these results cannot be read.")?;
        let section = matches!(r.place, Some(Place::Section { .. })) || areas.is_empty();
        let ramp = match r.quantity.as_deref() {
            Some("velocity") => 1,
            Some("water_surface") => 2,
            None if section => 2,
            _ => 0,
        };
        let index = layers
            .layers
            .iter()
            .position(|l| {
                if section {
                    l.name == "Cross Sections"
                } else {
                    l.kind == LayerKind::Cells
                }
            })
            .ok_or("There is no geometry for this map in these results.")?;
        let layer = layers.layers.swap_remove(index);
        let field = layer
            .columns
            .iter()
            .position(|(n, _)| n == layers::MAPS[ramp].1)
            .ok_or("These results have no values for the requested map.")?;
        let Column::Number(values) = &layer.columns[field].1 else {
            return Err("The map values cannot be read.".into());
        };
        let text = |key: &str, i: usize| {
            layer
                .columns
                .iter()
                .find_map(|(k, c)| match c {
                    Column::Text(v) if k == key => Some(v[i].as_str()),
                    _ => None,
                })
                .unwrap_or("")
        };
        let area = |i| {
            if areas.len() == 1 {
                areas[0].as_str()
            } else {
                text("area", i)
            }
        };
        let id = |i| match &layer.columns[0].1 {
            Column::Row(v) => v[i],
            _ => -1,
        };
        let label = |i| {
            if section {
                format!(
                    "“{}” · “{}” · station “{}”",
                    visible(text("river", i)),
                    visible(text("reach", i)),
                    visible(text("station", i))
                )
            } else {
                format!("“{}” · cell {}", visible(area(i)), id(i))
            }
        };
        let bounds = Bounds::of(layer.shapes.iter().flatten().flatten());
        let [w, h] = bounds.size();
        let mut centre = bounds.mid();
        let mut scale = if r.place.is_none() {
            (704. / w).min(if areas.len() > 1 { 500. / h } else { 584. / h })
        } else {
            (720. / w).min(600. / h)
        };
        let mut marker = vec![];
        let mut place = "Whole model".to_string();
        let mut value = None;
        if let Some(wanted) = &r.place {
            let mut rows = 0..values.len();
            let mut span = w.max(h) / 100.;
            let mut dry = false;
            let focus = match wanted {
                Place::Cell { area: a, cell } => {
                    let name = area_name(&areas, a.as_deref())?;
                    Some(
                        rows.find(|&i| area(i) == name && id(i) as usize == *cell)
                            .ok_or("There is no such cell in this area.")?,
                    )
                }
                Place::Section {
                    river,
                    reach,
                    station,
                } => {
                    let found = rows.find(|&i| {
                        text("river", i) == river
                            && text("reach", i) == reach
                            && text("station", i) == station
                    });
                    Some(found.ok_or("There is no such cross section.")?)
                }
                Place::Face { area: a, face } => {
                    let name = area_name(&areas, a.as_deref())?;
                    let mesh = session
                        .read_topology_bounded(name, VALUE_BYTES)
                        .map_err(|_| "The faces could not be read.")?;
                    let lines = mesh
                        .topology
                        .face_lines()
                        .map_err(|_| "The face geometry could not be read.")?;
                    let i = lines
                        .face_ids
                        .iter()
                        .position(|&n| n as usize == *face)
                        .ok_or("There is no such face in this area.")?;
                    marker.extend_from_slice(
                        &lines.coordinates
                            [lines.offsets[i] as usize..lines.offsets[i + 1] as usize],
                    );
                    place = format!("Around “{}” · face {face}", visible(name));
                    if ramp == 1 {
                        value = layers::face_velocities(&session, name)
                            .and_then(|v| v.get(*face).copied())
                            .filter(|v| v.is_finite());
                        if value.is_none() {
                            place.push_str(" · velocity missing");
                        }
                    } else {
                        place.push_str(" (cell values)");
                    }
                    None
                }
                Place::Position { position } => {
                    let p = [0, 1].map(|i| position[i].as_f64().unwrap_or(f64::NAN));
                    let i = layer
                        .shapes
                        .iter()
                        .position(|mut parts| parts.any(|ring| contains(ring, p)))
                        .ok_or("The position is outside the cells of this model.")?;
                    place = format!("At {}, {} {unit} · {}", p[0], p[1], label(i));
                    value = values[i];
                    dry = layers.dry[i];
                    let [a, b] = Bounds::of(layer.shapes.iter().nth(i).unwrap().flatten()).size();
                    span = span.max(a.max(b));
                    marker.push(p);
                    None
                }
            };
            if let Some(i) = focus {
                place = label(i);
                dry = !section && layers.dry[i];
                value = values[i];
                marker.extend(layer.shapes.iter().nth(i).unwrap().flatten().copied());
            }
            if value.is_none() && !matches!(wanted, Place::Face { .. }) {
                place.push_str(if dry { " · dry" } else { " · missing value" });
            }
            let focus = Bounds::of(marker.iter());
            centre = focus.mid();
            let [a, b] = focus.size();
            let span = a.max(b).max(span);
            scale = (140. / span).max(scale);
        }
        if !scale.is_finite() || scale <= 0. {
            return Err("The map has no usable extent.".into());
        }
        let (mut low, mut peak, mut at, mut count, mut missing) =
            (f64::INFINITY, f64::NEG_INFINITY, 0, 0, 0);
        let pixels = if section {
            vec![]
        } else {
            Self::raster(&layer, centre, scale)
        };
        let mut shown = vec![section; values.len()];
        for &i in &pixels {
            if i != usize::MAX {
                shown[i] = true;
            }
        }
        let mut by_area = BTreeMap::new();
        let mut dry = 0;
        for (i, parts) in layer.shapes.iter().enumerate() {
            let is_dry = !section && layers.dry[i];
            let label_areas = !section && areas.len() > 1;
            if r.place.is_some() || label_areas {
                let b = Bounds::of(parts.flatten());
                // A whole-model result includes even cells smaller than one pixel.
                if r.place.is_some() && !shown[i] {
                    let mid = b.mid();
                    if (0..2).any(|k| (mid[k] - centre[k]).abs() * scale > [360., 300.][k]) {
                        continue;
                    }
                }
                if section
                    && (0..2).any(|k| {
                        b.max[k] < centre[k] - [360., 300.][k] / scale
                            || b.min[k] > centre[k] + [360., 300.][k] / scale
                    })
                {
                    continue;
                }
                if label_areas {
                    let name = area(i);
                    let (extent, a) = by_area.entry(name).or_insert_with(|| {
                        (
                            b,
                            Area {
                                name: visible(name),
                                count: 0,
                                missing: 0,
                                dry: 0,
                                peak: None,
                                top: [0.; 2],
                            },
                        )
                    });
                    extent.min[0] = extent.min[0].min(b.min[0]);
                    extent.max[0] = extent.max[0].max(b.max[0]);
                    extent.max[1] = extent.max[1].max(b.max[1]);
                    a.top = [extent.mid()[0], extent.max[1]];
                    if let Some(v) = values[i] {
                        a.count += 1;
                        if a.peak.is_none_or(|(peak, _)| v > peak) {
                            a.peak = Some((v, id(i)));
                        }
                    } else if is_dry {
                        a.dry += 1;
                    } else {
                        a.missing += 1;
                    }
                }
            }
            if let Some(v) = values[i] {
                if v > peak {
                    peak = v;
                    at = i;
                }
                low = low.min(v);
                count += 1;
            } else if is_dry {
                dry += 1;
            } else {
                missing += 1;
            }
        }
        if count == 0 {
            return Err("No values of this quantity can be drawn here.".into());
        }
        if r.place.is_none() {
            marker.extend(layer.shapes.iter().nth(at).unwrap().flatten().copied());
        }
        let quantity = ["depth", "velocity", "water surface elevation"][ramp].to_owned();
        let unit = if ramp == 1 {
            format!("{unit}/s")
        } else {
            unit.to_owned()
        };
        let facts = MapFacts {
            areas: by_area.into_values().map(|(_, a)| a).collect(),
            quantity,
            unit,
            place,
            value,
            peak,
            low,
            at: label(at),
            count,
            missing,
            dry,
            centre,
            scale,
            legend: vec![],
        };
        let sections_omitted = !section && layers.layers.iter().any(|l| l.name == "Cross Sections");
        Ok(Self {
            pixels,
            dry: layers.dry,
            layer,
            field,
            ramp,
            facts,
            marker,
            notes: layers.notes,
            sections_omitted,
        })
    }
}

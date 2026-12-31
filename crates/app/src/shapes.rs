//! The layers of a geometry or a plan's results as RustGIS draws them. This can take seconds for a
//! large model, so nothing here runs on the window's thread.

use crate::legend;
use crate::map::{METRES_PER_FOOT, Place};
use crate::tree::{Drawn, Row};
use eframe::egui::Color32;
use ras_gui_core::layers::{self, Column, LayerKind, Layers};
use ras_gui_core::mapper::{Part, Pen};
use rustgis_engine::data::raster::Crs;
use rustgis_engine::data::{Dataset, Feature, Field, FieldType, Geometry, GeometryType, value};
use rustgis_engine::geom::{Coord, Extent};
use rustgis_engine::map::{Layer, Marker, Renderer, Rgba, Symbol};
use rustgis_engine::{Project, Session};
use serde_json::json;
use std::path::Path;

const CELL_FACES: &str = "Cell Faces";
/// The name of RAS Mapper's group for the layers of a mesh.
const AREAS: &str = "2D Flow Areas";

/// Cells and their points are drawn once a cell is this many pixels wide. Smaller ones would only
/// cover the map in one colour.
const CELL_PIXELS: f64 = 8.0;
const POINT_PIXELS: f64 = 12.0;
/// At the 96 pixels per inch that map scales are given for.
const METRES_PER_PIXEL: f64 = 0.0254 / 96.0;

/// A layer's colour and width where RAS Mapper gives none, dark enough for a street map and for
/// deep water under it.
fn line(name: &str) -> (&'static str, f64) {
    let color = match name {
        "Cross Sections" => "#2E8B57",
        "Rivers" => "#1F5FBF",
        "Perimeters" => "#334155",
        "Storage Areas" => "#0E7490",
        "Structures" => "#111827",
        "Breaklines" => "#DC2626",
        "Refinement Regions" => "#9333EA",
        "Manning's n Regions" => "#65A30D",
        "Infiltration Regions" => "#0891B2",
        "Percent Impervious Regions" => "#64748B",
        "Bank Lines" => "#E11D48",
        "Edge Lines" => "#16A34A",
        "Flow Paths" => "#38BDF8",
        "Reference Lines" | "Reference Points" => "#CA8A04",
        "Computation Points" => "#475569",
        CELL_FACES => return ("#374151", 0.8),
        _ => "#C2410C",
    };
    (color, 1.6)
}

/// Draws a layer as lines, or as points, of one colour. Returns that colour.
fn paint(layer: &mut Layer, name: &str, pen: Option<Pen>) -> Color32 {
    let (hex, width) = line(name);
    let own = Color32::from_hex(hex).unwrap_or(Color32::BLACK).to_array();
    let (color, width) = pen.unwrap_or((own, width));
    let point = layer.dataset.geometry_type == GeometryType::Point;
    let none = Rgba([0; 4]);
    layer.renderer = Renderer::Single(Symbol {
        // An area's fill would hide what is below it.
        fill: if point { Rgba(color) } else { none },
        stroke: if point { none } else { Rgba(color) },
        stroke_width: if point { 0.0 } else { width as f32 },
        size: 3.0,
        marker: Marker::Circle,
    });
    let [r, g, b, _] = color;
    Color32::from_rgb(r, g, b)
}

/// A layer as RustGIS keeps it, with its values typed: RustGIS would take a column of text that
/// begins with blanks for text.
fn dataset(layer: layers::Layer, crs: Crs) -> Dataset {
    let kind = match layer.kind {
        LayerKind::Points => GeometryType::Point,
        LayerKind::Lines => GeometryType::Polyline,
        LayerKind::Cells | LayerKind::Polygons => GeometryType::Polygon,
    };
    let typed = |c: &Column| match c {
        Column::Text(_) => FieldType::Text,
        Column::Number(_) => FieldType::Double,
        Column::Row(_) => FieldType::Integer,
    };
    let columns = layer.columns.iter();
    let fields = columns
        .map(|(name, c)| Field::new(name, typed(c)))
        .collect();
    let mut data = Dataset::new(layer.name, kind, fields);
    data.held_in = crs;
    data.crs = Some(crs);
    let line = |part: &[[f64; 2]]| part.iter().map(|[x, y]| Coord { x: *x, y: *y }).collect();
    let rows = layer.shapes.iter().enumerate().map(|(i, mut parts)| {
        let geometry = match kind {
            GeometryType::Point => parts
                .next()
                .and_then(<[_]>::first)
                .map(|[x, y]| Geometry::Point(Coord { x: *x, y: *y })),
            GeometryType::Polyline => Some(Geometry::Line(parts.map(line).collect())),
            _ => Some(Geometry::Polygon(vec![parts.map(line).collect()])),
        };
        let values = layer.columns.iter().map(|(_, c)| match c {
            Column::Text(v) => value::Value::Text(v[i].clone()),
            Column::Number(v) => v[i].map_or(value::Value::Null, value::Value::Float),
            Column::Row(v) => value::Value::Int(v[i]),
        });
        Feature::new(i as u64 + 1, geometry, values.collect())
    });
    data.features = rows.collect();
    data
}

/// The middle width of a mesh's cells, from a thousand of them.
fn cell_size(mesh: &layers::Layer) -> Option<f64> {
    let step = mesh.shapes.len().div_ceil(1000).max(1);
    let cells = mesh.shapes.iter().step_by(step);
    let mut widths: Vec<f64> = cells
        .filter_map(|mut parts| {
            let xs = parts.next()?.iter().map(|p| p[0]);
            let (low, high) = xs.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
            Some(high - low)
        })
        .collect();
    widths.sort_by(f64::total_cmp);
    widths.get(widths.len() / 2).copied().filter(|w| *w > 0.0)
}

/// The lowest and highest value of a column.
fn range(values: &Column) -> Option<(f64, f64)> {
    let Column::Number(values) = values else {
        return None;
    };
    let values = values.iter().flatten().map(|v| (*v, *v));
    values.reduce(|(low, high), (v, _)| (low.min(v), high.max(v)))
}

/// Keeps a layer's places on the map with it. RustGIS takes them again when it draws the layer.
fn projected(mut layer: Layer) -> Layer {
    let map = Project::default();
    let map = map.map();
    layer.projected_in(&map.flat(), &map.projection.code());
    layer
}

/// A file's layers as rows below `file`, which is the file's own. RAS Mapper has the geometry
/// that results were computed with below those results.
pub fn rows(mut read: Layers, parts: &[Part], file: &Row, place: &Place) -> Result<Drawn, String> {
    // On a map with places on the ground, a file that states its own system is drawn with that.
    let crs = read.crs.take();
    let own = crs.as_deref().filter(|_| place.placed);
    let own = own.and_then(|crs| Crs::parse(crs).ok());
    let system = own.map_or_else(|| place.system(), Ok)?;
    let crs = crs.filter(|_| own.is_some());
    let bounds: Vec<_> = read
        .layers
        .iter()
        .map(|layer| {
            let mut bounds = Extent::EMPTY;
            for &[x, y] in layer.shapes.iter().flatten().flatten() {
                bounds.expand(Coord::new(x, y));
            }
            bounds
        })
        .collect();
    if !place.placed && place.unit == "ft" {
        // RustGIS takes a drawing's own coordinates as metres.
        read.scale(METRES_PER_FOOT);
    }
    let metres = if place.placed && place.unit == "ft" {
        METRES_PER_FOOT
    } else {
        1.0
    };
    let part = |name: &str| parts.iter().find(|p| p.name == name);
    let row = |level: usize, name: &str| Row {
        level,
        key: format!("{}|{name}", file.key),
        kind: file.kind,
        crs: crs.clone(),
        name: name.into(),
        on: part(name).is_none_or(|p| p.on),
        open: true,
        ..Row::default()
    };
    let mut out = Drawn {
        crs: crs.clone(),
        notes: std::mem::take(&mut read.notes),
        ..Drawn::default()
    };
    let mut level = file.level + 1;
    if read.results {
        out.rows.push(row(level, "Geometry"));
        level += 1;
    }
    let mut maps = Vec::new();
    let mut size = None;
    for (layer, native) in read.layers.into_iter().zip(bounds) {
        out.native = out.native.union(&native);
        let name = layer.name.clone();
        let under = usize::from(layers::of_2d_area(&name));
        if under == 1 && !out.rows.iter().any(|r| r.name == AREAS) {
            out.rows.push(row(level, AREAS));
        }
        let all = layers::MAPS.iter().enumerate();
        let found = all.filter_map(|(map, (_, field))| {
            let values = &layer.columns.iter().find(|(name, _)| name == field)?.1;
            (layer.kind == LayerKind::Cells).then(|| (map, range(values)))
        });
        let found: Vec<_> = found.collect();
        let pixels = match name.as_str() {
            CELL_FACES => {
                size = cell_size(&layer);
                CELL_PIXELS
            }
            "Computation Points" => POINT_PIXELS,
            _ => f64::INFINITY,
        };
        let mut drawn = projected(Layer::new(0, dataset(layer, system)));
        let extent = drawn.extent();
        out.extent = out.extent.union(&extent);
        for (map, range) in found {
            // The copy shares the cells.
            let mut copy = drawn.clone();
            let (title, field) = layers::MAPS[map];
            // Dry cells have no values, and would be drawn grey.
            copy.definition_query = Some(format!("{field} IS NOT NULL"));
            copy.name = format!("{title} (Max)");
            maps.push(Row {
                name: copy.name.clone(),
                hint: HINTS[map].into(),
                on: part(title).is_some_and(|p| p.on),
                map: Some(map),
                extent,
                native,
                layers: vec![copy],
                ..row(file.level + 1, title)
            });
            if title == "WSE" {
                out.wse = range;
            }
        }
        let color = paint(&mut drawn, &name, part(&name).and_then(|p| p.pen));
        drawn.min_scale = size
            .filter(|_| pixels.is_finite())
            .map(|size| size * metres / pixels / METRES_PER_PIXEL);
        out.rows.push(Row {
            color: Some(color),
            extent,
            native,
            layers: vec![drawn],
            ..row(level + under, &name)
        });
    }
    if maps.iter().all(|m| !m.on)
        && let Some(depth) = maps.first_mut()
    {
        depth.on = true;
    }
    out.rows.append(&mut maps);
    Ok(out)
}

/// What the numbers are, for [`layers::MAPS`].
const HINTS: [&str; 3] = [
    "The highest water surface of each cell above its lowest ground. RAS Mapper follows the \
     ground inside a cell, so its depths differ near the edges.",
    "The highest velocity at any face of each cell.",
    "The highest water surface of each cell.",
];

fn shape_projection(path: &Path) -> Option<String> {
    ras_gui_core::mapper::projection(&path.with_extension("prj")).ok()
}

#[test]
fn older_projection_names_are_read() {
    let path = std::env::temp_dir().join(format!("shape-projection-{}.prj", std::process::id()));
    std::fs::write(&path, b"GEOGCS[\"Caf\xe9\"]").unwrap();
    let text = shape_projection(&path);
    std::fs::remove_file(path).unwrap();
    assert_eq!(text.as_deref(), Some("GEOGCS[\"Caf\u{fffd}\"]"));
}

#[test]
fn a_shapefile_keeps_its_original_bounds() {
    let dir = std::env::temp_dir().join(format!("shape-bounds-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("line.shp");
    let crs = Crs::Epsg(32616);
    let line = crate::tests::line_layer("Line", &[[405900., 1799900.], [406200., 1800200.]]);
    let data = dataset(line, crs);
    let (parts, _) = rustgis_engine::data::io::shapefile_parts_in(&data, crs).unwrap();
    for (ext, bytes) in parts {
        std::fs::write(path.with_extension(ext.trim_start_matches('.')), bytes).unwrap();
    }
    let place = Place {
        placed: true,
        crs: crs.code(),
        unit: "m".into(),
    };
    let drawn = file(&path, "Line", None, &place).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        drawn.native,
        Extent::new(405900., 1799900., 406200., 1800200.)
    );
}

/// Reads a shapefile.
pub fn file(path: &Path, name: &str, pen: Option<Pen>, place: &Place) -> Result<Drawn, String> {
    let mut s = Session::new(Project::default());
    let source = json!({"path": path, "name": name, "crs": place.crs, "zoom": false});
    s.run("layer.addData", &source)?;
    let mut layers = std::mem::take(&mut s.project.map_mut().layers);
    let mut out = Drawn::default();
    if let [layer] = layers.as_slice() {
        let data = &layer.dataset;
        let system = data.coord_crs();
        out.crs = shape_projection(path).filter(|text| Crs::parse(text).ok() == Some(system));
        if !data.windowed
            && !data.crs_incomplete
            && (out.crs.is_some() || place.system().ok() == Some(system))
        {
            out.native = data.extent();
        }
    }
    for layer in &mut layers {
        out.color = Some(paint(layer, name, pen));
        out.extent = out.extent.union(&layer.extent());
    }
    out.layers = layers.into_iter().map(projected).collect();
    Ok(out)
}

/// Colours a layer of a plan's results.
pub fn recolor(layer: &mut Layer, map: usize, ramp: &legend::Ramp) {
    layer.renderer = legend::renderer(layers::MAPS[map].1, &ramp.stops());
}

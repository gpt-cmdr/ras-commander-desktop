//! The layers of a geometry or a plan's results as RustGIS draws them. This can take seconds for a
//! large model, so nothing here runs on the window's thread.

use crate::legend;
use crate::map::{self, METRES_PER_FOOT, Place};
use crate::tree::{Drawn, Row};
use eframe::egui::Color32;
use ras_gui_core::layers::{self, Column, LayerKind, Layers};
use ras_gui_core::mapper::{self, Part, Pen};
use rustgis_engine::data::raster::Crs;
use rustgis_engine::data::{Dataset, Feature, Field, FieldType, Geometry, GeometryType, value};
use rustgis_engine::geom::{Coord, Extent};
use rustgis_engine::map::{Layer, Marker, Renderer, Rgba, Symbol};
use rustgis_engine::{Project, Session};
use serde_json::json;
use std::path::Path;

pub const CELL_FACES: &str = "Cell Faces";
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
            // RustGIS would take a second part of the same polygon for a hole.
            _ => Some(Geometry::Polygon(parts.map(|p| vec![line(p)]).collect())),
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

/// A comparison has one colour per place. Replacing the column for a time
/// shares geometry and projection. Each layer builds its own hit index.
pub fn differences(
    shapes: layers::Shapes,
    cells: bool,
    place: &Place,
    colors: &[Color32],
) -> Result<Layer, String> {
    let kind = if cells {
        LayerKind::Cells
    } else {
        LayerKind::Lines
    };
    let mut read = Layers::default();
    read.layers.push(layers::Layer {
        name: "Differences".into(),
        kind,
        shapes,
        columns: vec![],
    });
    to_metres(&mut read, place);
    let mut read = read.layers.remove(0);
    let n = read.shapes.len();
    read.columns.push(("shade".into(), Column::Row(vec![0; n])));
    let mut layer = projected(Layer::new(0, dataset(read, place.system()?)));
    let classes = colors
        .iter()
        .enumerate()
        .map(|(i, c)| (i as f64, c.to_array()))
        .collect();
    layer.renderer = legend::classified("shade", 0., &classes, if cells { 1. } else { 4. });
    // Warm the extent cache here, before the window clones the layer.
    layer.extent();
    Ok(layer)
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

/// Lines of a model where [`rows`] draws them: the coordinates are the same to the last digit.
pub fn on_map(
    lines: &[Vec<[f64; 2]>],
    crs: Option<&str>,
    place: &Place,
) -> Result<Vec<Vec<Coord>>, String> {
    let mut shapes = layers::Shapes::default();
    for line in lines {
        shapes.push([line.iter().copied()]);
    }
    let mut read = Layers::default();
    read.layers.push(layers::Layer {
        name: String::new(),
        kind: LayerKind::Lines,
        columns: Vec::new(),
        shapes,
    });
    let system = crs.map_or_else(|| place.system(), Crs::parse)?;
    to_metres(&mut read, place);
    let layer = projected(Layer::new(0, dataset(read.layers.remove(0), system)));
    let drawn = layer
        .projected_cache()
        .iter()
        .map(|line| match line.as_deref() {
            Some(Geometry::Line(parts)) => parts.concat(),
            _ => Vec::new(),
        });
    Ok(drawn.collect())
}

/// RustGIS takes a drawing's own coordinates as metres.
fn to_metres(read: &mut Layers, place: &Place) {
    if !place.placed && place.unit == "ft" {
        read.scale(METRES_PER_FOOT);
    }
}

/// A file's layers as rows below `file`, which is the file's own. RAS Mapper has the geometry
/// that results were computed with below those results.
pub fn rows(mut read: Layers, parts: &[Part], file: &Row, place: &Place) -> Result<Drawn, String> {
    // On a map with places on the ground, a file that states its own system is drawn with that.
    let crs = read.crs.take();
    let own = crs.as_deref().filter(|_| place.placed);
    let crs = own.and_then(|crs| map::on_the_ground(crs).ok());
    let own = crs.as_deref().and_then(|crs| Crs::parse(crs).ok());
    let system = own.map_or_else(|| place.system(), Ok)?;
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
    to_metres(&mut read, place);
    let metres = match system {
        _ if !place.placed => 1.0,
        // A degree of latitude.
        _ if system.is_geographic() => 111_320.0,
        _ => system.metres_per_unit(),
    };
    let areas = std::mem::take(&mut read.areas);
    let part = |name: &str| parts.iter().find(|p| p.name == name);
    let row = |level: usize, name: &str| Row {
        level,
        key: format!("{}|{name}", file.key),
        kind: file.kind,
        crs: crs.clone(),
        name: name.into(),
        on: part(name).is_none_or(|p| p.on),
        open: true,
        areas: areas.clone(),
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

#[cfg(test)]
#[test]
fn cells_are_drawn_from_the_same_scale_whatever_the_unit_of_the_heights_is() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/data");
    let scale = |unit: &str| {
        let read = layers::read(&data.join("places-metric.hdf")).unwrap();
        let place = Place {
            placed: true,
            crs: "EPSG:26916".into(),
            unit: unit.into(),
        };
        let drawn = rows(read, &[], &Row::default(), &place).unwrap();
        let cells = drawn.rows.iter().find(|r| r.name == CELL_FACES).unwrap();
        cells.layers[0].min_scale.unwrap()
    };
    // The coordinates of this system are in metres.
    assert_eq!(scale("ft"), scale("m"));
}

#[cfg(test)]
#[test]
fn a_shapefile_is_drawn_with_the_coordinate_system_of_its_prj_file() {
    let dir = std::env::temp_dir().join(format!("ras-gui-shapefile-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("line.shp");
    let projection = path.with_extension("prj");
    let place = Place {
        placed: true,
        crs: "EPSG:2965".into(),
        unit: "ft".into(),
    };
    let write = |system: u16, line: &[[f64; 2]]| {
        let crs = Crs::Epsg(system);
        let data = dataset(crate::tests::line_layer("Line", line), crs);
        let (parts, _) = rustgis_engine::data::io::shapefile_parts_in(&data, crs).unwrap();
        for (ending, bytes) in parts {
            std::fs::write(path.with_extension(ending.trim_start_matches('.')), bytes).unwrap();
        }
    };
    let read = || file(&path, "Line", None, &place).unwrap();
    let near = |a: Extent, b: Extent, by: f64| {
        let sides = |e: Extent| [e.min_x, e.min_y, e.max_x, e.max_y];
        let mut sides = sides(a).into_iter().zip(sides(b));
        assert!(sides.all(|(a, b)| (a - b).abs() < by), "{a:?}, {b:?}");
    };
    // One line in the project's feet, in metres and in degrees.
    let feet = [[404000., 1799900.], [405000., 1801000.]];
    let metres = [[636631.4139, 4450042.2429], [636931.1013, 4450382.0153]];
    let degrees = [[-85.394931355, 40.189651880], [-85.391339794, 40.192662994]];
    write(2965, &feet);
    let right = read().extent;
    for (system, line, small) in [
        (2965, feet, 1e-6),
        (26916, metres, 1e-6),
        (4326, degrees, 1e-9),
    ] {
        write(system, &line);
        let drawn = read();
        assert!(drawn.notes.is_empty(), "{system}: {:?}", drawn.notes);
        near(drawn.extent, right, 1e-6);
        let own = Extent::new(line[0][0], line[0][1], line[1][0], line[1][1]);
        near(drawn.native, own, small);
        let named = Crs::parse(&drawn.crs.unwrap()).unwrap();
        assert_eq!(named, Crs::parse(&format!("EPSG:{system}")).unwrap());
    }
    // As ArcGIS writes a system with heights, and with a mark for the encoding.
    write(26916, &metres);
    let utm = std::fs::read_to_string(&projection).unwrap();
    let heights = r#"VERTCS["NAVD_1988",VDATUM["North_American_Vertical_Datum_1988"],PARAMETER["Vertical_Shift",0.0],PARAMETER["Direction",1.0],UNIT["Meter",1.0]]"#;
    for text in [
        format!("{utm},{heights}"),
        format!("\u{feff}{utm}"),
        "\u{feff}26916".into(),
    ] {
        std::fs::write(&projection, &text).unwrap();
        let drawn = read();
        assert!(drawn.notes.is_empty(), "{text}: {:?}", drawn.notes);
        near(drawn.extent, right, 1e-6);
        let named = drawn.crs.unwrap();
        assert!(!named.contains('\u{feff}') && !named.contains("VERTCS"));
    }
    // One that doesn't say how it fits today's coordinates.
    let old = r#"PROJCS["Survey",GEOGCS["Old",DATUM["Unknown to us",SPHEROID["Clarke_1866",6378206.4,294.9786982]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["False_Easting",500000.0],PARAMETER["False_Northing",0.0],PARAMETER["Central_Meridian",-87.0],PARAMETER["Scale_Factor",0.9996],PARAMETER["Latitude_Of_Origin",0.0],UNIT["Meter",1.0]]"#;
    std::fs::write(&projection, old).unwrap();
    let drawn = read();
    assert_eq!(drawn.notes.len(), 1, "{:?}", drawn.notes);
    assert!(drawn.notes[0].contains("off by up to a few hundred metres"));
    near(drawn.extent, right, 0.01);
    // One that names no system that can be used is drawn with the project's, and says so.
    write(2965, &feet);
    let nowhere = "names a coordinate system without a place on a map of the Earth";
    for (text, why) in [
        (Some(r#"LOCAL_CS["Local",UNIT["metre",1]]"#), nowhere),
        (Some("ENGINEERING"), nowhere),
        (Some("EPSG:4978"), nowhere),
        (
            Some(
                r#"GEOGCS["Mars 2000",DATUM["D_Mars_2000",SPHEROID["Mars_2000_IAU_IAG",3396190.0,169.8944472236118]],PRIMEM["Reference_Meridian",0.0],UNIT["Degree",0.0174532925199433]]"#,
            ),
            nowhere,
        ),
        (
            Some("EPSG:4326"),
            "names a coordinate system that the shapefile's numbers don't fit",
        ),
        (None, "is missing"),
        (Some(" "), "is empty"),
        (
            Some("nonsense"),
            "names a coordinate system this program doesn't know",
        ),
    ] {
        match text {
            Some(text) => std::fs::write(&projection, text).unwrap(),
            None => std::fs::remove_file(&projection).unwrap(),
        }
        let drawn = read();
        let said = format!(
            "line.prj {why}. The layer is drawn with the project's coordinate system, so it can \
             lie in the wrong place."
        );
        assert_eq!(drawn.notes, [said]);
        near(drawn.extent, right, 1e-6);
        near(
            drawn.native,
            Extent::new(404000., 1799900., 405000., 1801000.),
            1e-6,
        );
        assert_eq!(drawn.crs, None);
    }
    // Most of its points decide whether the numbers fit, and those of the Pacific may count on
    // beyond 180 degrees.
    let points = |system: u16, points: &[[f64; 2]]| {
        let crs = Crs::Epsg(system);
        let mut layer = crate::tests::line_layer("Line", &[]);
        layer.kind = LayerKind::Points;
        layer.shapes = Default::default();
        for point in points {
            layer.shapes.push([[*point]]);
        }
        let data = dataset(layer, crs);
        let (parts, _) = rustgis_engine::data::io::shapefile_parts_in(&data, crs).unwrap();
        for (ending, bytes) in parts {
            std::fs::write(path.with_extension(ending.trim_start_matches('.')), bytes).unwrap();
        }
    };
    let [a, b] = degrees;
    for wrong in [[999., 999.], [-9999., -9999.]] {
        points(4326, &[a, b, a, b, wrong]);
        let drawn = read();
        assert!(drawn.notes.is_empty(), "{:?}", drawn.notes);
        assert!(drawn.extent.contains(Coord::new(a[0], a[1])));
    }
    // Also in a file with a single shape.
    let [middle, wrong] = [[-85.393, 40.191], [-9999., -9999.]];
    write(4326, &[a, middle, wrong, b]);
    let drawn = read();
    assert!(drawn.notes.is_empty(), "{:?}", drawn.notes);
    points(4326, &[[179.5, 51.], [181., 52.], [220., 58.]]);
    let drawn = read();
    assert!(drawn.notes.is_empty(), "{:?}", drawn.notes);
    near(drawn.extent, Extent::new(179.5, 51., 220., 58.), 1e-6);
    points(2965, &[feet[0], [0., 0.], feet[1]]);
    std::fs::write(&projection, "EPSG:4326").unwrap();
    assert_eq!(read().notes.len(), 1);
    // Numbers that are no place in either system.
    for system in [26916, 3857] {
        points(26916, &[[1e12, 1e12], [-1e12, 1e12]]);
        std::fs::write(&projection, format!("EPSG:{system}")).unwrap();
        let refused = file(&path, "Line", None, &place).err().unwrap();
        assert!(refused.contains("don't fit the project's"), "{refused}");
    }
    write(2965, &feet);
    std::fs::write(&projection, "EPSG:4326").unwrap();
    // The project's own system doesn't fit either.
    let place = Place {
        crs: "EPSG:4326".into(),
        ..place
    };
    let refused = file(&path, "Line", None, &place).err().unwrap();
    assert!(refused.contains("don't fit the project's"), "{refused}");
    crate::tests::remove(&dir);
}

/// Whether a layer lies on the Earth. A few wrong points in it say nothing about the coordinate
/// system, so it goes by most points of its first shapes.
fn lands(layer: &Layer) -> bool {
    let data = &layer.dataset;
    let Ok(to) = data.lonlat_conversion() else {
        return false;
    };
    // Files about the Pacific count on beyond 180 degrees.
    let on_earth = |c: Coord| (-180.5..=360.5).contains(&c.x) && (-90.5..=90.5).contains(&c.y);
    let (mut all, mut landed) = (0, 0);
    for shape in data
        .features
        .rows()
        .filter_map(|row| row.geometry())
        .take(1000)
    {
        shape.for_each_coord(|c| all += usize::from(c.is_finite()));
        if let Some(there) = Dataset::converted_to_lonlat(&to, &shape) {
            there.for_each_coord(|c| landed += usize::from(on_earth(c)));
        }
    }
    if all > 0 {
        return landed * 2 >= all;
    }
    // Of a large file, only what is in view is read.
    let e = layer.extent();
    let corners = [Coord::new(e.min_x, e.min_y), Coord::new(e.max_x, e.max_y)];
    e.is_empty() || corners.into_iter().all(on_earth)
}

/// Reads a shapefile. It is drawn with the coordinate system its `.prj` file names. When that names
/// none that can be used, it is drawn with the project's, and the layer says so.
pub fn file(path: &Path, name: &str, pen: Option<Pen>, place: &Place) -> Result<Drawn, String> {
    let add = |crs: &str| -> Result<(Vec<Layer>, bool), String> {
        let mut s = Session::new(Project::default());
        // RustGIS takes a system it is given in place of the one in the `.prj` file.
        let source = json!({"path": path, "name": name, "crs": crs, "zoom": false});
        s.run("layer.addData", &source)?;
        let layers = std::mem::take(&mut s.project.map_mut().layers);
        let fits = layers.iter().all(lands);
        Ok((layers, fits))
    };
    let projection = path.with_extension("prj");
    let mut own = mapper::projection(&projection).and_then(|text| map::on_the_ground(&text));
    let mut layers = Vec::new();
    if let Ok(crs) = &own {
        let (read, fits) = add(crs)?;
        if fits {
            layers = read;
        } else {
            own = Err("names a coordinate system that the shapefile's numbers don't fit".into());
        }
    }
    let file = projection.file_name().unwrap_or_default();
    let file = file.to_string_lossy();
    let mut out = Drawn::default();
    if let Err(why) = &own {
        out.notes.push(format!(
            "{file} {why}. The layer is drawn with the project's coordinate system, so it can lie \
             in the wrong place."
        ));
        let (read, fits) = add(&place.crs)?;
        layers = read;
        if !fits {
            return Err(format!(
                "{file} {why}, and the shapefile's numbers don't fit the project's coordinate \
                 system either"
            ));
        }
    }
    let own = own.ok();
    let crs = own.as_deref().unwrap_or(&place.crs);
    if own.is_some() && Crs::parse(crs).is_ok_and(Crs::lacks_datum_shift) {
        out.notes.push(format!(
            "{file} doesn't say how its coordinate system fits today's. The layer can be off by up \
             to a few hundred metres."
        ));
    }
    if let [layer] = layers.as_slice() {
        let data = &layer.dataset;
        // In the file's own numbers only when they are kept as they were read, and all of them.
        let kept = Crs::parse(crs).is_ok_and(|crs| crs == data.coord_crs());
        if kept && !data.windowed && !data.crs_incomplete {
            out.native = data.extent();
        }
    }
    out.crs = own;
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

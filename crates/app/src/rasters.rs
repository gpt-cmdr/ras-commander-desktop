//! Terrains and classifications as RustGIS draws them. Reading one, its statistics and its style
//! take seconds for a large terrain, so nothing here runs on the window's thread.

use crate::legend::{self, Legend};
use crate::map::{METRES_PER_FOOT, Place};
use crate::overlay;
use crate::tree::Drawn;
use eframe::egui::Color32;
use ras_gui_core::mapper::{self, Class, Color, Pixels};
use rustgis_engine::cmd::raster::add_raster;
use rustgis_engine::geom::{Coord, Extent};
use rustgis_engine::map::color::{CustomRamp, RampKind};
use rustgis_engine::map::raster::RasterLayer;
use rustgis_engine::map::{RasterRenderer, Rgba};
use rustgis_engine::{Project, Session};
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;

/// How opaque a class is that RAS Mapper has given no colour.
const CLASS_OPACITY: u8 = 128;

/// Reads a terrain, for RAS Mapper's colours by elevation or, without any, for its usual ones.
pub fn terrain(
    path: &Path,
    name: &str,
    colors: &[(f64, Color)],
    place: &Place,
) -> Result<Drawn, String> {
    let raster = mapper::terrain(path)?;
    let mut s = Session::new(Project::default());
    let mut notes = add(&mut s, &raster, name, place)?;
    notes.extend(raster.note);
    let layers = &s.project.map().layers;
    let pixels = layers
        .iter()
        .filter_map(|l| l.raster.as_ref()?.data.as_ref());
    let bands = pixels.filter_map(|r| r.preview_ok("the ends of a color ramp").bands.first());
    let (low, high) = bands.fold((f64::MAX, f64::MIN), |(low, high), b| {
        (low.min(b.stats.min), high.max(b.stats.max))
    });
    let ends = colors.first().zip(colors.last());
    let stops = match ends.is_some_and(|(a, b)| a.0 < b.0) {
        true => colors.to_vec(),
        false => legend::over(&legend::TERRAIN, (low, high.max(low + 1.0))),
    };
    let ids: Vec<u32> = layers.iter().map(|l| l.id).collect();
    for id in ids {
        shade(&mut s, id, name, &stops, place)?;
    }
    Ok(drawn(s, raster.crs, notes, Legend::Ramp(stops)))
}

/// Reads a land cover, soils or infiltration layer.
pub fn classes(
    path: &Path,
    name: &str,
    colors: &HashMap<i64, Color>,
    place: &Place,
) -> Result<Drawn, String> {
    let raster = mapper::classification(path, colors)?;
    let mut s = Session::new(Project::default());
    let mut notes = add(&mut s, &raster, name, place)?;
    notes.extend(raster.note);
    let ids: Vec<u32> = s.project.map().layers.iter().map(|l| l.id).collect();
    let mut list = Vec::new();
    for id in ids {
        list = class_colors(&mut s, id, &raster.classes)?;
    }
    Ok(drawn(s, raster.crs, notes, Legend::Classes(list)))
}

fn grid_bounds(w: f64, h: f64, world: impl Fn(f64, f64) -> Coord) -> Extent {
    let mut bounds = Extent::from_points(world(0., 0.), world(w, h));
    bounds.expand(world(w, 0.));
    bounds.expand(world(0., h));
    bounds
}

#[test]
fn turned_grid_includes_every_corner() {
    let bounds = grid_bounds(2., 2., |x, y| Coord::new(x - y, x + y));
    assert_eq!(bounds, Extent::new(-2., 0., 2., 4.));
}

fn drawn(mut s: Session, mut crs: Option<String>, notes: Vec<String>, legend: Legend) -> Drawn {
    let map = s.project.map_mut();
    // A mosaic may have tiles in different systems. Never combine their raw coordinates.
    let mut native = Extent::EMPTY;
    let mut system = None;
    let mut declared = false;
    let mut full = true;
    for layer in &map.layers {
        let Some(r) = layer.raster.as_ref().and_then(|l| l.data.as_ref()) else {
            native = Extent::EMPTY;
            system = None;
            break;
        };
        let r = r.preview_ok("the grid's outside edges");
        declared |= !r.crs_given;
        if r.crs_assumed || !r.georeferenced || system.is_some_and(|c| c != r.crs) {
            native = Extent::EMPTY;
            system = None;
            break;
        }
        full &= r.overview.is_none();
        system = Some(r.crs);
        let t = r.transform;
        native = native.union(&grid_bounds(
            f64::from(r.width),
            f64::from(r.height),
            |x, y| t.to_world(x, y),
        ));
    }
    // The grid coordinates belong to the tiles, even if the terrain names another system.
    crs = system
        .filter(|_| declared || crs.is_some())
        .map(|system| system.code());
    if !full {
        native = Extent::EMPTY;
    }
    Drawn {
        crs,
        native,
        extent: map.full_extent(),
        layers: std::mem::take(&mut map.layers),
        notes,
        legend: Some(legend),
        ..Drawn::default()
    }
}

/// Puts a raster's pixels in a session, and says what is drawn differently from RAS Mapper.
fn add(
    s: &mut Session,
    raster: &mapper::Raster,
    name: &str,
    place: &Place,
) -> Result<Vec<String>, String> {
    let crs = raster.crs.as_deref().unwrap_or(&place.crs);
    match &raster.pixels {
        // Each lands over the one before it.
        Pixels::Files(files) => {
            for file in files.iter().rev() {
                let source = json!({"path": file, "qgisStyle": false, "name": name,
                                    "crs": crs, "zoom": false});
                s.run("layer.addData", &source)?;
            }
            Ok(Vec::new())
        }
        Pixels::Combined {
            first,
            second,
            classes,
        } => {
            let (pixels, notes) = overlay::combine(first, second, classes, crs)?;
            // It is never saved, so there is no file to keep with it.
            let layer = RasterLayer::from_written(pixels, "classes.tif", Vec::new());
            add_raster(s, name, layer)?;
            Ok(notes)
        }
    }
}

fn shade(
    s: &mut Session,
    id: u32,
    name: &str,
    stops: &[(f64, Color)],
    place: &Place,
) -> Result<(), String> {
    let (low, high) = (stops[0].0, stops[stops.len() - 1].0);
    let color = |(v, [r, g, b, _]): &(f64, Color)| {
        let part = (v - low) / (high - low);
        (Some(part), Rgba([*r, *g, *b, u8::MAX]))
    };
    let stops = stops.iter().map(color).collect();
    let ramp = CustomRamp::new(&format!("{name} elevations"), RampKind::Sequential, stops)?;
    // Heights are in the model's unit, and RustGIS measures the ground in metres.
    let z = if place.unit == "ft" {
        METRES_PER_FOOT
    } else {
        1.0
    };
    let style = json!({"layer": id, "type": "shadedRelief", "zFactor": z, "balanced": true,
                       "ramp": ramp.name()});
    // The layer keeps its own copy.
    s.project.ramps = vec![ramp];
    s.run("raster.symbology", &style)?;
    let stretch = json!({"layer": id, "type": "custom", "min": low, "max": high});
    s.run("raster.stretch", &stretch).map(|_| ())
}

/// Gives each class its colour, and returns the colours with the names of the classes.
fn class_colors(
    s: &mut Session,
    id: u32,
    classes: &[Class],
) -> Result<Vec<(Color32, String)>, String> {
    s.run("raster.symbology", &json!({"layer": id, "type": "unique"}))?;
    let by_id: HashMap<i64, &Class> = classes.iter().map(|c| (c.id, c)).collect();
    let layer = s.project.map_mut().layer_mut(id);
    let raster = layer.and_then(|l| l.raster.as_mut());
    let Some(RasterRenderer::UniqueValues { values, .. }) = raster.map(|r| &mut r.style.renderer)
    else {
        return Err("its classes could not be coloured".into());
    };
    let mut list = Vec::new();
    for (value, color) in values {
        let class = by_id.get(&(*value as i64));
        color.0[3] = CLASS_OPACITY;
        match class {
            Some(c) if c.name == "NoData" => {
                color.0[3] = 0;
                continue;
            }
            Some(Class { color: Some(c), .. }) => *color = Rgba(*c),
            _ => {}
        }
        let text = match class {
            Some(c) if c.detail.is_empty() => c.name.clone(),
            Some(c) => format!("{} ({})", c.name, c.detail),
            None => format!("{value} (not in the layer's table)"),
        };
        let [r, g, b, a] = color.0;
        list.push((Color32::from_rgba_unmultiplied(r, g, b, a), text));
    }
    Ok(list)
}

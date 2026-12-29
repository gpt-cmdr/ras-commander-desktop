//! Terrains and classifications as RustGIS draws them. Reading one, its statistics and its style
//! take seconds for a large terrain, so nothing here runs on the window's thread.

use crate::map::METRES_PER_FOOT;
use crate::overlay;
use ras_gui_core::mapper::{Class, Color, Pixels, Raster, Style};
use rustgis_engine::cmd::raster::add_raster;
use rustgis_engine::map::color::{CustomRamp, RampKind};
use rustgis_engine::map::raster::RasterLayer;
use rustgis_engine::map::{Layer, RasterRenderer, Rgba};
use rustgis_engine::{Project, Session};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Percent. The street map stays readable through the terrain.
const TERRAIN_TRANSPARENCY: u8 = 35;
/// How opaque a class is that RAS Mapper has given no colour.
const CLASS_OPACITY: u8 = 128;

/// One raster's layers, ready to be put on a map.
pub struct Drawn {
    /// The one on top first.
    pub layers: Vec<Layer>,
    /// What is drawn differently from RAS Mapper.
    pub notes: Vec<String>,
}

/// Reads and styles a raster. `crs` is the map's system, for one that states none, and `unit` the
/// model's length unit.
pub fn read(raster: &Raster, crs: &str, unit: &str) -> Result<Drawn, String> {
    let crs = raster.crs.as_deref().unwrap_or(crs);
    let mut notes = Vec::new();
    let mut s = Session::new(Project::default());
    match raster.pixels.as_ref()? {
        // Each lands over the one before it.
        Pixels::Files(files) => {
            for file in files.iter().rev() {
                let source = json!({"path": file, "qgisStyle": false, "name": raster.name,
                                    "crs": crs, "zoom": false});
                let added = s.run("layer.addData", &source)?;
                style(&mut s, &added["layer"], raster, unit)?;
            }
        }
        Pixels::Combined {
            first,
            second,
            classes,
        } => {
            let (pixels, said) = overlay::combine(first, second, classes, crs)?;
            notes = said;
            // It is never saved, so there is no file to keep with it.
            let layer = RasterLayer::from_written(pixels, "classes.tif", Vec::new());
            let added = add_raster(&mut s, &raster.name, layer)?;
            style(&mut s, &added["layer"], raster, unit)?;
        }
    }
    Ok(Drawn {
        layers: std::mem::take(&mut s.project.map_mut().layers),
        notes,
    })
}

fn style(s: &mut Session, id: &Value, raster: &Raster, unit: &str) -> Result<(), String> {
    match &raster.style {
        Style::Terrain { colors } => terrain(s, id, &raster.name, colors, unit),
        Style::Classes(classes) => class_colors(s, id, classes),
    }
}

fn terrain(
    s: &mut Session,
    id: &Value,
    name: &str,
    colors: &[(f64, Color)],
    unit: &str,
) -> Result<(), String> {
    // Heights are in the model's unit, and RustGIS measures the ground in metres.
    let z = if unit == "ft" { METRES_PER_FOOT } else { 1.0 };
    let mut style = json!({"layer": id, "type": "shadedRelief", "zFactor": z, "balanced": true});
    let range = colors.first().zip(colors.last()).map(|(a, b)| (a.0, b.0));
    if let Some((low, high)) = range.filter(|(low, high)| high > low) {
        let stops = colors
            .iter()
            .map(|(v, [r, g, b, _])| (Some((v - low) / (high - low)), Rgba([*r, *g, *b, u8::MAX])))
            .collect();
        let ramp = CustomRamp::new(&format!("{name} elevations"), RampKind::Sequential, stops)?;
        style["ramp"] = json!(ramp.name());
        // The layer keeps its own copy.
        s.project.ramps = vec![ramp];
        s.run("raster.symbology", &style)?;
        let stretch = json!({"layer": id, "type": "custom", "min": low, "max": high});
        s.run("raster.stretch", &stretch)?;
    } else {
        s.run("raster.symbology", &style)?;
    }
    let see_through = json!({"layer": id, "value": TERRAIN_TRANSPARENCY});
    s.run("layer.transparency", &see_through).map(|_| ())
}

fn class_colors(s: &mut Session, id: &Value, classes: &[Class]) -> Result<(), String> {
    s.run("raster.symbology", &json!({"layer": id, "type": "unique"}))?;
    let by_id: HashMap<i64, &Class> = classes.iter().map(|c| (c.id, c)).collect();
    let layer = id.as_u64().and_then(|id| u32::try_from(id).ok());
    let renderer = layer
        .and_then(|id| s.project.map_mut().layer_mut(id)?.raster.as_mut())
        .map(|r| &mut r.style.renderer);
    let Some(RasterRenderer::UniqueValues { values, .. }) = renderer else {
        return Err("its classes could not be coloured".into());
    };
    for (value, color) in values {
        let class = by_id.get(&(*value as i64));
        color.0[3] = CLASS_OPACITY;
        match class {
            Some(c) if c.name == "NoData" => color.0[3] = 0,
            Some(Class { color: Some(c), .. }) => *color = Rgba(*c),
            _ => {}
        }
    }
    Ok(())
}

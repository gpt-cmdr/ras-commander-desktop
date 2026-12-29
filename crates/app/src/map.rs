//! The RustGIS map, embedded: RustGIS holds the layers and draws them, and this program only gives
//! it data through its commands.

use crate::{Job, overlay};
use base64::Engine as _;
use eframe::{egui, egui_wgpu};
use ras_gui_core::layers::{LayerKind, Layers};
use ras_gui_core::mapper::{Class, Mapper, Pixels, Raster, Style};
use rustgis_engine::map::color::{CustomRamp, RampKind};
use rustgis_engine::map::{RasterRenderer, Renderer, Rgba};
use rustgis_engine::{Project, Session};
use rustgis_ui_egui::RustGisApp;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;

const STREETS: &str = "https://tile.openstreetmap.org/{z}/{x}/{y}.png";
/// RustGIS's name for a drawing in its own coordinates.
const LOCAL: &str = "ENGINEERING";
/// Percent. The street map stays readable through the terrain.
const TERRAIN_TRANSPARENCY: u8 = 35;
const METRES_PER_FOOT: f64 = 0.3048;
const STREETS_NAME: &str = "OpenStreetMap";

/// Colour, lower bound and upper bound.
pub type DepthClass = (egui::Color32, f64, f64);

/// A layer of lines, regions, points or cells.
pub struct Vector {
    pub name: String,
    pub on: bool,
    /// The colour of its lines or points, when it has only one.
    pub color: Option<egui::Color32>,
    id: Value,
}

/// A combined raster's file and notes, once made.
type Made = Result<(Vec<u8>, Vec<String>), String>;

/// A terrain or classification layer. Its pixels are read when it is first turned on.
pub struct Picture {
    pub raster: Raster,
    /// Whether the geometry on the map was made with it.
    pub used: bool,
    pub on: bool,
    pub problem: Option<String>,
    pub notes: Vec<String>,
    /// RustGIS's layers, the one on top first.
    ids: Vec<Value>,
    job: Option<Job<Made>>,
}

impl Picture {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

pub struct Map {
    gis: RustGisApp,
    pub vectors: Vec<Vector>,
    pub pictures: Vec<Picture>,
    /// What the user has turned on or off, kept when other results are shown.
    chosen: HashMap<String, bool>,
    /// The model's coordinate system and length unit.
    crs: String,
    unit: String,
    /// West, south, east and north of the model, without its rasters.
    model: [f64; 4],
    /// The file whose layers are shown.
    pub shown: Option<PathBuf>,
    pub notes: Vec<String>,
    /// Whether the street map is wanted. It is drawn when the layers have a real position.
    pub streets: bool,
    /// Whether the layers have a real position.
    pub placed: bool,
    /// Frames left in which to zoom to the layers: the map's size is known only once drawn.
    fit: u8,
}

fn new_gis() -> RustGisApp {
    let mut gis = RustGisApp::new(Session::new(Project::default()));
    // Commands run on the window's own thread.
    gis.session.in_place_wait = false;
    gis.session.on_window_thread = true;
    // This program lays out the window, so RustGIS leaves out its view tabs. It never calls this
    // function: `map_view` is drawn directly.
    gis.chrome = Some(|_, _| {});
    gis
}

impl Default for Map {
    fn default() -> Self {
        Self {
            gis: new_gis(),
            vectors: Vec::new(),
            pictures: Vec::new(),
            chosen: HashMap::new(),
            crs: String::new(),
            unit: String::new(),
            model: [0.0; 4],
            shown: None,
            notes: Vec::new(),
            streets: true,
            placed: false,
            fit: 0,
        }
    }
}

/// How opaque a class is that RAS Mapper has given no colour.
const CLASS_OPACITY: u8 = 128;

/// The last part of a path as HEC-RAS writes it, without case.
fn file_name(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.to_lowercase()
}

/// Layers can share a name, so the file tells them apart.
fn picture_key(r: &Raster) -> String {
    format!("{} | {}", r.name, r.path.display())
}

const MESH_COLOR: &str = "#7A8793";

fn single_color(name: &str, kind: LayerKind) -> Option<egui::Color32> {
    let color = match kind {
        LayerKind::CellResults => return None,
        LayerKind::Cells | LayerKind::AreaOutline => MESH_COLOR,
        LayerKind::Lines | LayerKind::Polygons | LayerKind::Points => line_color(name),
    };
    egui::Color32::from_hex(color).ok()
}

/// Which of the project's rasters a geometry names, by its path as HEC-RAS writes it. A project that
/// was moved keeps the end of the path. The name alone is enough only when one raster has it.
pub(crate) fn named(source: &str, rasters: &[Raster]) -> Vec<usize> {
    let clean = |p: &str| p.replace('\\', "/").to_lowercase();
    let source = clean(source);
    let end = source.trim_start_matches("./");
    if end.is_empty() {
        return Vec::new();
    }
    let paths = rasters.iter().map(|r| clean(&r.path.to_string_lossy()));
    let paths: Vec<String> = paths.collect();
    let find = |same: &dyn Fn(&str) -> bool| -> Vec<usize> {
        let all = paths.iter().enumerate();
        all.filter(|(_, p)| same(p)).map(|(i, _)| i).collect()
    };
    let exact = find(&|p| p == end || p.ends_with(&format!("/{end}")));
    if !exact.is_empty() {
        return exact;
    }
    let by_name = find(&|p| file_name(p) == file_name(end));
    if by_name.len() == 1 {
        by_name
    } else {
        Vec::new()
    }
}

pub fn line_color(name: &str) -> &'static str {
    match name {
        "Cross sections" => "#2E8B57",
        "River centerlines" => "#1F5FBF",
        "2D flow area perimeters" => "#334155",
        "Storage areas" => "#0E7490",
        "Structures" => "#111827",
        "Breaklines" => "#DC2626",
        "Refinement regions" => "#9333EA",
        "Manning's n regions" => "#65A30D",
        "Infiltration regions" => "#0891B2",
        "Percent impervious regions" => "#64748B",
        "Bank lines" => "#E11D48",
        "Edge lines" => "#16A34A",
        "Flow paths" => "#38BDF8",
        "Reference lines" | "Reference points" => "#CA8A04",
        "Computation points" => "#475569",
        _ => "#C2410C",
    }
}

impl Map {
    /// RustGIS's own per-frame work, with the graphics card it may draw on.
    pub fn logic(&mut self, ctx: &egui::Context, render: Option<egui_wgpu::RenderState>) {
        self.gis.set_render_state(render);
        if ctx.input(|i| i.viewport().close_requested()) {
            // RustGIS holds the window open to ask about its unsaved project. There is nothing of
            // the user's in it, and this window does not draw the question.
            self.gis.session.mark_saved();
        }
        self.gis.logic(ctx);
        for i in 0..self.pictures.len() {
            let Some(job) = &mut self.pictures[i].job else {
                continue;
            };
            job.poll();
            if let Some(Job::Ready(made)) =
                self.pictures[i].job.take_if(|j| matches!(j, Job::Ready(_)))
            {
                let added = made.and_then(|(file, notes)| {
                    self.pictures[i].notes.extend(notes);
                    let data = base64::engine::general_purpose::STANDARD.encode(file);
                    let source = json!({"fileName": "classes.tif", "data": data});
                    self.add_raster(i, "layer.addDataBytes", source)
                });
                self.added(i, added);
            }
        }
    }

    fn run(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.gis.session.run(id, &params)
    }

    /// Replaces the map's layers. `crs` is used when the file states none, then the projection file
    /// the project names for RAS Mapper. With none of them, the layers are drawn
    /// as a drawing without a place on the ground: a position is never guessed.
    /// `unit` is the model's length unit, which the scale bar uses.
    pub fn show(
        &mut self,
        file: PathBuf,
        mut layers: Layers,
        mapper: Mapper,
        crs: &str,
        unit: &str,
    ) -> Result<(), String> {
        let stated = layers
            .crs
            .clone()
            .or_else(|| Some(crs.trim().to_owned()).filter(|c| !c.is_empty()))
            .or(mapper.crs);
        self.placed = stated.is_some();
        let crs = stated.unwrap_or_else(|| LOCAL.into());
        self.run("project.new", json!({}))?;
        self.shown = None;
        self.vectors.clear();
        self.pictures.clear();
        self.crs.clone_from(&crs);
        self.unit = unit.into();
        self.gis.ui.measurement_imperial = unit == "ft";
        if !self.placed && unit == "ft" {
            // RustGIS takes a drawing's own coordinates as metres.
            layers.scale(METRES_PER_FOOT);
        }
        self.notes = layers.notes;
        self.notes.extend(mapper.notes);
        if !self.placed {
            let scale = match unit {
                "ft" | "m" => "",
                _ => " and the scale bar's units are not meaningful",
            };
            self.notes.push(format!(
                "This file does not say which coordinate system it uses, so it is drawn without \
                 a real position{scale}. If you know the system, enter its EPSG code and press \
                 Apply."
            ));
        }
        if self.streets
            && self.placed
            && let Err(e) = self.set_streets(true)
        {
            self.notes.push(format!("street map: {e}"));
        }
        for layer in &layers.layers {
            let added = self.run(
                "layer.addDataText",
                json!({"fileName": "layer.csv", "text": layer.csv, "name": layer.name,
                       "wkt": "wkt", "crs": crs}),
            );
            let on = self.chosen.get(&layer.name).copied().unwrap_or(true);
            let styled = added.and_then(|a| {
                let id = a["layer"].clone();
                self.style(&layer.name, layer.kind)?;
                self.visible(&id, on)?;
                Ok(Vector {
                    name: layer.name.clone(),
                    on,
                    color: single_color(&layer.name, layer.kind),
                    id,
                })
            });
            match styled {
                Ok(v) => self.vectors.push(v),
                Err(e) => self.notes.push(format!("{}: {e}", layer.name)),
            }
        }
        let e = self.gis.session.project.map().full_extent();
        self.model = [e.min_x, e.min_y, e.max_x, e.max_y];
        let sources = layers.sources.iter();
        let used: Vec<usize> = sources.flat_map(|s| named(s, &mapper.rasters)).collect();
        for (i, raster) in mapper.rasters.into_iter().enumerate() {
            self.pictures.push(Picture {
                used: used.contains(&i),
                problem: raster.pixels.as_ref().err().cloned(),
                notes: raster.note.iter().cloned().collect(),
                raster,
                on: false,
                ids: Vec::new(),
                job: None,
            });
        }
        self.fit = 2;
        self.shown = Some(file);
        Ok(())
    }

    /// Turns on the terrain the plan's geometry was made with, and the rasters the user had turned
    /// on before other results were shown. What the user turned off stays off.
    pub fn restore(&mut self, ctx: &egui::Context) {
        let terrain = self.default_terrain();
        for i in 0..self.pictures.len() {
            let key = picture_key(&self.pictures[i].raster);
            let on = self.chosen.get(&key).copied();
            if on.unwrap_or(terrain == Some(i)) {
                self.turn_picture(i, true, ctx);
            }
        }
    }

    /// The geometry's terrain. When it names none that the project has, the first one turned on in
    /// RAS Mapper, or else the first, with a note that says so.
    pub fn default_terrain(&mut self) -> Option<usize> {
        let terrains = || {
            let all = self.pictures.iter().enumerate();
            all.filter(|(_, p)| p.raster.is_terrain())
        };
        if let Some((i, _)) = terrains().find(|(_, p)| p.used) {
            return Some(i);
        }
        let (i, _) = terrains()
            .find(|(_, p)| p.raster.checked)
            .or_else(|| terrains().next())?;
        self.pictures[i].notes.push(
            "The plan's geometry names no terrain that is in this project, so it may have been \
             made with another one."
                .into(),
        );
        Some(i)
    }

    fn visible(&mut self, id: &Value, on: bool) -> Result<(), String> {
        self.run("layer.visibility", json!({"layer": id, "visible": on}))
            .map(|_| ())
    }

    pub fn show_vector(&mut self, i: usize, on: bool) -> Result<(), String> {
        let id = self.vectors[i].id.clone();
        self.visible(&id, on)?;
        self.vectors[i].on = on;
        self.chosen.insert(self.vectors[i].name.clone(), on);
        Ok(())
    }

    /// Whether a layer that is turned on is still being made.
    pub fn busy(&self) -> bool {
        self.pictures.iter().any(Picture::busy)
    }

    pub fn show_picture(&mut self, i: usize, on: bool, ctx: &egui::Context) {
        self.chosen
            .insert(picture_key(&self.pictures[i].raster), on);
        self.turn_picture(i, on, ctx);
    }

    fn turn_picture(&mut self, i: usize, on: bool, ctx: &egui::Context) {
        let p = &mut self.pictures[i];
        p.on = on;
        if !p.ids.is_empty() {
            for id in p.ids.clone() {
                if let Err(e) = self.visible(&id, on) {
                    self.pictures[i].problem = Some(e);
                }
            }
            return;
        }
        if !on || p.job.is_some() {
            return;
        }
        if !self.placed {
            // Rasters have a place on the ground, and this drawing has none to match.
            p.on = false;
            p.problem = Some("enter the model's coordinate system first".into());
            return;
        }
        p.problem = None;
        match p.raster.pixels.clone() {
            Err(e) => self.added(i, Err(e)),
            Ok(Pixels::Files(files)) => {
                for file in files {
                    let source = json!({"path": file, "qgisStyle": false});
                    if let Err(e) = self.add_raster(i, "layer.addData", source) {
                        return self.added(i, Err(e));
                    }
                }
                self.added(i, Ok(()));
            }
            Ok(Pixels::Combined {
                first,
                second,
                classes,
            }) => {
                let crs = p.raster.crs.clone().unwrap_or_else(|| self.crs.clone());
                p.job = Some(Job::start(ctx, move || {
                    overlay::combine(&first, &second, &classes, &crs)
                }));
            }
        }
    }

    /// Notes how adding a raster ended. One that failed leaves nothing on the map.
    fn added(&mut self, i: usize, result: Result<(), String>) {
        let Err(e) = result else {
            // It can have been turned off while it was being made.
            let on = self.pictures[i].on;
            for id in self.pictures[i].ids.clone() {
                if let Err(e) = self.visible(&id, on) {
                    self.pictures[i].problem = Some(e);
                }
            }
            return;
        };
        for id in std::mem::take(&mut self.pictures[i].ids) {
            // The first problem is the one to show.
            let _ = self.run("layer.remove", json!({"layer": id}));
        }
        self.pictures[i].on = false;
        self.pictures[i].problem = Some(e);
    }

    /// Adds one raster under the model's own layers: classifications over terrains, and each file
    /// of a layer under the one before it.
    fn add_raster(&mut self, i: usize, command: &str, mut source: Value) -> Result<(), String> {
        let raster = self.pictures[i].raster.clone();
        source["name"] = json!(raster.name);
        source["crs"] = json!(raster.crs.as_ref().unwrap_or(&self.crs));
        source["zoom"] = json!(false);
        // Its style needs its values, so this waits for them.
        self.gis.session.in_place_wait = true;
        let done = self.run(command, source).and_then(|added| {
            let id = added["layer"].clone();
            self.pictures[i].ids.push(id.clone());
            let below = self.pictures[i + 1..].iter().map(|p| p.ids.len()).sum();
            let count = self.gis.session.project.map().layers.len();
            let to = count.saturating_sub(1).saturating_sub(below);
            self.run("layer.move", json!({"layer": id, "to": to}))?;
            match &raster.style {
                Style::Terrain { colors } => self.style_terrain(&id, &raster.name, colors),
                Style::Classes(classes) => self.style_classes(&id, classes),
            }
        });
        self.gis.session.in_place_wait = false;
        done
    }

    fn style_terrain(
        &mut self,
        id: &Value,
        name: &str,
        colors: &[(f64, [u8; 4])],
    ) -> Result<(), String> {
        // Heights are in the model's unit, and RustGIS measures the ground in metres.
        let z = if self.unit == "ft" {
            METRES_PER_FOOT
        } else {
            1.0
        };
        let mut style = json!({"layer": id, "type": "shadedRelief", "zFactor": z,
                               "balanced": true});
        let range = colors.first().zip(colors.last()).map(|(a, b)| (a.0, b.0));
        if let Some((low, high)) = range.filter(|(low, high)| high > low) {
            let stops = colors
                .iter()
                .map(|(v, [r, g, b, _])| {
                    (Some((v - low) / (high - low)), Rgba([*r, *g, *b, u8::MAX]))
                })
                .collect();
            let ramp = CustomRamp::new(&format!("{name} elevations"), RampKind::Sequential, stops)?;
            style["ramp"] = json!(ramp.name());
            let ramps = &mut self.gis.session.project.ramps;
            ramps.retain(|r| r.name() != ramp.name());
            ramps.push(ramp);
            self.run("raster.symbology", style)?;
            self.run(
                "raster.stretch",
                json!({"layer": id, "type": "custom", "min": low, "max": high}),
            )?;
        } else {
            self.run("raster.symbology", style)?;
        }
        let see_through = json!({"layer": id, "value": TERRAIN_TRANSPARENCY});
        self.run("layer.transparency", see_through).map(|_| ())
    }

    fn style_classes(&mut self, id: &Value, classes: &[Class]) -> Result<(), String> {
        self.run("raster.symbology", json!({"layer": id, "type": "unique"}))?;
        let by_id: HashMap<i64, &Class> = classes.iter().map(|c| (c.id, c)).collect();
        let layer = id.as_u64().and_then(|id| u32::try_from(id).ok());
        let map = self.gis.session.project.map_mut();
        let renderer = layer
            .and_then(|id| map.layer_mut(id)?.raster.as_mut())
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

    /// The classes a layer's pixels hold, with the colours they are drawn in.
    pub fn classes(&self, picture: &Picture) -> Vec<(egui::Color32, String)> {
        let Style::Classes(classes) = &picture.raster.style else {
            return Vec::new();
        };
        let id = picture.ids.first().and_then(Value::as_u64);
        let layer = id.and_then(|id| self.gis.session.project.map().layer(id as u32));
        let raster = layer.and_then(|l| l.raster.as_ref());
        let Some(RasterRenderer::UniqueValues { values, .. }) = raster.map(|r| &r.style.renderer)
        else {
            return Vec::new();
        };
        values
            .iter()
            .filter(|(_, color)| color.0[3] > 0)
            .map(|(value, Rgba([r, g, b, _]))| {
                let class = classes.iter().find(|c| c.id == *value as i64);
                let text = match class {
                    Some(c) if c.detail.is_empty() => c.name.clone(),
                    Some(c) => format!("{} ({})", c.name, c.detail),
                    None => format!("{value} (not in the layer's table)"),
                };
                (egui::Color32::from_rgb(*r, *g, *b), text)
            })
            .collect()
    }

    fn style(&mut self, name: &str, kind: LayerKind) -> Result<(), String> {
        match kind {
            LayerKind::CellResults => {
                // Dry cells would hide the wet extent under the lowest colour.
                self.run(
                    "layer.definitionQuery",
                    json!({"layer": name, "where": "max_depth > 0"}),
                )?;
                self.run(
                    "layer.symbology",
                    json!({"layer": name, "type": "graduated", "field": "max_depth",
                           "classes": 7, "method": "quantile", "ramp": "Blues"}),
                )?;
                self.run("layer.outline", json!({"layer": name, "width": 0}))?;
            }
            LayerKind::Cells | LayerKind::AreaOutline => {
                self.run("layer.noFill", json!({"layer": name}))?;
                self.run(
                    "layer.outline",
                    json!({"layer": name, "color": MESH_COLOR, "width": 0.5}),
                )?;
            }
            LayerKind::Lines => {
                self.run(
                    "layer.color",
                    json!({"layer": name, "color": line_color(name)}),
                )?;
            }
            LayerKind::Polygons => {
                self.run("layer.noFill", json!({"layer": name}))?;
                self.run(
                    "layer.outline",
                    json!({"layer": name, "color": line_color(name), "width": 1.5}),
                )?;
            }
            LayerKind::Points => {
                self.run("layer.marker", json!({"layer": name, "size": 3}))?;
                self.run(
                    "layer.color",
                    json!({"layer": name, "color": line_color(name)}),
                )?;
                self.run("layer.outline", json!({"layer": name, "width": 0}))?;
            }
        }
        Ok(())
    }

    /// Takes everything off the map.
    pub fn clear(&mut self) -> Result<(), String> {
        self.shown = None;
        self.vectors.clear();
        self.pictures.clear();
        self.notes.clear();
        self.run("project.new", json!({})).map(|_| ())
    }

    /// Street tiles come from openstreetmap.org: the requests show that server which area is
    /// being looked at.
    pub fn set_streets(&mut self, on: bool) -> Result<(), String> {
        if on {
            self.run(
                "map.addTiles",
                json!({"url": STREETS, "kind": "raster", "name": STREETS_NAME, "maxZoom": 19,
                       "attribution": "© OpenStreetMap contributors"}),
            )?;
        } else {
            self.run("map.removeTiles", json!({"name": STREETS_NAME}))?;
        }
        self.streets = on;
        Ok(())
    }

    /// Zooms to the model. A terrain can reach far beyond it.
    pub fn zoom_full(&mut self) -> Result<(), String> {
        let extent = self.model;
        if extent[0] < extent[2] && extent[1] < extent[3] {
            self.run("map.zoomToExtent", json!({"extent": extent}))
        } else {
            self.run("map.zoomFull", json!({}))
        }
        .map(|_| ())
    }

    /// The whole map as a PNG image.
    pub fn picture(&mut self) -> Result<Vec<u8>, String> {
        self.zoom_full()?;
        rustgis_engine::cmd::share::map_png(&mut self.gis.session, None, None, Some(96.0))
    }

    /// Per depth layer, its name and classes. Every 2D flow area
    /// has its own classes.
    pub fn depth_classes(&self) -> Vec<(String, Vec<DepthClass>)> {
        let mut layers = Vec::new();
        for l in &self.gis.session.project.map().layers {
            let Renderer::Graduated {
                breaks,
                symbols,
                min,
                ..
            } = &l.renderer
            else {
                continue;
            };
            if !l.visible {
                continue;
            }
            let mut low = *min;
            let mut classes = Vec::new();
            for (high, symbol) in breaks.iter().zip(symbols) {
                let [r, g, b, a] = symbol.fill.0;
                let color = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
                classes.push((color, low, *high));
                low = *high;
            }
            layers.push((l.name.clone(), classes));
        }
        layers
    }

    pub fn view(&mut self, ui: &mut egui::Ui) {
        self.gis.map_view(ui);
        if self.fit > 0 {
            self.fit -= 1;
            if let Err(e) = self.zoom_full() {
                self.notes.push(e);
            }
            ui.ctx().request_repaint();
        }
    }

    #[cfg(test)]
    pub(crate) fn layer_names(&self) -> Vec<String> {
        self.gis
            .session
            .project
            .maps
            .iter()
            .flat_map(|m| m.layers.iter().map(|l| l.name.clone()))
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn scale_bar_in_feet(&self) -> bool {
        self.gis.ui.measurement_imperial
    }

    /// West, south, east and north of every layer, in degrees.
    #[cfg(test)]
    pub(crate) fn extent(&self) -> [f64; 4] {
        let e = self.gis.session.project.map().full_extent();
        [e.min_x, e.min_y, e.max_x, e.max_y]
    }
}

//! The RustGIS map, embedded: RustGIS holds the layers and draws them, and this program only gives
//! it data through its commands.

use crate::{Job, overlay};
use base64::Engine as _;
use eframe::{egui, egui_wgpu};
use ras_gui_core::layers::{Column, Layer, LayerKind, Layers};
use ras_gui_core::mapper::{Class, Mapper, Pixels, Raster, Style};
use rustgis_engine::cmd::layer::add_dataset;
use rustgis_engine::data::raster::Crs;
use rustgis_engine::data::{Dataset, Feature, Field, FieldType, Geometry, GeometryType, value};
use rustgis_engine::geom::Coord;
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
    /// RustGIS's layer, once it is on the map.
    id: Option<Value>,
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
    /// Frames left before the layers are put on the map ([`Map::land`]).
    fit: u8,
    /// The layers for `vectors`, until they are on the map.
    waiting: Vec<rustgis_engine::map::Layer>,
}

/// How many frames are drawn without the new layers. RustGIS draws a change to a map away from the
/// window's thread, but the first picture of a map on it, which takes seconds for a large mesh. The
/// map's size, which zooming needs, is known only once drawn, so the first two zoom.
const EMPTY_FRAMES: u8 = 4;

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
            waiting: Vec::new(),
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
        LayerKind::Cells => MESH_COLOR,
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

/// What a map's layers are made with.
pub struct Wish {
    crs: String,
    unit: String,
}

/// A map's layers, ready to be shown.
pub struct Prepared {
    vectors: Vec<Vector>,
    /// RustGIS's layers for `vectors`.
    layers: Vec<rustgis_engine::map::Layer>,
    rasters: Vec<Raster>,
    sources: Vec<String>,
    model: [f64; 4],
    crs: String,
    unit: String,
    placed: bool,
    notes: Vec<String>,
}

fn run(s: &mut Session, id: &str, params: Value) -> Result<Value, String> {
    s.run(id, &params)
}

/// A layer as RustGIS keeps it, with its values typed: RustGIS would take a column of text that
/// begins with blanks for text.
fn dataset(layer: Layer, crs: Crs) -> Dataset {
    let kind = match layer.kind {
        LayerKind::Points => GeometryType::Point,
        LayerKind::Lines => GeometryType::Polyline,
        LayerKind::CellResults | LayerKind::Cells | LayerKind::Polygons => GeometryType::Polygon,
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
    let rows = layer
        .shapes
        .iter()
        .enumerate()
        .map(|(i, mut parts)| Feature {
            id: i as u64 + 1,
            geometry: match kind {
                GeometryType::Point => parts
                    .next()
                    .and_then(<[_]>::first)
                    .map(|[x, y]| Geometry::Point(Coord { x: *x, y: *y })),
                GeometryType::Polyline => Some(Geometry::Line(parts.map(line).collect())),
                _ => Some(Geometry::Polygon(vec![parts.map(line).collect()])),
            },
            attrs: layer
                .columns
                .iter()
                .map(|(_, c)| match c {
                    Column::Text(v) => value::Value::Text(v[i].clone()),
                    Column::Number(v) => v[i].map_or(value::Value::Null, value::Value::Float),
                    Column::Row(v) => value::Value::Int(v[i]),
                })
                .collect(),
        });
    data.features = rows.collect();
    data
}

/// Cells and their points are drawn once a cell is this many pixels wide. Smaller ones would only
/// cover the map in one colour.
const CELL_PIXELS: f64 = 3.0;
const POINT_PIXELS: f64 = 6.0;
/// At the 96 pixels per inch that map scales are given for.
const METRES_PER_PIXEL: f64 = 0.0254 / 96.0;

/// The middle width of a mesh's cells, from a thousand of them.
fn cell_size(mesh: &Layer) -> Option<f64> {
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

/// Makes the map's layers from a file's. This can take seconds for a large model, so it runs away
/// from the window's thread. The wish's coordinate system is used when the file states none, then the
/// projection file the project names for RAS Mapper. With none of them, the layers are drawn as a
/// drawing without a place on the ground: a position is never guessed. The wish's unit is the
/// model's length unit, which the scale bar uses.
pub fn make(mut layers: Layers, mapper: Mapper, wish: Wish) -> Result<Prepared, String> {
    let stated = layers
        .crs
        .take()
        .or_else(|| Some(wish.crs).filter(|c| !c.is_empty()))
        .or(mapper.crs);
    let placed = stated.is_some();
    let crs = stated.unwrap_or_else(|| LOCAL.into());
    let system = if placed {
        Crs::parse(&crs)?
    } else {
        Crs::Engineering
    };
    if !placed && wish.unit == "ft" {
        // RustGIS takes a drawing's own coordinates as metres.
        layers.scale(METRES_PER_FOOT);
    }
    let mut notes = layers.notes;
    notes.extend(mapper.notes);
    if !placed {
        let scale = match wish.unit.as_str() {
            "ft" | "m" => "",
            _ => " and the scale bar's units are not meaningful",
        };
        notes.push(format!(
            "This file does not say which coordinate system it uses, so it is drawn without \
             a real position{scale}. If you know the system, enter its EPSG code and press \
             Apply."
        ));
    }
    let metres = if placed && wish.unit == "ft" {
        METRES_PER_FOOT
    } else {
        1.0
    };
    let mesh = |l: &&Layer| matches!(l.kind, LayerKind::Cells | LayerKind::CellResults);
    let sizes = layers.layers.iter().filter(mesh);
    let size = sizes.filter_map(cell_size).reduce(f64::min);
    let mut session = Session::new(Project::default());
    let mut vectors = Vec::new();
    for layer in layers.layers {
        let (name, kind) = (layer.name.clone(), layer.kind);
        let pixels = match kind {
            LayerKind::Cells => CELL_PIXELS,
            LayerKind::Points if name == "Computation points" => POINT_PIXELS,
            _ => 0.0,
        };
        let id = add_dataset(&mut session, dataset(layer, system));
        match style(&mut session, &name, kind) {
            Ok(()) => {
                if let Some(size) = size.filter(|_| pixels > 0.0)
                    && let Some(layer) = session.project.map_mut().layer_mut(id)
                {
                    layer.min_scale = Some(size * metres / pixels / METRES_PER_PIXEL);
                }
                vectors.push(Vector {
                    color: single_color(&name, kind),
                    name,
                    on: true,
                    id: None,
                });
            }
            Err(e) => {
                notes.push(format!("{name}: {e}"));
                run(&mut session, "layer.remove", json!({"layer": id}))?;
            }
        }
    }
    let map = session.project.map_mut();
    let e = map.full_extent();
    // RustGIS keeps each layer's places on the map and takes them again when it draws the layer.
    let (flat, key) = (map.flat(), map.projection.code());
    for layer in &mut map.layers {
        layer.projected_in(&flat, &key);
    }
    // The one on top is first.
    let layers_made: Vec<_> = std::mem::take(&mut map.layers).into_iter().rev().collect();
    Ok(Prepared {
        model: [e.min_x, e.min_y, e.max_x, e.max_y],
        layers: layers_made,
        vectors,
        rasters: mapper.rasters,
        sources: layers.sources,
        crs,
        unit: wish.unit,
        placed,
        notes,
    })
}

fn style(s: &mut Session, name: &str, kind: LayerKind) -> Result<(), String> {
    match kind {
        LayerKind::CellResults => {
            // Dry cells would hide the wet extent under the lowest colour.
            run(
                s,
                "layer.definitionQuery",
                json!({"layer": name, "where": "max_depth > 0"}),
            )?;
            run(
                s,
                "layer.symbology",
                json!({"layer": name, "type": "graduated", "field": "max_depth",
                       "classes": 7, "method": "quantile", "ramp": "Blues"}),
            )?;
            run(s, "layer.outline", json!({"layer": name, "width": 0}))?;
        }
        LayerKind::Cells => {
            run(s, "layer.noFill", json!({"layer": name}))?;
            run(
                s,
                "layer.outline",
                json!({"layer": name, "color": MESH_COLOR, "width": 0.5}),
            )?;
        }
        LayerKind::Lines => {
            run(
                s,
                "layer.color",
                json!({"layer": name, "color": line_color(name)}),
            )?;
        }
        LayerKind::Polygons => {
            run(s, "layer.noFill", json!({"layer": name}))?;
            run(
                s,
                "layer.outline",
                json!({"layer": name, "color": line_color(name), "width": 1.5}),
            )?;
        }
        LayerKind::Points => {
            run(s, "layer.marker", json!({"layer": name, "size": 3}))?;
            run(
                s,
                "layer.color",
                json!({"layer": name, "color": line_color(name)}),
            )?;
            run(s, "layer.outline", json!({"layer": name, "width": 0}))?;
        }
    }
    Ok(())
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

    /// What the layers are to be made with, for [`make`].
    pub fn wish(&self, crs: &str, unit: &str) -> Wish {
        Wish {
            crs: crs.trim().into(),
            unit: unit.into(),
        }
    }

    /// Replaces the map's layers with those [`make`] made.
    pub fn show(&mut self, file: PathBuf, made: Prepared) -> Result<(), String> {
        self.clear()?;
        self.placed = made.placed;
        self.crs = made.crs;
        self.unit = made.unit;
        self.gis.ui.measurement_imperial = self.unit == "ft";
        self.notes = made.notes;
        self.vectors = made.vectors;
        self.model = made.model;
        for v in &mut self.vectors {
            // It can have been turned off while the layers were made.
            v.on = self.chosen.get(&v.name).copied().unwrap_or(true);
        }
        self.waiting = made.layers;
        if self.streets
            && self.placed
            && let Err(e) = self.set_streets(true)
        {
            self.notes.push(format!("street map: {e}"));
        }
        let sources = made.sources.iter();
        let used: Vec<usize> = sources.flat_map(|s| named(s, &made.rasters)).collect();
        for (i, raster) in made.rasters.into_iter().enumerate() {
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
        self.fit = EMPTY_FRAMES;
        self.shown = Some(file);
        Ok(())
    }

    /// Puts the layers that [`Map::show`] was given on the map.
    pub(crate) fn land(&mut self) {
        self.fit = 0;
        let map = self.gis.session.project.map_mut();
        for (v, mut layer) in self.vectors.iter_mut().zip(self.waiting.drain(..)) {
            layer.visible = v.on;
            v.id = Some(json!(map.add_layer(layer)));
        }
    }

    /// Whether this layer is on but not drawn, because its cells are too small at this scale.
    pub fn too_small(&self, i: usize) -> bool {
        let map = self.gis.session.project.map();
        let id = self.vectors[i].id.as_ref().and_then(Value::as_u64);
        id.and_then(|id| map.layer(u32::try_from(id).ok()?))
            .is_some_and(|l| l.min_scale.is_some_and(|m| map.scale() > m))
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
        if let Some(id) = self.vectors[i].id.clone() {
            self.visible(&id, on)?;
        }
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

    /// Takes everything off the map.
    pub fn clear(&mut self) -> Result<(), String> {
        self.shown = None;
        self.vectors.clear();
        self.pictures.clear();
        self.notes.clear();
        // Freeing a large mesh takes a while.
        let old = std::mem::take(&mut self.gis.session.project);
        let waiting = std::mem::take(&mut self.waiting);
        std::thread::spawn(move || drop((old, waiting)));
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
        self.land();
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
            if self.fit > 1
                && let Err(e) = self.zoom_full()
            {
                self.notes.push(e);
            }
            if self.fit == 0 {
                self.land();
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

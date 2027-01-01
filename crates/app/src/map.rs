//! The RustGIS map, embedded: RustGIS holds the layers and draws them, and this program only gives
//! it data and says what shows.

use crate::legend::{self, Ramp};
use crate::tree::{self, Drawn, Files, Row};
use crate::{Job, shapes};
use eframe::{egui, egui_wgpu};
use ras_gui_core::layers::{self, Layers};
use ras_gui_core::mapper::{self, Colors, Mapper, What};
use ras_gui_core::tables;
use rustgis_engine::cmd::share::map_png;
use rustgis_engine::data::value::ValueRef;
use rustgis_engine::data::{Dataset, Geometry, raster::Crs};
use rustgis_engine::geom::{Coord, Extent};
use rustgis_engine::map::{Camera, Layer};
use rustgis_engine::render::{clip_near, tile_fetch_error};
use rustgis_engine::{Project, Session, Tool};
use rustgis_ui_egui::RustGisApp;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(not(test))]
const STREETS: &str = "https://tile.openstreetmap.org/{z}/{x}/{y}.png";
/// Tests ask nobody.
#[cfg(test)]
const STREETS: &str = "http://127.0.0.1:9/{z}/{x}/{y}.png";
/// RustGIS's name for a drawing in its own coordinates.
const LOCAL: &str = "ENGINEERING";
pub(crate) const METRES_PER_FOOT: f64 = 0.3048;
const STREETS_NAME: &str = "OpenStreetMap";
pub(crate) const STREETS_CREDIT: &str = "© OpenStreetMap contributors";
const SWITCHED_OFF: &str = "all its layers are switched off in the window, so a picture would not \
                            show it. Ask the person at the window to switch one on";
const UNSEEN: &str = "nothing of it can be seen in a picture of the whole model: the layers that are \
                      switched on are transparent, too fine or covered there, or have no values. \
                      Ask the person at the window to switch another one on";
const UNPLACED: &str = "enter the model's coordinate system first";

const SECTIONS: &str = "Cross Sections";
const STORAGE: &str = "Storage Areas";
pub(crate) const MARK: egui::Color32 = egui::Color32::from_rgb(200, 0, 140);

/// Colour, lower bound and upper bound.
pub type DepthClass = (egui::Color32, f64, f64);

/// Where a map's layers are, and what they are measured in.
#[derive(Clone, Default)]
pub struct Place {
    pub crs: String,
    /// The model's length unit.
    pub unit: String,
    /// Whether the layers have a real position. Without one they are a drawing.
    pub placed: bool,
}

impl Place {
    pub fn system(&self) -> Result<Crs, String> {
        if !self.placed {
            return Ok(Crs::Engineering);
        }
        Crs::parse(&self.crs).and_then(|crs| match nowhere(crs) {
            false => Ok(crs),
            true => Err(format!("{} {NOWHERE}", self.crs)),
        })
    }
}

/// Whether a system's numbers are no places on a map of the Earth. RustGIS reads such systems, and
/// would draw their layers off the coast of Africa.
fn nowhere(crs: Crs) -> bool {
    crs == Crs::Engineering || crs.is_geocentric() || crs.is_planetary()
}

const NOWHERE: &str = "names a coordinate system without a place on a map of the Earth";

/// The coordinate system in the text of a projection file, as a text that RustGIS reads, or what is
/// wrong with it.
pub fn on_the_ground(text: &str) -> Result<String, String> {
    use rustgis_engine::data::raster::wkt;
    // Some begin with a mark for the encoding.
    let text = text.trim_start_matches('\u{feff}').trim();
    let (crs, text) = match Crs::parse(text) {
        Ok(crs) => (crs, text.to_owned()),
        // ArcGIS writes a system for heights behind it.
        Err(_) => match wkt::read_wkt_noted(text) {
            Ok((crs, _)) => (crs, crs.definition_or_code()),
            Err(_) => return Err("names a coordinate system this program doesn't know".into()),
        },
    };
    if nowhere(crs) {
        return Err(NOWHERE.into());
    }
    Ok(text)
}

/// What the user has chosen for a layer.
#[derive(Clone, Default)]
struct Choice {
    on: Option<bool>,
    open: Option<bool>,
    transparency: Option<u8>,
    /// Whether the layer was in the list. What is chosen for its like after that is not for it.
    seen: bool,
}

/// A picture of a file's layers and what lies around them, still to be drawn. A layer that is
/// named here is switched on and drawn at that scale. Another one can lie over it.
pub struct Picture {
    /// The file's layers. The one on top is first.
    pub layers: Vec<String>,
    /// The other layers, such as a terrain, with their group.
    pub around: Vec<String>,
    /// Other geometries and results that are switched on in the window and not in the picture,
    /// each with its file. Two can have the same name.
    pub left_out: Vec<(String, PathBuf)>,
    /// What the layers in the picture say about themselves, each with its name.
    pub notes: Vec<String>,
    /// The name of the file's depths and their colours, if they are among its layers.
    pub depths: Option<(String, Vec<DepthClass>)>,
    own: Vec<u32>,
    session: Session,
    /// [`Map::fetch`].
    fetch: Arc<AtomicBool>,
}

impl Picture {
    /// The PNG image. This can take seconds, so it is not for the window's thread.
    pub fn draw(self) -> Result<Vec<u8>, String> {
        let png = |of: &mut Session| map_png(of, None, None, Some(96.0));
        let mut whole = self.session;
        // A layer that is switched on can have no values, or lie below another one. Only a picture
        // without the file tells whether anything of it is seen. The street map stays out of both:
        // a tile that arrives between them would pass for the file.
        let mut plain = Session::new(Project::default());
        plain.view_size = whole.view_size;
        *plain.map_mut() = whole.map().clone();
        let streets = !std::mem::take(&mut plain.map_mut().tiles).is_empty();
        let with = png(&mut plain)?;
        hide(&mut plain, &self.own);
        if png(&mut plain)? == with {
            return Err(UNSEEN.into());
        }
        // It can have been turned off while the others were drawn.
        if streets && self.fetch.load(Ordering::Relaxed) {
            png(&mut whole)
        } else {
            Ok(with)
        }
    }
}

/// Where a street map would lie in a picture that is drawn elsewhere, while it is on in the window.
#[derive(Clone)]
pub struct Streets {
    pub place: Place,
    /// [`Map::fetch`].
    fetch: Arc<AtomicBool>,
}

/// A picture of the differences between two results as PNG, with a ring around a point, and whether the
/// street map is in it. This can take seconds, so it is not for the window's thread.
pub fn difference_png(
    layer: Layer,
    ring: Option<Coord>,
    streets: Option<&Streets>,
) -> Result<(Vec<u8>, bool), String> {
    const SIZE: egui::Vec2 = egui::vec2(1000., 620.);
    // Twice as fine as a window, for paper.
    const FINE: f32 = 2.;
    let mut session = Session::new(Project::default());
    session.view_size = (SIZE.x.into(), SIZE.y.into());
    // As in the window.
    let extent = layer.extent().padded(0., 1e-10);
    session.map_mut().add_layer(layer);
    zoom(&mut session, extent)?;
    let draw = |of: &mut Session| map_png(of, None, None, Some(f64::from(96. * FINE)));
    let mut with = streets.is_some_and(|s| s.fetch.load(Ordering::Relaxed));
    if with {
        add_streets(&mut session)?;
    }
    let mut png = draw(&mut session)?;
    if with
        && session
            .map()
            .tiles
            .iter()
            .any(|t| tile_fetch_error(t).is_some())
    {
        session.map_mut().tiles.clear();
        with = false;
        png = draw(&mut session)?;
    }
    let view = View {
        camera: session.map().camera,
        rect: egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE),
        at: egui::Pos2::ZERO,
    };
    let Some(at) = ring.and_then(|p| Some(view.seen(&[p, p]).first()?[0] * FINE)) else {
        return Ok((png, with));
    };
    let failed = "The map's picture could not be changed.";
    let mut image = tiny_skia::Pixmap::decode_png(&png).map_err(|_| failed)?;
    let circle = tiny_skia::PathBuilder::from_circle(at.x, at.y, RING * FINE).ok_or(failed)?;
    for (width, color) in RINGS {
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(color.r(), color.g(), color.b(), 255);
        let stroke = tiny_skia::Stroke {
            width: width * FINE,
            ..Default::default()
        };
        let here = tiny_skia::Transform::identity();
        image.stroke_path(&circle, &paint, &stroke, here, None);
    }
    Ok((image.encode_png().map_err(|_| failed)?, with))
}

/// The ring around the largest difference: its size, and what it is drawn with.
const RING: f32 = 10.;
const RINGS: [(f32, egui::Color32); 2] = [(5., egui::Color32::WHITE), (2.5, MARK)];

fn add_streets(session: &mut Session) -> Result<(), String> {
    let tiles = json!({"url": STREETS, "kind": "raster", "name": STREETS_NAME, "maxZoom": 19,
                       "attribution": STREETS_CREDIT});
    session.run("map.addTiles", &tiles).map(|_| ())
}

fn hide(session: &mut Session, layers: &[u32]) {
    for id in layers {
        if let Some(layer) = session.map_mut().layer_mut(*id) {
            layer.visible = false;
        }
    }
}

/// Where a layer moves among those beside it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Top,
    Up,
    Down,
    Bottom,
}

/// How close to a line on the screen a click counts for it, in points.
pub const REACH: f32 = 6.0;
/// More cells than this within [`REACH`] can't be told apart.
const CROWD: f64 = 24.0;

/// What the map shows, and a point in the window.
#[derive(Clone, Copy)]
pub struct View {
    camera: Camera,
    rect: egui::Rect,
    at: egui::Pos2,
}

impl View {
    /// Where the parts of a line in front of the camera are in the window, from the point.
    fn seen(&self, line: &[Coord]) -> Vec<Vec<egui::Vec2>> {
        let (w, h) = (self.rect.width().into(), self.rect.height().into());
        let at = self.at - self.rect.min;
        let mut parts: Vec<Vec<egui::Vec2>> = Vec::new();
        for ends in line.windows(2) {
            let ends = [ends[0], ends[1]].map(|p| self.camera.ground_px(p));
            // This is for polygons: what comes back after the two ends is the way back.
            let ends = clip_near(&ends, self.camera.near_v(0.0, h));
            let ends = ends.into_iter().take(2).filter_map(|(u, v)| {
                let (x, y) = self.camera.project_raised(u, v, 0.0, w, h)?;
                let (x, y) = (x - f64::from(at.x), y - f64::from(at.y));
                Some(egui::vec2(x as f32, y as f32))
            });
            let [a, b] = ends.collect::<Vec<_>>()[..] else {
                continue;
            };
            match parts.last_mut() {
                Some(part) if part.last() == Some(&a) => part.push(b),
                _ => parts.push(vec![a, b]),
            }
        }
        parts
    }

    fn on_map(&self, up: f32) -> Option<Coord> {
        let (w, h) = (self.rect.width().into(), self.rect.height().into());
        let at = self.at - self.rect.min - egui::vec2(0.0, up);
        self.camera.try_to_map(at.x.into(), at.y.into(), w, h)
    }

    /// How far lines are from the point, in points of the window.
    pub fn distance(&self, lines: &[Vec<Coord>]) -> f32 {
        let parts: Vec<_> = lines.iter().flat_map(|line| self.seen(line)).collect();
        let far = parts.iter().flat_map(|part| part.windows(2)).map(|ends| {
            let (a, along) = (ends[0], ends[1] - ends[0]);
            let part = -a.dot(along) / along.length_sq().max(f32::MIN_POSITIVE);
            (a + part.clamp(0.0, 1.0) * along).length()
        });
        far.fold(f32::INFINITY, f32::min)
    }
}

/// Something with a table that is drawn within [`REACH`] of a click.
#[derive(Clone)]
pub struct Hit {
    pub place: tables::Place,
    pub lines: Vec<Vec<Coord>>,
    /// Whether the click was inside it, or on its edge.
    pub inside: bool,
}

/// What is drawn of the file on the map where it was clicked.
#[derive(Clone)]
pub struct Near {
    pub view: View,
    pub hits: Vec<Hit>,
    /// How many times closer the map must be to tell the cells here apart. If that is more than 1,
    /// they are not among the hits.
    pub closer: f64,
}

pub enum Click {
    One(Near),
    Double,
}

/// The place that is drawn as a row of a layer, by its numbers and names in the file.
fn place_of(row: &Row, data: &Dataset, i: usize) -> Option<tables::Place> {
    let value = |name| Some(data.value(i, data.field_index(name)?));
    let text = |name| match value(name)? {
        ValueRef::Text(text) => Some(text.to_owned()),
        _ => None,
    };
    if row.name == SECTIONS {
        let (river, reach) = (text("river")?, text("reach")?);
        return Some(tables::Place::Section(river, reach, text("station")?));
    }
    if row.name == STORAGE {
        return text("name").map(tables::Place::Storage);
    }
    let ValueRef::Int(number) = value("cell_id")? else {
        return None;
    };
    // Cells that can't be drawn have no row, and the cells of the next area follow.
    let mut end = 0;
    let own = |(_, cells): &&(String, usize)| {
        end += cells;
        i < end
    };
    let (area, _) = row.areas.iter().find(own)?;
    Some(tables::Place::Cell(area.clone(), number as usize))
}

/// The row that draws a place, the other way round.
fn row_of(row: &Row, data: &Dataset, place: &tables::Place) -> Option<usize> {
    let mut all = 0..data.features.len();
    let tables::Place::Cell(area, number) = place else {
        return all.find(|i| place_of(row, data, *i).as_ref() == Some(place));
    };
    let field = data.field_index("cell_id")?;
    let k = row.areas.iter().position(|(name, _)| name == area)?;
    let start: usize = row.areas[..k].iter().map(|(_, cells)| cells).sum();
    // Only cells without a row can be missing before it.
    let mut own = (start..start + row.areas[k].1).take(number + 1);
    own.rfind(|i| matches!(data.value(*i, field), ValueRef::Int(n) if n as usize == *number))
}

/// The lines of a shape on the map.
fn lines_of(shape: &Geometry) -> Vec<Vec<Coord>> {
    match shape {
        Geometry::Line(parts) => parts.clone(),
        Geometry::Polygon(polygons) => polygons.concat(),
        _ => Vec::new(),
    }
}

/// What the map shows of its file, to hold another reading against it away from the window.
pub struct Outlines {
    crs: Option<String>,
    place: Place,
    layers: Vec<(Row, Layer)>,
}

impl Outlines {
    /// The lines a place is drawn with, if it is on the map.
    pub fn of(&self, place: &tables::Place) -> Option<Vec<Vec<Coord>>> {
        self.layers.iter().find_map(|(row, layer)| {
            let i = row_of(row, &layer.dataset, place)?;
            layer.projected_cache().get(i).map(|shape| lines_of(&shape))
        })
    }

    /// Where lines of a file with the same coordinates are drawn.
    pub fn draw(&self, lines: &[tables::Line]) -> Result<Vec<Vec<Coord>>, String> {
        shapes::on_map(lines, self.crs.as_deref(), &self.place)
    }
}

pub struct Map {
    /// The lines around the place whose tables are shown.
    pub mark: Vec<Vec<Coord>>,
    pub pin: Option<Coord>,
    /// Whether what is drawn stays where it is in the window when the map next changes its size.
    pub keep_still: bool,
    /// Where it was clicked last. In a tilted view only this point can stay exactly.
    clicked: egui::Pos2,
    #[cfg(test)]
    pub hold_drawing: bool,
    gis: RustGisApp,
    /// The list of layers.
    pub rows: Vec<Row>,
    /// Kept when other results are shown, by [`Row::key`]. A choice for a layer that every
    /// geometry or plan has is kept by the end of its key too, for those not looked at yet.
    kept: HashMap<String, Choice>,
    /// The order the user gave the rows below a row, by its key.
    order: HashMap<String, Vec<String>>,
    place: Place,
    /// What the file on the map covers. A terrain can reach far beyond it.
    model: Extent,
    /// The file whose layers are shown.
    pub shown: Option<PathBuf>,
    /// The key of its row.
    main: Option<String>,
    pub notes: Vec<String>,
    /// Whether the street map is wanted. It is drawn when the layers have a real position.
    pub streets: bool,
    /// Whether tiles may be asked for, for the pictures that are being drawn elsewhere.
    fetch: Arc<AtomicBool>,
    /// Whether the layers have a real position.
    pub placed: bool,
    /// The colours of [`layers::MAPS`].
    pub ramps: [Ramp; 3],
    /// Whether the user wants to see what the colours mean.
    pub legend: bool,
    /// The row that is being read. One at a time: each can fill much memory.
    reading: Option<(String, Job<Result<Drawn, String>>)>,
    /// Frames left before the layers are put on the map ([`Map::land`]).
    fit: u8,
    /// Whether they leave the user where they are on the map: it showed the same file before.
    stays: bool,
    /// Maps that were replaced ([`Map::free`]).
    old: Vec<Project>,
}

/// How many frames are drawn without the new layers. RustGIS draws a change to a map away from the
/// window's thread, but the first picture of a map on it, which takes seconds for a large mesh. The
/// map's size, which zooming needs, is known only once drawn, so the first two zoom.
const EMPTY_FRAMES: u8 = 4;

fn new_gis() -> RustGisApp {
    let mut gis = RustGisApp::new(Session::new(Project::default()));
    // The map is light in a dark window too: a model's lines are made for a light ground.
    gis.ui.dark_follows_system = false;
    gis.ui.dark = false;
    // The processor draws the map, as RustGIS does by default. Drawing on the graphics card is a
    // beta there. With much of a mesh of 593,000 cells in view it took longer, and its first frame
    // held up the window for 0.2 s.
    gis.map.gpu_enabled = false;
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
            mark: Vec::new(),
            pin: None,
            keep_still: false,
            clicked: egui::Pos2::ZERO,
            #[cfg(test)]
            hold_drawing: false,
            gis: new_gis(),
            rows: Vec::new(),
            kept: HashMap::new(),
            order: HashMap::new(),
            place: Place::default(),
            model: Extent::EMPTY,
            shown: None,
            main: None,
            notes: Vec::new(),
            streets: false,
            fetch: Arc::default(),
            placed: false,
            ramps: Ramp::defaults(false),
            legend: true,
            reading: None,
            fit: 0,
            stays: false,
            old: Vec::new(),
        }
    }
}

/// The part of a row's key that its like in another file has too.
fn like(key: &str) -> &str {
    key.rsplit('|').next().unwrap_or_default()
}

/// Which of the project's rasters a geometry names, by its path as HEC-RAS writes it. A project that
/// was moved keeps the end of the path. The name alone is enough only when one raster has it.
pub(crate) fn named(source: &str, rasters: &[&Path]) -> Vec<usize> {
    let clean = |p: &str| p.replace('\\', "/").to_lowercase();
    let source = clean(source);
    let end = source.trim_start_matches("./");
    if end.is_empty() {
        return Vec::new();
    }
    let paths = rasters.iter().map(|p| clean(&p.to_string_lossy()));
    let paths: Vec<String> = paths.collect();
    let find = |same: &dyn Fn(&str) -> bool| -> Vec<usize> {
        let all = paths.iter().enumerate();
        all.filter(|(_, p)| same(p)).map(|(i, _)| i).collect()
    };
    let exact = find(&|p| p == end || p.ends_with(&format!("/{end}")));
    if !exact.is_empty() {
        return exact;
    }
    let name = |p: &str| p.rsplit('/').next().map(str::to_owned);
    let by_name = find(&|p| name(p) == name(end));
    if by_name.len() == 1 {
        by_name
    } else {
        Vec::new()
    }
}

/// What a map's layers are made with.
#[derive(Default)]
pub struct Wish {
    /// The coordinate system the user has entered.
    pub crs: String,
    pub unit: String,
    pub files: Files,
}

/// A map's layers, ready to be shown.
pub struct Prepared {
    rows: Vec<Row>,
    /// The row of the file on the map.
    main: Option<usize>,
    model: Extent,
    place: Place,
    /// RAS Mapper's colours for [`layers::MAPS`], and whether they go over the data.
    colors: Vec<(usize, Colors, bool)>,
    wse: Option<(f64, f64)>,
    notes: Vec<String>,
}

/// Reads what the map is to show of a file, as long as somebody wants it.
pub fn read(
    file: &Path,
    project: Option<PathBuf>,
    wish: Wish,
    wanted: &dyn Fn() -> bool,
) -> Result<Prepared, String> {
    let mapper = project.map(|p| mapper::read(&p)).unwrap_or_default();
    let any = !file.as_os_str().is_empty();
    let read = any.then(|| layers::read_while(file, wanted)).transpose()?;
    if !wanted() {
        return Err(layers::GIVEN_UP.into());
    }
    make(file, read, mapper, wish)
}

/// Makes the list of layers, and the layers of the file that is to be shown. This can take seconds
/// for a large model, so it runs away from the window's thread. The wish's coordinate system is
/// used when the file states none, then the projection file the project names for RAS Mapper, then
/// that of a terrain or land cover. With none of them, the layers are drawn as a drawing without a
/// place on the ground: a position is never guessed.
pub fn make(
    file: &Path,
    read: Option<Layers>,
    mapper: Mapper,
    wish: Wish,
) -> Result<Prepared, String> {
    let mut read = read.unwrap_or_default();
    let mut notes = mapper.notes.clone();
    let named = mapper.crs.clone();
    // The first that has colours for a map decides for all of them.
    let mut colors: Vec<(usize, Colors, bool)> = Vec::new();
    for item in mapper.groups.iter().flat_map(|g| &g.items) {
        let What::Results(parts) = &item.what else {
            continue;
        };
        for part in parts.iter().filter(|p| !p.colors.is_empty()) {
            let map = layers::MAPS.iter().position(|(name, _)| *name == part.name);
            if let Some(map) = map.filter(|m| !colors.iter().any(|c| c.0 == *m)) {
                colors.push((map, part.colors.clone(), part.stretched));
            }
        }
    }
    let shown = (!file.as_os_str().is_empty()).then_some((file, read.results));
    let (mut rows, main) = tree::list(mapper, &wish.files, shown);
    let sources = std::mem::take(&mut read.sources);
    ground(&mut rows, &sources, shown.is_some());
    let known = |crs: String| on_the_ground(&crs).ok();
    let mut crs = read.crs.clone().and_then(known);
    if crs.is_none() && !wish.crs.trim().is_empty() {
        // A whole text of ArcGIS is too long for a message.
        let typed = match wish.crs.trim() {
            text if text.chars().count() > 40 => "The text",
            text => text,
        };
        crs = Some(on_the_ground(&wish.crs).map_err(|why| format!("{typed} {why}."))?);
    }
    if crs.is_none() {
        match named.map(|text| text.map(|text| on_the_ground(&text))) {
            Ok(None) => {}
            Ok(Some(Ok(text))) => crs = Some(text),
            Ok(Some(Err(why))) => notes.push(format!("The project's projection file {why}.")),
            Err(why) => notes.push(why),
        }
    }
    if crs.is_none()
        && let Some((name, text)) = borrowed(&rows)
    {
        notes.push(format!(
            "The map uses the coordinate system of {name}, because the project has none of its own."
        ));
        crs = Some(text);
    }
    let place = Place {
        placed: crs.is_some(),
        crs: crs.unwrap_or_else(|| LOCAL.into()),
        unit: wish.unit,
    };
    if !place.placed {
        let scale = match place.unit.as_str() {
            "ft" | "m" => "",
            _ => " and the scale bar's units are not meaningful",
        };
        notes.push(format!(
            "The model's coordinate system is not known, so it is drawn without a real \
             position{scale}. Enter its EPSG code, or choose its projection file."
        ));
        for row in &mut rows {
            // They have a place on the ground, and this drawing has none to match.
            let ours = matches!(row.what, None | Some(What::Geometry(_) | What::Results(_)));
            if !ours && !row.dead {
                row.dead = true;
                row.problem = Some(UNPLACED.into());
            }
        }
    }
    let mut out = Prepared {
        rows,
        main,
        model: Extent::EMPTY,
        place,
        colors,
        wse: None,
        notes,
    };
    if let Some(i) = main {
        let row = &mut out.rows[i];
        let parts = match row.what.take() {
            Some(What::Geometry(parts) | What::Results(parts)) => parts,
            _ => Vec::new(),
        };
        let drawn = shapes::rows(read, &parts, row, &out.place)?;
        row.extent = drawn.extent;
        row.native = drawn.native;
        row.crs = drawn.crs;
        out.model = drawn.extent;
        out.wse = drawn.wse;
        out.notes.extend(drawn.notes);
        out.rows.splice(i + 1..i + 1, drawn.rows);
    }
    Ok(out)
}

/// The coordinate system that a terrain or a land cover states in its own file, with that layer's
/// name. One the geometry was made with comes first, then a terrain, then one that is ticked.
fn borrowed(rows: &[Row]) -> Option<(&str, String)> {
    let raster = |r: &&Row| matches!(r.what, Some(What::Terrain(..) | What::Classes(_)));
    let mut rasters: Vec<&Row> = rows.iter().filter(raster).filter(|r| !r.dead).collect();
    let terrain = |r: &Row| matches!(r.what, Some(What::Terrain(..)));
    rasters.sort_by_key(|r| (!r.used, !terrain(r), !r.on));
    rasters.into_iter().find_map(|r| {
        let crs = mapper::system(r.path.as_deref()?)?;
        Some((r.name.as_str(), on_the_ground(&crs).ok()?))
    })
}

/// Reads a projection file, such as the user has chosen.
pub fn projection(path: &Path) -> Result<String, String> {
    let name = tree::file_name(path);
    let text = mapper::projection(path).map_err(|e| format!("{name} {e}."))?;
    on_the_ground(&text).map_err(|_| {
        format!(
            "{name} holds no coordinate system that this program knows. A HEC-RAS project file ends \
             in .prj too."
        )
    })
}

/// Ticks one terrain: the one the geometry was made with. When it names none that the project has,
/// that is the first one ticked in RAS Mapper, or else the first, with a note that says so.
fn ground(rows: &mut [Row], sources: &[String], geometry: bool) {
    let is = |r: &Row| matches!(r.what, Some(What::Terrain(..) | What::Classes(_)));
    let rasters: Vec<usize> = (0..rows.len())
        .filter(|&i| is(&rows[i]) && rows[i].path.is_some())
        .collect();
    let paths = rasters.iter().filter_map(|&i| rows[i].path.as_deref());
    let paths: Vec<&Path> = paths.collect();
    let used = sources.iter().flat_map(|s| named(s, &paths));
    let used: Vec<usize> = used.map(|k| rasters[k]).collect();
    for i in used {
        rows[i].used = true;
        rows[i]
            .hint
            .push_str("\nThe geometry on the map was made with this layer.");
    }
    let terrain = |i: &usize| matches!(rows[*i].what, Some(What::Terrain(..)));
    let terrains: Vec<usize> = rasters.into_iter().filter(terrain).collect();
    let first = |of: fn(&Row) -> bool| terrains.iter().copied().find(|&i| of(&rows[i]));
    let known = first(|r| r.used);
    let Some(i) = known
        .or_else(|| first(|r| r.on && !r.dead))
        .or_else(|| first(|r| !r.dead))
    else {
        return;
    };
    for k in terrains {
        rows[k].on = k == i;
    }
    if known.is_none() && geometry {
        rows[i].notes.push(
            "The plan's geometry names no terrain that is in this project, so it may have been \
             made with another one."
                .into(),
        );
    }
    if let Some(group) = tree::parent(rows, i) {
        rows[group].on = true;
    }
}

fn zoom(session: &mut Session, e: Extent) -> Result<(), String> {
    if e.min_x < e.max_x && e.min_y < e.max_y {
        let extent = [e.min_x, e.min_y, e.max_x, e.max_y];
        let zoomed = session.run("map.zoomToExtent", &json!({"extent": extent}));
        zoomed.map_err(|_| {
            "The map can't show this, because it isn't on the Earth. Check the coordinate system."
                .into()
        })
    } else {
        session.run("map.zoomFull", &json!({}))
    }
    .map(|_| ())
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
        self.free();
        if let Some((_, job)) = &mut self.reading {
            job.poll_doing("Reading a layer for the map");
        }
        if let Some((key, Job::Ready(drawn))) =
            self.reading.take_if(|(_, j)| matches!(j, Job::Ready(_)))
        {
            self.add(&key, drawn);
        }
        if self.reading.is_none()
            && let Some(i) = self.unread()
        {
            let (row, place) = (self.rows[i].clone(), self.place.clone());
            let read = move || tree::read(&row, &place);
            self.reading = Some((self.rows[i].key.clone(), Job::start(ctx, read)));
        }
    }

    fn run(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.gis.session.run(id, &params)
    }

    /// The first row that is to be shown and has not been read.
    fn unread(&self) -> Option<usize> {
        let rows = self.rows.iter().zip(tree::showing(&self.rows));
        let wanted = |(r, on): (&Row, bool)| on && r.what.is_some() && r.problem.is_none();
        rows.map(wanted).position(|w| w)
    }

    /// Where the layers are, and what they are measured in.
    pub fn place(&self) -> &Place {
        &self.place
    }

    /// What a picture needs for the street map, if that is on and the model has a place on it.
    pub fn streets_elsewhere(&self) -> Option<Streets> {
        (self.streets && self.place.placed).then(|| Streets {
            place: self.place.clone(),
            fetch: self.fetch.clone(),
        })
    }

    /// The name of the layer that is being read.
    pub fn reading(&self) -> Option<&str> {
        let row = self.rows.iter().find(|r| self.is_reading(r))?;
        Some(&row.name)
    }

    fn is_reading(&self, row: &Row) -> bool {
        self.reading
            .as_ref()
            .is_some_and(|(key, _)| *key == row.key)
    }

    pub fn drawing(&self) -> bool {
        #[cfg(test)]
        if self.hold_drawing {
            return true;
        }
        self.gis.map.drawing()
    }

    /// Whether a layer that is turned on is still being made.
    pub fn busy(&self) -> bool {
        self.reading.is_some() || self.unread().is_some()
    }

    /// Replaces the map's layers with those [`make`] made.
    pub fn show(&mut self, file: PathBuf, made: Prepared) -> Result<(), String> {
        let other = self.shown.as_ref() != Some(&file);
        let before = self.main.take();
        // Also when the map has not settled since it was read again a moment ago.
        self.stays = !other && self.model == made.model && (self.fit == 0 || self.stays);
        let there = self.gis.session.map().camera;
        self.clear()?;
        if self.stays {
            self.gis.session.map_mut().camera = there;
        }
        self.placed = made.place.placed;
        self.place = made.place;
        self.gis.ui.measurement_imperial = self.place.unit == "ft";
        self.notes = made.notes;
        self.model = made.model;
        self.rows = made.rows;
        self.main = made.main.map(|i| self.rows[i].key.clone());
        if other {
            // The plan that is selected shows, and the one before it does not, however their
            // boxes were left.
            let group = made.main.and_then(|i| tree::parent(&self.rows, i));
            let group = group.map(|i| self.rows[i].key.clone());
            for key in before.iter().chain(&self.main).chain(&group) {
                for key in [like(key), key] {
                    if let Some(choice) = self.kept.get_mut(key) {
                        choice.on = None;
                    }
                }
            }
        }
        let mut rows = std::mem::take(&mut self.rows);
        self.keep(&mut rows);
        self.rows = rows;
        self.sort();
        for (map, colors, stretched) in made.colors {
            self.ramps[map].set(colors, stretched);
        }
        if let Some(range) = made.wse {
            self.ramps[2].fit(range);
        }
        if self.streets
            && self.placed
            && let Err(e) = self.set_streets(true)
        {
            self.notes.push(format!("street map: {e}"));
        }
        self.fit = EMPTY_FRAMES;
        self.shown = Some(file).filter(|f| !f.as_os_str().is_empty());
        Ok(())
    }

    /// Gives rows what the user has chosen for them.
    fn keep(&mut self, rows: &mut [Row]) {
        for row in rows {
            let shared = self.kept.get(like(&row.key)).cloned().unwrap_or_default();
            let own = self.kept.entry(row.key.clone()).or_default();
            if !own.seen {
                // The first time it is in the list, it gets what was chosen for its like.
                own.seen = true;
                own.on = own.on.or(shared.on);
                own.open = own.open.or(shared.open);
                own.transparency = own.transparency.or(shared.transparency);
            }
            row.on = own.on.unwrap_or(row.on);
            row.open = own.open.unwrap_or(row.open);
            row.transparency = own.transparency.unwrap_or(row.transparency);
        }
    }

    fn choose(&mut self, i: usize, set: impl Fn(&mut Choice)) {
        let key = self.rows[i].key.clone();
        for key in [like(&key).to_owned(), key] {
            set(self.kept.entry(key).or_default());
        }
    }

    fn sort(&mut self) {
        for (key, order) in &self.order {
            if let Some(i) = self.rows.iter().position(|r| r.key == *key) {
                tree::sort(&mut self.rows, i, order);
            }
        }
    }

    /// Ticks or unticks a row. Ticking one ticks those above it too, or it would not show.
    pub fn turn(&mut self, i: usize, on: bool) {
        let mut next = Some(i);
        while let Some(k) = next {
            let row = &mut self.rows[k];
            row.on = on;
            if on && !row.dead {
                // It can be tried again.
                row.problem = None;
            }
            self.choose(k, |c| c.on = Some(on));
            next = tree::parent(&self.rows, k).filter(|_| on);
        }
        self.arrange();
    }

    pub fn fold(&mut self, i: usize, open: bool) {
        self.rows[i].open = open;
        self.choose(i, |c| c.open = Some(open));
    }

    pub fn see_through(&mut self, i: usize, percent: u8) {
        self.rows[i].transparency = percent;
        self.choose(i, |c| c.transparency = Some(percent));
        self.arrange();
    }

    /// Where a row could go: its place among the rows beside it, and how many those are.
    pub fn place_of(&self, i: usize) -> Option<(usize, usize)> {
        let beside = tree::children(&self.rows, tree::parent(&self.rows, i)?);
        Some((beside.iter().position(|&k| k == i)?, beside.len()))
    }

    pub fn shift(&mut self, i: usize, to: Move) {
        let Some((parent, (at, n))) = tree::parent(&self.rows, i).zip(self.place_of(i)) else {
            return;
        };
        let beside = tree::children(&self.rows, parent);
        let mut order: Vec<String> = beside.iter().map(|&k| self.rows[k].key.clone()).collect();
        let key = order.remove(at);
        let to = match to {
            Move::Top => 0,
            Move::Up => at.saturating_sub(1),
            Move::Down => (at + 1).min(n - 1),
            Move::Bottom => n - 1,
        };
        order.insert(to, key);
        tree::sort(&mut self.rows, parent, &order);
        self.order.insert(self.rows[parent].key.clone(), order);
        self.arrange();
    }

    /// Takes in what was read for a row.
    pub(crate) fn add(&mut self, key: &str, drawn: Result<Drawn, String>) {
        let Some(i) = self.rows.iter().position(|r| r.key == *key) else {
            return;
        };
        let row = &mut self.rows[i];
        let mut drawn = match drawn {
            Ok(drawn) => drawn,
            Err(e) => {
                row.on = false;
                row.problem = Some(e);
                return;
            }
        };
        row.what = None;
        let folded = self.kept.get(key).is_some_and(|c| c.open == Some(false));
        row.open |= !drawn.rows.is_empty() && !folded;
        row.layers = drawn.layers;
        row.notes.extend(drawn.notes);
        row.color = drawn.color;
        row.legend = drawn.legend;
        row.extent = drawn.extent;
        row.native = drawn.native;
        row.crs = drawn.crs;
        if self.model.is_empty() {
            // There was nothing to zoom to.
            self.model = drawn.extent;
            self.fit = EMPTY_FRAMES;
            self.stays = false;
        }
        if let Some(range) = drawn.wse {
            self.ramps[2].fit(range);
        }
        self.keep(&mut drawn.rows);
        self.rows.splice(i + 1..i + 1, drawn.rows);
        self.sort();
        self.arrange();
    }

    /// Puts the layers that were read on the map.
    pub(crate) fn land(&mut self) {
        self.fit = 0;
        self.arrange();
    }

    /// Makes the map show what the list says: its layers in this order, and those that are ticked.
    fn arrange(&mut self) {
        if self.fit > 0 {
            return;
        }
        let map = self.gis.session.project.map_mut();
        let on: Vec<bool> = tree::showing(&self.rows).collect();
        let mut states = HashMap::new();
        for (row, on) in self.rows.iter_mut().zip(on) {
            for mut layer in row.layers.drain(..) {
                if let Some(m) = row.map {
                    shapes::recolor(&mut layer, m, &self.ramps[m]);
                }
                row.ids.push(map.add_layer(layer));
            }
            for id in &row.ids {
                states.insert(*id, (states.len(), on, row.transparency));
            }
        }
        map.layers.sort_by_key(|l| states.get(&l.id).map(|s| s.0));
        for layer in &mut map.layers {
            if let Some((_, on, transparency)) = states.get(&layer.id) {
                layer.visible = *on;
                layer.transparency = f32::from(*transparency);
            }
        }
        self.redraw();
    }

    /// RustGIS sees a change made without one of its commands by this number.
    fn redraw(&mut self) {
        self.gis.session.revision = self.gis.session.revision.wrapping_add(1);
    }

    /// Whether this layer is on but not drawn, because its cells are too small at this scale.
    pub fn too_small(&self, i: usize) -> bool {
        let map = self.gis.session.project.map();
        let layer = self.rows[i].ids.first().and_then(|id| map.layer(*id));
        layer.is_some_and(|l| l.min_scale.is_some_and(|m| map.scale() > m))
    }

    /// The row whose colours the legend explains: the first one on the map that has any.
    pub fn explained(&self) -> Option<usize> {
        let rows = self.rows.iter().zip(tree::showing(&self.rows));
        let explained = |(r, on): (&Row, bool)| {
            on && !r.ids.is_empty() && (r.map.is_some() || r.legend.is_some())
        };
        rows.map(explained).position(|e| e)
    }

    /// Chooses the range of colours for one of [`layers::MAPS`], or takes that back.
    pub fn choose_range(&mut self, map: usize, range: Option<(f64, f64)>) {
        self.ramps[map].chosen = range;
        let gis = self.gis.session.project.map_mut();
        for row in self.rows.iter().filter(|r| r.map == Some(map)) {
            for id in &row.ids {
                if let Some(layer) = gis.layer_mut(*id) {
                    shapes::recolor(layer, map, &self.ramps[map]);
                }
            }
        }
        self.redraw();
    }

    /// Empties the map for another project, which starts with its own layers turned on. The street
    /// map stays as the user left it: its tiles tell another server where the model is.
    pub fn forget(&mut self, metric: bool) -> Result<(), String> {
        self.kept.clear();
        self.order.clear();
        self.main = None;
        self.ramps = Ramp::defaults(metric);
        self.clear()
    }

    /// Takes everything off the map.
    pub fn clear(&mut self) -> Result<(), String> {
        self.shown = None;
        self.placed = false;
        self.model = Extent::EMPTY;
        self.reading = None;
        self.mark.clear();
        self.notes.clear();
        let mut old = std::mem::take(&mut self.gis.session.project);
        for row in self.rows.drain(..) {
            old.map_mut().layers.extend(row.layers);
        }
        self.old.push(old);
        self.run("project.new", json!({})).map(|_| ())
    }

    /// Frees the maps that were replaced on a thread of their own, which takes a while for a large
    /// mesh. RustGIS can still be drawing one, and would then free it on the window's thread.
    fn free(&mut self) {
        if !self.old.is_empty() && !self.gis.map.drawing() {
            let old = std::mem::take(&mut self.old);
            std::thread::spawn(move || drop(old));
        }
    }

    /// Street tiles come from openstreetmap.org: the requests show that server which area is
    /// being looked at.
    pub fn set_streets(&mut self, on: bool) -> Result<(), String> {
        // There are none while the layers have no real position.
        let there = self.tile_sources() > 0;
        if on && !there {
            add_streets(&mut self.gis.session)?;
        } else if !on && there {
            self.run("map.removeTiles", json!({"name": STREETS_NAME}))?;
        }
        self.fetch.store(on, Ordering::Relaxed);
        self.streets = on;
        Ok(())
    }

    /// Zooms to the model. A terrain can reach far beyond it.
    pub fn zoom_full(&mut self) -> Result<(), String> {
        self.zoom(self.model)
    }

    /// What a row and those below it cover, as far as they were read.
    pub fn extent_of(&self, i: usize) -> Extent {
        let rows = &self.rows[i..tree::end(&self.rows, i)];
        rows.iter()
            .fold(Extent::EMPTY, |all, r| all.union(&r.extent))
    }

    pub fn zoom(&mut self, e: Extent) -> Result<(), String> {
        zoom(&mut self.gis.session, e)
    }

    /// The rows of the file that is on the map.
    fn own(&self) -> Option<Range<usize>> {
        let main = self.main.as_ref()?;
        let i = self.rows.iter().position(|r| r.key == *main)?;
        Some(i..tree::end(&self.rows, i))
    }

    pub fn outlines(&self) -> Outlines {
        let rows = self.own().map_or(&[][..], |own| &self.rows[own]);
        let map = self.gis.session.map();
        let mut layers = Vec::new();
        for row in rows {
            if [shapes::CELL_FACES, SECTIONS, STORAGE].contains(&row.name.as_str()) {
                let there = row.ids.iter().filter_map(|id| map.layer(*id));
                let all = row.layers.iter().chain(there);
                layers.extend(all.map(|layer| (row.clone(), layer.clone())));
            }
        }
        Outlines {
            crs: rows.first().and_then(|r| r.crs.clone()),
            place: self.place.clone(),
            layers,
        }
    }

    /// The view as it is now.
    fn view_from(&self, at: impl Fn(egui::Rect) -> egui::Pos2) -> Option<View> {
        let (rect, _) = self.gis.map.view_rect?;
        Some(View {
            camera: self.gis.session.map().camera,
            rect,
            at: at(rect),
        })
    }

    /// What has a table and is drawn at this point of the window.
    pub fn near(&mut self, at: egui::Pos2) -> Option<Near> {
        self.clicked = at;
        let view = self.view_from(|_| at)?;
        let here = view.on_map(0.0)?;
        // In a tilted view, a point further up is the furthest away.
        let up = view.on_map(REACH)?;
        let reach = (up.x - here.x).hypot(up.y - here.y);
        let rows = &self.rows[self.own()?];
        let map = self.gis.session.project.map_mut();
        let scale = map.scale();
        // The scale from which the cells are drawn. Their depths are drawn at every scale.
        let mesh = rows.iter().find(|r| r.name == shapes::CELL_FACES);
        let drawn = mesh.and_then(|r| map.layer(*r.ids.first()?)?.min_scale);
        let drawn = drawn.map_or(scale, |d| d.min(scale));
        let (mut hits, mut cells) = (Vec::<Hit>::new(), 0);
        for row in rows {
            let is_mesh = row.map.is_some() || row.name == shapes::CELL_FACES;
            if !is_mesh && row.name != SECTIONS && row.name != STORAGE {
                continue;
            }
            for &id in &row.ids {
                let scale = if is_mesh { drawn } else { scale };
                let found = map.hits_at(here, reach, scale, |l| l.id == id, false, 1000);
                let Some(layer) = map.layer(id) else { continue };
                for (_, i) in found {
                    let shape = layer.projected_cache().get(i);
                    let place = place_of(row, &layer.dataset, i);
                    let (Some(shape), Some(place)) = (shape, place) else {
                        continue;
                    };
                    // A cell is drawn once more with each of its results.
                    if hits.iter().any(|h| h.place == place) {
                        continue;
                    }
                    let (inside, lines) = (shape.hit(here, 0.0), lines_of(&shape));
                    let close = row.name != STORAGE && view.distance(&lines) <= REACH;
                    if close || inside {
                        cells += usize::from(is_mesh);
                        hits.push(Hit {
                            place,
                            lines,
                            inside,
                        });
                    }
                }
            }
        }
        let closer = match cells {
            0 => 1.0,
            _ => (scale / drawn).max((cells as f64 / CROWD).sqrt()),
        };
        if closer > 1.0 {
            hits.retain(|h| !matches!(h.place, tables::Place::Cell(..)));
        }
        Some(Near { view, hits, closer })
    }

    /// A picture of the whole model with the file on the map, for an agent. The window goes on
    /// showing what the user looks at. There is no picture without the file on it. Other geometries
    /// and results are left out: nothing in a picture tells whose depths it shows.
    pub fn picture(&mut self) -> Result<Picture, String> {
        let own = self.own().ok_or("nothing is on the map")?;
        let on: Vec<bool> = tree::showing(&self.rows).collect();
        if !own.clone().any(|i| on[i] && self.rows[i].draws()) {
            return Err(match self.rows[own].iter().any(Row::draws) {
                true => SWITCHED_OFF.into(),
                false => "nothing of it can be drawn".into(),
            });
        }
        if self.fit > 0 {
            // New layers get there when the window draws them, and it zooms to them then.
            self.land();
            if !self.stays {
                self.zoom_full()?;
            }
        }
        let mut session = Session::new(Project::default());
        session.view_size = self.gis.session.view_size;
        *session.map_mut() = self.gis.session.map().clone();
        zoom(&mut session, self.model)?;
        let map = session.map();
        let drawn = |id: &u32| {
            let layer = map.layer(*id);
            layer.is_some_and(|l| map.draws_at(l, map.scale()) && l.transparency < 100.0)
        };
        let (mut layers, mut around, mut left_out) = (Vec::new(), Vec::new(), Vec::new());
        let (mut depths, mut ids, mut hidden) = (None, Vec::new(), Vec::new());
        let mut notes = Vec::new();
        let mut group = "";
        // Where the rows of another geometry or result end.
        let mut others = 0;
        for (i, row) in self.rows.iter().enumerate() {
            if row.level == 0 {
                group = &row.name;
            }
            if row.model && !own.contains(&i) {
                others = tree::end(&self.rows, i);
                if (i..others).any(|k| on[k] && self.rows[k].draws()) {
                    let file = row.path.clone().unwrap_or_default();
                    left_out.push((format!("{group}: {}", row.name), file));
                }
            }
            let shows = row.ids.iter().any(drawn);
            if shows && (own.contains(&i) || i >= others) {
                notes.extend(row.notes.iter().map(|n| format!("{}: {n}", row.name)));
            }
            if own.contains(&i) {
                ids.extend(&row.ids);
                if shows {
                    layers.push(row.name.clone());
                    if row.map == Some(0) {
                        depths = Some((row.name.clone(), self.depth_classes()));
                    }
                }
            } else if i < others {
                hidden.extend(&row.ids);
            } else if shows {
                around.push(format!("{group}: {}", row.name));
            }
        }
        hide(&mut session, &hidden);
        Ok(Picture {
            layers,
            around,
            left_out,
            notes,
            depths,
            own: ids,
            session,
            fetch: self.fetch.clone(),
        })
    }

    /// The colours of the depths.
    pub fn depth_classes(&self) -> Vec<DepthClass> {
        let class = |p: &[(f64, [u8; 4])]| {
            let [r, g, b, _] = p[1].1;
            (egui::Color32::from_rgb(r, g, b), p[0].0, p[1].0)
        };
        let stops = legend::labelled(&self.ramps[0].stops());
        stops.windows(2).map(class).collect()
    }

    /// Whether a layer can be drawn only once the model's coordinate system is known.
    pub fn waits_for_a_place(&self) -> bool {
        let mut problems = self.rows.iter().filter_map(|r| r.problem.as_deref());
        problems.any(|p| p == UNPLACED)
    }

    /// Whether there is nothing to draw on the map.
    pub fn empty(&self) -> bool {
        !self.rows.iter().any(Row::draws)
    }

    /// A fresh canvas has no previous texture that RustGIS could reuse while drawing.
    pub fn difference(
        layer: Layer,
        unit: &str,
        camera: Option<Camera>,
        point: Option<[f64; 2]>,
    ) -> Self {
        let mut map = Self {
            // RustGIS gives degrees here. Give a single straight section a nonzero width.
            model: layer.extent().padded(0., 1e-10),
            fit: EMPTY_FRAMES,
            ..Default::default()
        };
        map.place.unit = unit.into();
        let scale = if unit == "ft" { METRES_PER_FOOT } else { 1. };
        map.pin = point.map(|p| Coord::new(p[0] * scale, p[1] * scale));
        map.gis.ui.measurement_imperial = unit == "ft";
        if let Some(camera) = camera {
            map.stays = true;
            map.gis.session.map_mut().camera = camera;
        }
        map.rows.push(Row {
            on: true,
            layers: vec![layer],
            ..Default::default()
        });
        map
    }

    /// A click selects just the shape under it, or the nearest line within reach.
    pub fn difference_view(
        &mut self,
        ui: &mut egui::Ui,
        jump: Option<(&Layer, usize)>,
    ) -> Option<usize> {
        let at = ui
            .ctx()
            .read_response(ui.next_auto_id())
            .filter(egui::Response::clicked)
            .and_then(|r| r.interact_pointer_pos());
        if at.is_some() {
            self.gis.session.tool = Tool::MoveLabel;
        }
        let landing = self.fit == 1;
        self.view(ui);
        if let Some(point) = self.pin {
            if landing
                // Adding a layer to the map clears its projected shapes until the next
                // draw. The worker's copy still has the outline.
                && let Some((layer, i)) = jump
                && let Some(shape) = layer.projected_cache().get(i)
            {
                self.mark = lines_of(&shape);
                self.zoom_to_mark();
                self.gis.session.map_mut().camera.center = point;
                self.mark.clear();
                ui.ctx().request_repaint();
            }
            if let Some(view) = self.view_from(|r| r.min)
                && let Some(p) = view.seen(&[point, point]).first()
            {
                let painter = ui.painter_at(view.rect);
                for (width, color) in RINGS {
                    painter.circle_stroke(view.at + p[0], RING, (width, color));
                }
            }
        }
        let at = at?;
        let view = self.view_from(|_| at)?;
        let here = view.on_map(0.)?;
        let up = view.on_map(REACH)?;
        let reach = (up.x - here.x).hypot(up.y - here.y);
        let map = self.gis.session.map_mut();
        const CROWDED: &str = "The lines are too close to tell apart here. Zoom in.";
        self.notes.retain(|n| n != CROWDED);
        let cells =
            map.layers.first()?.geometry_type() == rustgis_engine::data::GeometryType::Polygon;
        // RustGIS truncates in file order. Never choose a face from a partial list.
        let hits = map.hits_at(
            here,
            if cells { 0. } else { reach },
            map.scale(),
            |_| true,
            false,
            1001,
        );
        if !cells && hits.len() > 1000 {
            self.notes.push(CROWDED.into());
            self.pin = None;
            ui.ctx().request_repaint();
            return None;
        }
        let layer = map.layers.first()?;
        let candidates = hits.into_iter().filter_map(|(_, i)| {
            let shape = layer.projected_cache().get(i)?;
            let distance = match &*shape {
                Geometry::Polygon(_) if shape.hit(here, 0.) => 0.,
                Geometry::Line(lines) => view.distance(lines),
                _ => return None,
            };
            (distance <= REACH).then_some((i, distance))
        });
        let (i, _) = candidates.min_by(|a, b| a.1.total_cmp(&b.1))?;
        self.pin = Some(here);
        Some(i)
    }

    /// Draws the map, and returns how it was clicked.
    pub fn view(&mut self, ui: &mut egui::Ui) -> Option<Click> {
        self.view_with_inset(ui, 0.0)
    }

    /// Draws the map, moving the north arrow below `top_inset` when notices float over the top edge.
    pub fn view_with_inset(&mut self, ui: &mut egui::Ui, top_inset: f32) -> Option<Click> {
        // This is known before the map is drawn.
        let clicked = ui.ctx().read_response(ui.next_auto_id());
        let clicked = clicked.filter(egui::Response::clicked).and_then(|r| {
            if r.double_clicked() {
                return Some(Click::Double);
            }
            self.near(r.interact_pointer_pos()?).map(Click::One)
        });
        let rect = ui.available_rect_before_wrap();
        if self.keep_still
            && let Some(old) = self.view_from(|_| self.clicked)
            && old.rect != rect
        {
            self.keep_still = false;
            if let (Some(was), Some(is)) = (old.on_map(0.0), View { rect, ..old }.on_map(0.0)) {
                let center = &mut self.gis.session.map_mut().camera.center;
                center.x += was.x - is.x;
                center.y += was.y - is.y;
            }
        }
        if matches!(&clicked, Some(Click::One(near)) if !near.hits.is_empty() || near.closer > 1.0)
        {
            // With this tool RustGIS doesn't answer a click with a list of the layer's columns.
            self.gis.session.tool = Tool::MoveLabel;
            self.close_popup();
        }
        let id = ui.next_auto_id();
        let before = ui
            .ctx()
            .graphics(|g| g.get(ui.layer_id()).map_or(0, |l| l.all_entries().len()));
        self.gis.map_view(ui);
        if top_inset > 0.0 {
            shift_north_arrow(ui, rect, before, top_inset);
        }
        // The map would cover half of each edge that is dragged to resize a panel beside it.
        let edge = ui.style().interaction.resize_grab_radius_side;
        ui.interact(rect.shrink(edge), id, egui::Sense::click_and_drag());
        self.gis.session.tool = Tool::Explore;
        self.draw_mark(ui);
        if self.fit > 0 {
            self.fit -= 1;
            if self.fit > 1
                && !self.stays
                && let Err(e) = self.zoom_full()
            {
                self.notes.push(e);
            }
            if self.fit == 0 {
                self.land();
            }
            ui.ctx().request_repaint();
        }
        clicked
    }

    /// Whether RustGIS's own answer to a click is seen. It isn't drawn while the point is outside
    /// the window.
    pub fn popup_is_seen(&self) -> bool {
        let map = self.gis.session.map();
        let (w, h) = self.gis.session.view_size;
        let at = self.gis.map.popup.as_ref();
        let at = at.and_then(|p| map.camera.try_to_screen(map.to_map(p.at)?, w, h));
        at.is_some_and(|(x, y)| (0.0..=w).contains(&x) && (0.0..=h).contains(&y))
    }

    pub fn close_popup(&mut self) {
        self.gis.map.popup = None;
    }

    pub fn zoom_to_mark(&mut self) {
        let mut around = Extent::EMPTY;
        for p in self.mark.iter().flatten() {
            around.expand(*p);
        }
        // A face can lie along an axis, and what is around it is to be seen too. The ends of a
        // section can be one point.
        let more = match around.width().max(around.height()) {
            size if size > 0.01 => size,
            _ => 10.0,
        };
        around.min_x -= more;
        around.min_y -= more;
        around.max_x += more;
        around.max_y += more;
        let (w, h) = self.gis.session.view_size;
        self.gis.session.map_mut().fit_map_extent(&around, w, h);
    }

    fn draw_mark(&self, ui: &egui::Ui) {
        let Some(view) = self.view_from(|rect| rect.min) else {
            return;
        };
        let painter = ui.painter_at(view.rect);
        let parts = self.mark.iter().flat_map(|line| view.seen(line));
        let on_screen = |part: Vec<_>| part.into_iter().map(|p| view.at + p).collect();
        let parts: Vec<Vec<egui::Pos2>> = parts.map(on_screen).collect();
        let around = egui::Rect::from_points(&parts.concat());
        // Seen on dark water, on a street map and on white.
        for (width, color) in [(6.0, egui::Color32::WHITE), (3.0, MARK)] {
            for part in &parts {
                painter.line(part.clone(), egui::Stroke::new(width, color));
            }
            if !parts.is_empty() && around.size().max_elem() < 1.0 {
                painter.circle_filled(around.center(), width, color);
            }
        }
    }

    /// Where a place in the model's coordinates is in the window.
    #[cfg(test)]
    pub(crate) fn seen_at(&self, place: [f64; 2]) -> egui::Pos2 {
        let line = self.outlines().draw(&[vec![place, place]]).unwrap();
        self.on_screen(line[0][0])
    }

    #[cfg(test)]
    fn on_screen(&self, p: Coord) -> egui::Pos2 {
        let view = self.view_from(|rect| rect.min).unwrap();
        view.at + view.seen(&[p, p])[0][0]
    }

    #[cfg(test)]
    pub(crate) fn mark_on_screen(&self) -> egui::Rect {
        let all = self.mark.iter().flatten();
        egui::Rect::from_points(&all.map(|p| self.on_screen(*p)).collect::<Vec<_>>())
    }

    #[cfg(test)]
    pub(crate) fn turn_view(&mut self, bearing: f64, pitch: f64) {
        let camera = &mut self.gis.session.map_mut().camera;
        camera.set_bearing(bearing);
        camera.set_pitch(pitch);
    }

    /// Puts a place in the model's coordinates in the middle, that many times closer.
    #[cfg(test)]
    pub(crate) fn look_at(&mut self, place: [f64; 2], closer: f64) {
        let line = self.outlines().draw(&[vec![place, place]]).unwrap();
        let camera = &mut self.gis.session.map_mut().camera;
        camera.center = line[0][0];
        camera.res /= closer;
    }

    /// Whether a place in the model's coordinates is in front of the camera.
    #[cfg(test)]
    pub(crate) fn in_front(&self, place: [f64; 2]) -> bool {
        let line = self.outlines().draw(&[vec![place, place]]).unwrap();
        let (w, h) = self.gis.session.view_size;
        self.camera().try_to_screen(line[0][0], w, h).is_some()
    }

    #[cfg(test)]
    pub(crate) fn zoom_out(&mut self, by: f64) {
        self.gis.session.map_mut().camera.res *= by;
    }

    #[cfg(test)]
    pub(crate) fn layer_names(&self) -> Vec<String> {
        let maps = self.gis.session.project.maps.iter();
        maps.flat_map(|m| m.layers.iter().map(|l| l.name.clone()))
            .collect()
    }

    /// How many places the map gets tiles from.
    pub(crate) fn tile_sources(&self) -> usize {
        self.gis.session.project.map().tiles.len()
    }

    /// The row with this name.
    #[cfg(test)]
    pub(crate) fn row(&self, name: &str) -> usize {
        let at = self.rows.iter().position(|r| r.name == name);
        at.unwrap_or_else(|| panic!("no {name}"))
    }

    /// Where the user is on the map.
    pub(crate) fn camera(&self) -> Camera {
        self.gis.session.map().camera
    }

    /// Where the map was last drawn.
    pub(crate) fn drawn_at_rect(&self) -> Option<egui::Rect> {
        self.gis.map.view_rect.map(|(r, _)| r)
    }

    /// Where the map was last drawn, and in which frame.
    #[cfg(test)]
    pub(crate) fn drawn_at(&self) -> Option<(egui::Rect, u64)> {
        self.gis.map.view_rect
    }

    #[cfg(test)]
    pub(crate) fn ground_at(&self, at: egui::Pos2) -> Option<[f64; 2]> {
        let c = self.view_from(|_| at)?.on_map(0.0)?;
        Some([c.x, c.y])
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

/// Moves RustGIS's top-left north arrow below floating map notices when room above the scale bar
/// allows, so the arrow stays readable without shrinking the map.
fn shift_north_arrow(ui: &egui::Ui, rect: egui::Rect, start: usize, top_inset: f32) {
    // RustGIS paints the north arrow centered at (rect.min.x + 30, rect.min.y + 34), radius 17.
    let shift = (top_inset + 8.0 - 17.0).max(0.0);
    if shift <= 0.0 || rect.min.y + 51.0 + shift > rect.max.y - 46.0 {
        return;
    }
    let center = egui::pos2(rect.min.x + 30.0, rect.min.y + 34.0);
    let layer = ui.layer_id();
    ui.ctx().graphics_mut(|g| {
        let Some(list) = g.get_mut(layer) else {
            return;
        };
        let found = {
            let entries: Vec<_> = list.all_entries().collect();
            (start..entries.len().saturating_sub(4)).find(|&i| {
                let circle = matches!(
                    &entries[i].shape,
                    egui::Shape::Circle(c)
                        if (c.center - center).length() < 1.0 && (c.radius - 17.0).abs() < 1.0
                );
                let label = matches!(
                    &entries[i + 4].shape,
                    egui::Shape::Text(t) if t.galley.text() == "N"
                );
                circle && label
            })
        };
        if let Some(first) = found {
            let delta = egui::vec2(0.0, shift);
            for k in first..first + 5 {
                list.mutate_shape(egui::layers::ShapeIdx(k), |s| s.shape.translate(delta));
            }
        }
    });
}

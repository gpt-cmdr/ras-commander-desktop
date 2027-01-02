//! The map's layers as RAS Mapper lists them, with the geometries, results and runs of the
//! project that RAS Mapper does not know. [`list`] looks for the files, and [`read`] reads one, so
//! both run away from the window's thread.

use crate::legend::Legend;
use crate::map::Place;
use crate::{rasters, shapes};
use eframe::egui::Color32;
use ras_gui_core::mapper::{Item, Mapper, What};
use rustgis_engine::geom::Extent;
use rustgis_engine::map::Layer;
use std::path::{Path, PathBuf};

/// Percent. The street map stays readable through a terrain.
const TERRAIN_TRANSPARENCY: u8 = 35;

/// What is said of a layer that names no file.
pub const NO_FILE: &str = "No file of its own.";

/// A line of the list. The rows below another one follow it, one level deeper.
#[derive(Clone, Default)]
pub struct Row {
    /// 0 for a group.
    pub level: usize,
    /// What the user's choices for it are kept by: the keys of the rows above it, then its own.
    pub key: String,
    pub name: String,
    /// What kind of layer it is, in RAS Mapper's words, such as "Terrain".
    pub kind: &'static str,
    /// Whether its file is there, as it was when the list was made.
    pub there: bool,
    pub hint: String,
    /// Whether its box is ticked. It is drawn when those above it are ticked too.
    pub on: bool,
    pub open: bool,
    pub path: Option<PathBuf>,
    /// Whether the file is a geometry or a plan's results, in whatever group it is listed.
    pub model: bool,
    /// What is still to be read from `path`, once the row is shown.
    pub what: Option<What>,
    /// Why it is not drawn.
    pub problem: Option<String>,
    /// Whether it cannot be drawn at all: its file is missing, for one.
    pub dead: bool,
    /// What is drawn differently from RAS Mapper.
    pub notes: Vec<String>,
    /// The colour of its lines or points.
    pub color: Option<Color32>,
    /// Which of [`ras_gui_core::layers::MAPS`] it is.
    pub map: Option<usize>,
    pub legend: Option<Legend>,
    /// Percent.
    pub transparency: u8,
    /// Whether the geometry on the map was made with it.
    pub used: bool,
    pub extent: Extent,
    /// In the source coordinates, before scaling or projection.
    pub native: Extent,
    pub crs: Option<String>,
    /// Read, and not on the map yet. The one on top is first.
    pub layers: Vec<Layer>,
    /// RustGIS's layers on the map.
    pub ids: Vec<u32>,
    /// The 2D areas of its file, and how many cells of each are drawn.
    pub areas: Vec<(String, usize)>,
}

impl Row {
    /// Whether it has a layer of its own.
    pub fn draws(&self) -> bool {
        !(self.ids.is_empty() && self.layers.is_empty())
    }
}

/// What was read for a row.
#[derive(Default)]
pub struct Drawn {
    pub layers: Vec<Layer>,
    /// The rows that belong below it.
    pub rows: Vec<Row>,
    pub notes: Vec<String>,
    pub color: Option<Color32>,
    pub legend: Option<Legend>,
    pub extent: Extent,
    /// In the source coordinates, before scaling or projection.
    pub native: Extent,
    pub crs: Option<String>,
    /// The lowest and highest water surface.
    pub wse: Option<(f64, f64)>,
}

/// The project's geometries and results by name, for those RAS Mapper does not list.
#[derive(Clone, Default)]
pub struct Files {
    pub geometries: Vec<(String, PathBuf)>,
    pub results: Vec<(String, PathBuf)>,
    /// The geometry of the plan on the map.
    pub geometry: Option<PathBuf>,
    /// What to call the file on the map when it is none of these: a plan's input that holds the
    /// results of an earlier run, for one.
    pub name: String,
}

/// Whether two paths are of the same file, as Windows compares them.
pub(crate) fn same(a: &Path, b: &Path) -> bool {
    normal(a) == normal(b)
}

fn normal(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// The last part of a path.
pub fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// The rows for a project. `shown` is the file on the map, and whether it holds results. Its row
/// is returned too: it is the only geometry or result that is ticked, whatever RAS Mapper had
/// ticked, because the plan that is selected decides that here.
pub fn list(
    mut mapper: Mapper,
    files: &Files,
    shown: Option<(&Path, bool)>,
) -> (Vec<Row>, Option<usize>) {
    let geometry = shown.is_some_and(|(_, results)| !results);
    let unlisted = [
        ("Geometries", &files.geometries, What::Geometry(Vec::new())),
        ("Results", &files.results, What::Results(Vec::new())),
    ];
    for (group, known, what) in unlisted {
        let items = &mut mapper.group(group).items;
        for (name, path) in known {
            if !items.iter().any(|i| same(&i.path, path)) {
                items.push(item(name.clone(), path, what.clone()));
            }
        }
        if let Some((path, _)) = shown.filter(|_| (group == "Geometries") == geometry) {
            // A plan's input holds its geometry.
            let path = files
                .geometry
                .as_deref()
                .filter(|_| geometry)
                .unwrap_or(path);
            if !items.iter().any(|i| same(&i.path, path)) {
                let name = match files.name.as_str() {
                    "" => file_name(path),
                    name => name.into(),
                };
                items.insert(0, item(name, path, what));
            }
        }
    }
    let wanted = shown.map(|(path, _)| {
        files
            .geometry
            .as_deref()
            .filter(|_| geometry)
            .unwrap_or(path)
    });
    let mut rows = Vec::new();
    let mut found = None;
    for group in mapper.groups {
        if group.items.is_empty() && group.name == "Event Conditions" {
            continue;
        }
        let top = rows.len();
        rows.push(Row {
            key: group.name.into(),
            name: group.name.into(),
            kind: "Group",
            on: group.on,
            open: group.open,
            ..Row::default()
        });
        for item in group.items {
            let ours = matches!(item.what, What::Geometry(_) | What::Results(_));
            let this = ours && wanted.is_some_and(|w| same(w, &item.path));
            let mut row = row(group.name, item, this);
            // RAS Mapper can list one file twice, each with its own colours.
            let key = row.key.clone();
            let mut n = 1;
            while rows.iter().any(|r| r.key == row.key) {
                n += 1;
                row.key = format!("{key}#{n}");
            }
            if this && found.is_none() {
                found = Some(rows.len());
                (row.on, row.open) = (true, true);
                (rows[top].on, rows[top].open) = (true, true);
            }
            rows.push(row);
        }
    }
    (rows, found)
}

fn item(name: String, path: &Path, what: What) -> Item {
    Item {
        name,
        on: false,
        open: false,
        path: path.into(),
        what,
    }
}

fn row(group: &str, item: Item, shown: bool) -> Row {
    let ours = matches!(item.what, What::Geometry(_) | What::Results(_));
    let mut path = item.path.clone();
    let mut there = path.is_file();
    // HEC-RAS 5 may name only the picture of a land cover.
    if !there && matches!(item.what, What::Classes(_)) && path.with_extension("hdf").is_file() {
        path.set_extension("hdf");
        there = true;
    }
    let named = !path.as_os_str().is_empty();
    let problem = match &item.what {
        What::Other(why) => Some((*why).to_owned()),
        _ if !named => Some(NO_FILE.into()),
        _ if !there && !shown => Some(format!("{} is missing", file_name(&item.path))),
        _ => None,
    };
    let kind = match &item.what {
        What::Geometry(_) => "Geometry",
        What::Results(_) => "Results",
        What::Terrain(..) => "Terrain",
        What::Classes(_) => "Land cover",
        What::Shapes(_) => "Shapefile",
        What::Other(_) => "Layer",
    };
    Row {
        level: 1,
        key: format!("{group}|{}", normal(&item.path)),
        kind,
        there,
        // A long name is cut off in the list.
        hint: format!("{}\n{}", item.name, path.display()),
        name: item.name,
        on: item.on && !ours,
        open: item.open,
        path: named.then_some(path),
        model: ours,
        dead: problem.is_some(),
        problem,
        transparency: match &item.what {
            What::Terrain(_, Some(percent)) => *percent,
            What::Terrain(..) => TERRAIN_TRANSPARENCY,
            _ => 0,
        },
        what: Some(item.what),
        ..Row::default()
    }
}

/// Reads what a row shows.
pub fn read(row: &Row, place: &Place) -> Result<Drawn, String> {
    let path = row.path.as_deref().unwrap_or(Path::new(""));
    match row.what.as_ref().ok_or("there is nothing to read")? {
        What::Geometry(parts) | What::Results(parts) => {
            shapes::rows(ras_gui_core::layers::read(path)?, parts, row, place)
        }
        What::Terrain(colors, ..) => rasters::terrain(path, &row.name, colors, place),
        What::Classes(colors) => rasters::classes(path, &row.name, colors, place),
        What::Shapes(pen) => shapes::file(path, &row.name, *pen, place),
        What::Other(why) => Err((*why).into()),
    }
}

/// Whether each row shows: its own box and those above it are ticked.
pub fn showing(rows: &[Row]) -> impl Iterator<Item = bool> {
    let mut off = usize::MAX;
    rows.iter().map(move |r| {
        if r.level <= off {
            off = if r.on { usize::MAX } else { r.level };
        }
        off == usize::MAX
    })
}

/// Where the rows below row `i` end.
pub fn end(rows: &[Row], i: usize) -> usize {
    let below = rows[i + 1..].iter();
    i + 1 + below.take_while(|r| r.level > rows[i].level).count()
}

/// The row that row `i` is below.
pub fn parent(rows: &[Row], i: usize) -> Option<usize> {
    (0..i).rev().find(|&k| rows[k].level < rows[i].level)
}

/// The rows right below row `i`.
pub fn children(rows: &[Row], i: usize) -> Vec<usize> {
    let all = i + 1..end(rows, i);
    all.filter(|&k| rows[k].level == rows[i].level + 1)
        .collect()
}

/// Puts the rows right below row `i` in this order, with what is below them. Rows it does not
/// name come first.
pub fn sort(rows: &mut Vec<Row>, i: usize, order: &[String]) {
    let end = end(rows, i);
    let mut blocks: Vec<Vec<Row>> = Vec::new();
    let level = rows[i].level + 1;
    for row in rows.drain(i + 1..end) {
        match blocks.last_mut() {
            Some(block) if row.level > level => block.push(row),
            _ => blocks.push(vec![row]),
        }
    }
    blocks.sort_by_key(|b| order.iter().position(|key| *key == b[0].key));
    rows.splice(i + 1..i + 1, blocks.into_iter().flatten());
}

//! RAS Mapper's layer list, from a project's `.rasmap` file. [`read`] opens none of the files it
//! names: what a terrain or a land cover holds is read when it is turned on.

use crate::results::open;
use crate::{META_BYTES, layers::strings};
use ras_commander_fast_hdf::hdf::ReadOnlyHdfSession;
use ras_commander_fast_hdf::hdf::environment::ClassId;
use ras_commander_fast_hdf::hdf::families::ReadFamily;
use ras_commander_fast_hdf::hdf::metadata::MetadataValue;
use roxmltree::{Document, Node};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Red, green, blue and opacity.
pub type Color = [u8; 4];
/// Colours by the value they stand for.
pub type Colors = Vec<(f64, Color)>;

/// The groups of the list from the top, as the file and as RAS Mapper names them.
const GROUPS: [(&str, &str); 6] = [
    ("Features", "Features"),
    ("Geometries", "Geometries"),
    ("EventConditions", "Event Conditions"),
    ("Results", "Results"),
    ("MapLayers", "Map Layers"),
    ("Terrains", "Terrains"),
];

/// RAS Mapper's list of layers.
#[derive(Debug, Clone)]
pub struct Mapper {
    /// The text of the project's projection file, if it names one, or why it cannot be read.
    pub crs: Result<Option<String>, String>,
    pub groups: Vec<Group>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Group {
    pub name: &'static str,
    /// Whether its box is ticked. What is in it shows only then.
    pub on: bool,
    pub open: bool,
    pub items: Vec<Item>,
}

/// A layer, or the file of a geometry or a plan's results with its layers.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub name: String,
    pub on: bool,
    pub open: bool,
    pub path: PathBuf,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    Geometry(Vec<Part>),
    Results(Vec<Part>),
    /// Elevations. Without colours RAS Mapper has not chosen any yet. The transparency in
    /// percent that RAS Mapper chose, when it is not the 255 it writes for "nothing chosen".
    Terrain(Colors, Option<u8>),
    /// A land cover, soils or infiltration layer.
    Classes(HashMap<i64, Color>),
    /// A shapefile.
    Shapes(Option<Pen>),
    /// Why this program does not draw it.
    Other(&'static str),
}

/// What RAS Mapper says about one layer of a geometry or of a plan's results.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// The name [`crate::layers`] gives it.
    pub name: &'static str,
    pub on: bool,
    pub pen: Option<Pen>,
    pub colors: Colors,
    /// The colours go over the range of the data, whatever values the file has for them.
    pub stretched: bool,
}

/// A line's colour, and its width in pixels.
pub type Pen = (Color, f64);

impl Default for Mapper {
    fn default() -> Self {
        let group = |(_, name)| Group {
            name,
            on: true,
            open: true,
            items: Vec::new(),
        };
        Self {
            crs: Ok(None),
            groups: GROUPS.map(group).into(),
            notes: Vec::new(),
        }
    }
}

impl Mapper {
    /// The group with this name in RAS Mapper.
    pub fn group(&mut self, name: &str) -> &mut Group {
        let at = GROUPS.iter().position(|(_, n)| *n == name);
        &mut self.groups[at.expect("one of RAS Mapper's groups")]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Class {
    /// The pixel value.
    pub id: i64,
    pub name: String,
    /// The class's parameters, such as its Manning's n or curve number.
    pub detail: String,
    /// RAS Mapper's colour, when it has chosen one.
    pub color: Option<Color>,
}

/// Where a layer's pixels are.
#[derive(Debug, Clone, PartialEq)]
pub enum Pixels {
    /// The first file is drawn over the others.
    Files(Vec<PathBuf>),
    /// Two classifications combined: RAS Mapper stores an infiltration layer this way.
    /// `classes` holds the pixel value of each (first name, second name).
    Combined {
        first: (PathBuf, HashMap<i64, String>),
        second: (PathBuf, HashMap<i64, String>),
        classes: HashMap<(String, String), i64>,
    },
}

/// What the file of a terrain or a classification layer holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Raster {
    pub crs: Option<String>,
    pub pixels: Pixels,
    /// A terrain has none.
    pub classes: Vec<Class>,
    /// What is drawn differently from RAS Mapper.
    pub note: Option<String>,
}

/// `name` as HEC-RAS stores it, relative to `dir`.
pub(crate) fn resolve(dir: &Path, name: &str) -> PathBuf {
    let name = name.trim().replace('\\', std::path::MAIN_SEPARATOR_STR);
    let relative = Path::new(&name);
    dir.join(relative.strip_prefix(".").unwrap_or(relative))
}

/// Reads the `.rasmap` file beside the project file. A project without one has empty groups.
pub fn read(project: &Path) -> Mapper {
    let file = project.with_extension("rasmap");
    let mut out = Mapper::default();
    if !file.is_file() {
        return out;
    }
    let text = match std::fs::read(&file) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => {
            out.notes.push(format!("{}: {e}", file.display()));
            return out;
        }
    };
    let document = match Document::parse(text.trim_start_matches('\u{feff}')) {
        Ok(d) => d,
        Err(e) => {
            out.notes.push(format!("{}: {e}", file.display()));
            return out;
        }
    };
    let dir = project.parent().unwrap_or(Path::new("."));
    let root = document.root_element();
    if let Some(name) = child(root, "RASProjectionFilename").and_then(|n| n.attribute("Filename")) {
        let path = resolve(dir, name);
        out.crs = projection(&path).map(Some).map_err(|e| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            format!("The project's projection file {name} {e}.")
        });
    }
    for (group, (element, _)) in out.groups.iter_mut().zip(GROUPS) {
        let Some(node) = child(root, element) else {
            continue;
        };
        group.on = is(node, "Checked");
        group.open = is(node, "Expanded");
        group.items = layers(node).filter_map(|l| item(dir, l)).collect();
    }
    out
}

#[cfg(test)]
#[test]
fn a_projection_file_is_read_or_says_what_is_wrong() {
    let dir = std::env::temp_dir().join(format!("ras-gui-projection-{}", std::process::id()));
    let folder = dir.join("folder.prj");
    std::fs::create_dir_all(&folder).unwrap();
    let file = dir.join("a.prj");
    let read = |text: &str| {
        std::fs::write(&file, text).unwrap();
        projection(&file)
    };
    assert_eq!(read("\u{feff} EPSG:2965\r\n").unwrap(), "EPSG:2965");
    assert_eq!(read("\u{feff}  ").unwrap_err(), "is empty");
    let large = read(&" ".repeat((1 << 20) + 1)).unwrap_err();
    assert_eq!(large, "is too large for a projection file");
    assert_eq!(projection(&folder).unwrap_err(), "is a folder, not a file");
    let gone = projection(&dir.join("gone.prj")).unwrap_err();
    assert_eq!(gone, "is missing");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The text of a projection file, or what is wrong with it.
pub fn projection(path: &Path) -> Result<String, String> {
    let problem = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => "is missing".to_owned(),
        _ => format!("cannot be read: {e}"),
    };
    let about = std::fs::metadata(path).map_err(problem)?;
    if about.is_dir() {
        return Err("is a folder, not a file".into());
    }
    if about.len() > 1 << 20 {
        return Err("is too large for a projection file".into());
    }
    let bytes = std::fs::read(path).map_err(problem)?;
    // Some hold a name with letters of an older encoding, and some begin with a mark for the
    // encoding.
    match String::from_utf8_lossy(&bytes)
        .trim_start_matches('\u{feff}')
        .trim()
    {
        "" => Err("is empty".into()),
        text => Ok(text.to_owned()),
    }
}

/// The coordinate system that a terrain or a classification layer states in its own file, or in
/// the `.vrt` file RAS Mapper writes beside a terrain.
pub fn system(path: &Path) -> Option<String> {
    let hdf = open(&path.with_extension("hdf")).ok();
    hdf.and_then(|s| first(&s, "/", "Projection")).or_else(|| {
        let text = std::fs::read_to_string(path.with_extension("vrt")).ok()?;
        let document = Document::parse(&text).ok()?;
        let node = document.descendants().find(|n| n.has_tag_name("SRS"))?;
        let text = node.text()?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    })
}

fn layers<'a, 'i>(node: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(|n| n.has_tag_name("Layer"))
}

/// RAS Mapper writes these only when they are true.
fn is(node: Node, name: &str) -> bool {
    node.attribute(name) == Some("True")
}

fn item(dir: &Path, layer: Node) -> Option<Item> {
    let file = layer.attribute("Filename").unwrap_or_default();
    let what = match layer.attribute("Type")? {
        "RASGeometry" => What::Geometry(geometry_parts(layer)),
        "RASResults" => What::Results(results_parts(layer)),
        "TerrainLayer" => {
            let (mut stops, alpha) = colors(layer, "SurfaceFill");
            stops.sort_by(|a, b| a.0.total_cmp(&b.0));
            What::Terrain(stops, terrain_transparency(alpha))
        }
        // HEC-RAS 5 wrote the shorter name.
        "LandCoverLayer" | "LandCover" => {
            let (by_value, alpha) = colors(layer, "ColorByteMap");
            let by_value = by_value.into_iter();
            let color = |(v, [r, g, b, a]): (f64, Color)| (v as i64, [r, g, b, alpha.unwrap_or(a)]);
            What::Classes(by_value.map(color).collect())
        }
        "RASEventConditions" => {
            What::Other("This program does not draw the rain and other inputs of a flow file.")
        }
        _ if file.to_lowercase().ends_with(".shp") => What::Shapes(pen(layer)),
        _ => What::Other("This program does not draw this kind of layer."),
    };
    Some(Item {
        name: layer.attribute("Name").unwrap_or(file).to_owned(),
        on: is(layer, "Checked"),
        open: is(layer, "Expanded"),
        path: if file.trim().is_empty() {
            PathBuf::new()
        } else {
            resolve(dir, file)
        },
        what,
    })
}

fn part(name: &'static str, layer: Node) -> Part {
    Part {
        name,
        on: is(layer, "Checked"),
        pen: pen(layer),
        colors: Colors::new(),
        stretched: false,
    }
}

/// The layers of a geometry that RAS Mapper has a setting for.
fn geometry_parts(geometry: Node) -> Vec<Part> {
    let mut out = Vec::new();
    for layer in layers(geometry) {
        let name = match layer.attribute("Type").unwrap_or_default() {
            "RASRiver" => "Rivers",
            "RASJunction" => "Junctions",
            "RASBankLines" => "Bank Lines",
            "RASXS" => "Cross Sections",
            "RASEdgeLines" => "Edge Lines",
            "RASStorageArea" => "Storage Areas",
            "RASD2FlowArea" => "2D Flow Areas",
            "MeshPointLayer" => "Computation Points",
            "RASBreakLines" => "Breaklines",
            "MeshRegionLayer" => "Refinement Regions",
            "StructureLayer" => "Structures",
            "RasLandCoverRegions" => "Manning's n Regions",
            _ => continue,
        };
        out.push(part(name, layer));
    }
    // A geometry nobody has looked at has nothing ticked.
    if !out.iter().any(|p| p.on) {
        out.iter_mut().for_each(|p| p.on = true);
    }
    for layer in layers(geometry) {
        match layer.attribute("Type") {
            // RAS Mapper draws them with the 2D flow areas, ticked or not.
            Some("MeshPerimeterLayer") => out.push(Part {
                on: true,
                ..part("Perimeters", layer)
            }),
            Some("RASD2FlowArea") => {
                let mut options = layer.children().filter(|n| n.has_tag_name("PlotOption"));
                let edges = options.find(|n| n.attribute("Name") == Some("Mesh Edges"));
                if let Some(edges) = edges {
                    out.push(Part {
                        on: is(edges, "Value"),
                        ..part("Cell Faces", layer)
                    });
                }
            }
            _ => {}
        }
    }
    out
}

/// The layers of a plan's results, with those of the geometry it was computed with.
fn results_parts(results: Node) -> Vec<Part> {
    let mut out = Vec::new();
    for layer in layers(results) {
        if layer.attribute("Type") == Some("RASGeometry") {
            out.extend(geometry_parts(layer));
            continue;
        }
        let map = child(layer, "MapParameters").and_then(|m| m.attribute("MapType"));
        let name = match map {
            Some("depth") => "Depth",
            Some("velocity") => "Velocity",
            Some("elevation") => "WSE",
            _ => continue,
        };
        // The same map can be there for several times.
        if out.iter().all(|p: &Part| p.name != name) {
            let fill = child(layer, "Symbology")
                .and_then(|s| child(s, "SurfaceFill"))
                .or_else(|| child(layer, "SurfaceFill"));
            out.push(Part {
                colors: colors(layer, "SurfaceFill").0,
                // HEC-RAS 5 does not say, and has 0 to 100 as the values of a water surface.
                stretched: name == "WSE"
                    && fill.and_then(|f| f.attribute("UseDatasetMinMax")) != Some("False"),
                ..part(name, layer)
            });
        }
    }
    out
}

fn pen(layer: Node) -> Option<Pen> {
    let pen = child(child(layer, "Symbology")?, "Pen")?;
    let of = |name| pen.attribute(name)?.parse().ok();
    let color = [of("R")?, of("G")?, of("B")?, of("A")?];
    Some((color, pen.attribute("Width")?.parse().ok()?))
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.has_tag_name(name))
}

/// The transparency in percent of a terrain whose opacity RAS Mapper chose, or none when it
/// chose none: 255 is what it writes then, and a value it cannot have written counts the same.
fn terrain_transparency(alpha: Option<u8>) -> Option<u8> {
    match alpha {
        Some(255) | None => None,
        Some(a) => Some(100 - u8::try_from((u16::from(a) * 100 + 127) / 255).unwrap_or(100)),
    }
}

/// The colours of a `SurfaceFill` or `ColorByteMap` element by value.
fn colors(layer: Node, element: &str) -> (Colors, Option<u8>) {
    let node = child(layer, "Symbology")
        .and_then(|s| child(s, element))
        .or_else(|| child(layer, element));
    let Some(node) = node else {
        return (Vec::new(), None);
    };
    let list = |name| node.attribute(name).unwrap_or("").split(',').map(str::trim);
    let colors: Option<Vec<Color>> = list("Colors")
        .map(|c| {
            let [a, r, g, b] = c.parse::<i32>().ok()?.to_be_bytes();
            Some([r, g, b, a])
        })
        .collect();
    let values: Option<Vec<f64>> = list("Values").map(|v| v.parse().ok()).collect();
    let alpha = ["Alpha", "AlphaTag"]
        .into_iter()
        .find_map(|key| node.attribute(key)?.trim().parse().ok());
    match (values, colors) {
        (Some(v), Some(c)) if v.len() == c.len() => (v.into_iter().zip(c).collect(), alpha),
        _ => (Vec::new(), alpha),
    }
}

fn attribute(s: &ReadOnlyHdfSession, group: &str, name: &str) -> Option<Vec<String>> {
    let all = s.typed_group_attributes(group).ok()?;
    match all.into_iter().find(|a| a.name == name)?.value {
        MetadataValue::Strings(v) => Some(v.iter().map(|t| t.trim().to_owned()).collect()),
        _ => None,
    }
}

fn first(s: &ReadOnlyHdfSession, group: &str, name: &str) -> Option<String> {
    attribute(s, group, name)?
        .into_iter()
        .next()
        .filter(|t| !t.is_empty())
}

/// Only the rasters named by this geometry, irrespective of the layers visible in RAS Mapper.
pub(crate) fn used_layers(g: &Path) -> Vec<(PathBuf, bool)> {
    let Ok(file) = open(&g.with_added_extension("hdf")) else {
        return vec![];
    };
    [
        "Terrain Filename",
        "Land Cover Filename",
        "LandCover Filename",
        "Infiltration Filename",
        "Percent Impervious Filename",
        "Sediment Bed Material Filename",
    ]
    .into_iter()
    .filter_map(|key| {
        let name = first(&file, "Geometry", key).or_else(|| first(&file, "", key))?;
        Some((resolve(g.parent()?, &name), key.starts_with("Terrain")))
    })
    .collect()
}

fn existing(path: PathBuf) -> Result<PathBuf, String> {
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("{} is missing", path.display()))
    }
}

/// Reads what a terrain's HDF says about its pixels.
pub fn terrain(path: &Path) -> Result<Raster, String> {
    let s = open(&existing(path.into())?)?;
    let modified = s.group_members("Modifications");
    let note = modified.is_ok_and(|m| !m.groups.is_empty()).then(|| {
        "This terrain has modifications, which are not drawn: it is shown as it was before them."
            .into()
    });
    Ok(Raster {
        crs: system(path),
        pixels: terrain_files(&s)?,
        classes: Vec::new(),
        note,
    })
}

/// A terrain's GeoTIFFs, the one with the highest priority first.
fn terrain_files(s: &ReadOnlyHdfSession) -> Result<Pixels, String> {
    let dir = s.path().parent().unwrap_or(Path::new("."));
    let groups = s.group_members("Terrain").map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    for group in groups.groups {
        let group = format!("Terrain/{group}");
        let Some(file) = first(s, &group, "File") else {
            continue;
        };
        let attributes = s.typed_group_attributes(&group).unwrap_or_default();
        let priority = attributes
            .iter()
            .find(|a| a.name == "Priority")
            .and_then(|a| match &a.value {
                MetadataValue::Signed(v) => v.first().copied(),
                MetadataValue::Unsigned(v) => i64::try_from(*v.first()?).ok(),
                _ => None,
            });
        files.push((priority, file));
    }
    if files.is_empty() {
        return Err("the terrain names no elevation files".into());
    }
    if files.len() > 1 && files.iter().any(|(p, _)| p.is_none()) {
        // Older terrains hold no priorities. The .vrt file RAS Mapper writes beside the terrain
        // lists the files in the same order: highest priority first.
        let order = vrt_order(&s.path().with_extension("vrt"));
        for (priority, file) in &mut files {
            let place = order.iter().position(|f| f.eq_ignore_ascii_case(file));
            *priority = place.map(|p| p as i64);
        }
        if files.iter().any(|(p, _)| p.is_none()) {
            return Err("the terrain does not say which of its files is drawn on top".into());
        }
    }
    files.sort_by_key(|(p, _)| *p);
    let files: Result<Vec<_>, _> = files
        .into_iter()
        .map(|(_, f)| existing(resolve(dir, &f)))
        .collect();
    Ok(Pixels::Files(files?))
}

fn vrt_order(path: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let Ok(document) = Document::parse(&text) else {
        return Vec::new();
    };
    document
        .descendants()
        .filter(|n| n.has_tag_name("SourceFilename"))
        .filter_map(|n| n.text().map(|t| t.trim().to_owned()))
        .collect()
}

/// Reads what a classification layer's HDF says about its pixels, with RAS Mapper's colours for
/// them. HEC-RAS 5 names the picture beside the HDF instead of the HDF.
pub fn classification(path: &Path, colors: &HashMap<i64, Color>) -> Result<Raster, String> {
    let s = open(&existing(path.with_extension("hdf"))?)?;
    let picture = path.with_extension("tif");
    let dependencies = attribute(&s, "/", "Virtual Dependencies").unwrap_or_default();
    let (names, pixels) = match dependencies.as_slice() {
        [a, b] if !picture.is_file() => combined(&s, a, b)?,
        _ => (class_names(&s)?, Pixels::Files(vec![existing(picture)?])),
    };
    let mut details = details(&s);
    let names = names.into_iter();
    let class = |(id, name): (i64, String)| Class {
        id,
        detail: details.remove(&name).unwrap_or_default(),
        color: colors.get(&id).copied(),
        name,
    };
    let mut classes: Vec<Class> = names.map(class).collect();
    classes.sort_by_key(|c| c.id);
    Ok(Raster {
        crs: first(&s, "/", "Projection"),
        pixels,
        classes,
        note: None,
    })
}

/// Each class's name by pixel value.
fn class_names(s: &ReadOnlyHdfSession) -> Result<HashMap<i64, String>, String> {
    let members = s.group_members("/").map_err(|e| e.to_string())?;
    let has = |name: &str| members.datasets.iter().any(|d| d == name);
    let (ids, names) = if has("Raster Map") {
        let table = s
            .simple_compound("Raster Map", META_BYTES)
            .map_err(|e| e.to_string())?;
        let ids = table.columns.iter().find(|c| c.name == "ID");
        let ids = match ids.map(|c| &c.value) {
            Some(MetadataValue::Signed(v)) => v.clone(),
            Some(MetadataValue::Unsigned(v)) => v.iter().map(|v| *v as i64).collect(),
            _ => return Err("the class table has no readable IDs".into()),
        };
        (ids, strings(&table, "Name").unwrap_or_default())
    } else if has("IDs") && has("Names") {
        // Files from before HEC-RAS 6.
        let table = s
            .classification_catalogue(ReadFamily::LandCover, META_BYTES)
            .map_err(|e| e.to_string())?;
        let rows = &table
            .value()
            .ok_or("the class table cannot be read")?
            .entries;
        rows.iter()
            .filter_map(|e| {
                let id = match e.pixel_id.as_ref()? {
                    ClassId::Signed(v) => *v,
                    ClassId::Unsigned(v) => i64::try_from(*v).ok()?,
                    _ => return None,
                };
                Some((id, e.name.clone()))
            })
            .unzip()
    } else {
        let name = s.path().file_name().unwrap_or_default().to_string_lossy();
        return Err(format!(
            "{name} has no table of its classes, so its colours would mean nothing. Make the layer \
             again in RAS Mapper."
        ));
    };
    if ids.len() != names.len() {
        return Err("the class table's IDs and names do not match".into());
    }
    let names = names.iter().map(|n| n.trim().to_owned());
    Ok(ids.into_iter().zip(names).collect())
}

/// The parameters of each class by name.
fn details(s: &ReadOnlyHdfSession) -> HashMap<String, String> {
    let Ok(table) = s.simple_compound("Variables", META_BYTES) else {
        // Files from before HEC-RAS 6 hold Manning's n alone.
        let names = s.read_strings("Names").unwrap_or_default();
        let n = s.read_numeric_bounded("ManningsN", None, META_BYTES);
        let n = n.ok().and_then(|a| crate::results::floats(&a).ok());
        return names
            .iter()
            .zip(n.unwrap_or_default())
            .filter(|(_, n)| set(*n))
            .map(|(name, n)| (name.trim().to_owned(), format!("Manning's n {}", short(n))))
            .collect();
    };
    let names = strings(&table, "Name").unwrap_or_default();
    let of = |row: usize| {
        let parts: Vec<String> = table
            .columns
            .iter()
            .filter_map(|c| match &c.value {
                MetadataValue::Float(v) => {
                    let label = match c.name.as_str() {
                        "ManningsN" => "Manning's n",
                        name => name,
                    };
                    let v = v.get(row).filter(|v| set(**v))?;
                    Some(format!("{label} {}", short(*v)))
                }
                _ => None,
            })
            .collect();
        parts.join(", ")
    };
    names
        .iter()
        .enumerate()
        .map(|(row, name)| (name.trim().to_owned(), of(row)))
        .collect()
}

/// HEC-RAS stores the largest `f32`, or -9999, for a value nobody has entered.
fn set(v: f64) -> bool {
    v.abs() < f64::from(f32::MAX) && v != -9999.0
}

/// A stored `f32` without the digits that come from widening it.
fn short(v: f64) -> String {
    (v as f32).to_string()
}

/// A layer RAS Mapper works out from two others. Its class IDs are the rows of `Variables`, whose
/// names join the two layers' class names.
fn combined(
    s: &ReadOnlyHdfSession,
    first: &str,
    second: &str,
) -> Result<(HashMap<i64, String>, Pixels), String> {
    let dir = s.path().parent().unwrap_or(Path::new("."));
    let source = |name: &str| -> Result<(PathBuf, HashMap<i64, String>), String> {
        let hdf = existing(resolve(dir, name))?;
        let names = class_names(&open(&hdf)?)?;
        Ok((existing(hdf.with_extension("tif"))?, names))
    };
    let (first, second) = (source(first)?, source(second)?);
    let table = s
        .simple_compound("Variables", META_BYTES)
        .map_err(|e| e.to_string())?;
    let rows = strings(&table, "Name").ok_or("the class table has no names")?;
    let mut names = HashMap::new();
    let mut classes = HashMap::new();
    for (id, row) in rows.iter().enumerate() {
        let row = row.trim();
        names.insert(id as i64, row.to_owned());
        if let Some((a, b)) = row.split_once(" : ") {
            classes.insert((a.trim().to_owned(), b.trim().to_owned()), id as i64);
        }
    }
    if classes.is_empty() {
        return Err("the layer's classes do not name the two layers they come from".into());
    }
    let pixels = Pixels::Combined {
        first,
        second,
        classes,
    };
    Ok((names, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_alpha_leaves_the_tag_in_charge() {
        let xml = r#"<Layer><SurfaceFill Alpha="" AlphaTag="128" /></Layer>"#;
        let d = Document::parse(xml).unwrap();
        assert_eq!(colors(d.root_element(), "SurfaceFill").1, Some(128));
    }

    #[test]
    fn colours_are_read_as_ras_mapper_stores_them() {
        let xml = r#"<Layer><Symbology><SurfaceFill Colors="-10039894,-256" Values="898.5,936" AlphaTag="128" /></Symbology></Layer>"#;
        let d = Document::parse(xml).unwrap();
        let (stops, alpha) = colors(d.root_element(), "SurfaceFill");
        assert_eq!(
            stops,
            [(898.5, [102, 205, 170, 255]), (936.0, [255, 255, 0, 255])]
        );
        assert_eq!(alpha, Some(128));
        // An empty list is how RAS Mapper writes "no colours chosen yet".
        let d = Document::parse(r#"<Layer><ColorByteMap Values="" Colors="" /></Layer>"#).unwrap();
        assert!(colors(d.root_element(), "ColorByteMap").0.is_empty());
    }

    #[test]
    fn terrain_transparency_is_read_from_ras_mapper() {
        let dir = std::env::temp_dir().join(format!("ras-gui-alpha-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let layer = |name: &str, alpha: Option<&str>| {
            let tag = alpha
                .map(|a| format!(" AlphaTag=\"{a}\""))
                .unwrap_or_default();
            format!(
                "<Layer Name=\"{name}\" Type=\"TerrainLayer\" Filename=\".\\t.hdf\">\
                 <Symbology><SurfaceFill Colors=\"\" Values=\"\"{tag} /></Symbology></Layer>"
            )
        };
        let xml = format!(
            "<RASMapper><Terrains>{}{}{}{}{}{}{}</Terrains></RASMapper>",
            layer("Half", Some("128")),
            layer("Full", Some("255")),
            layer("Unset", None),
            layer("Text", Some("nonsense")),
            layer("Low", Some("-3")),
            layer("High", Some("999")),
            layer("Clear", Some("0")),
        );
        std::fs::write(dir.join("a.rasmap"), xml).unwrap();
        let m = read(&dir.join("a.prj"));
        std::fs::remove_dir_all(&dir).unwrap();
        let got: Vec<Option<u8>> = m
            .groups
            .iter()
            .flat_map(|g| &g.items)
            .map(|i| match &i.what {
                What::Terrain(_, transparency) => *transparency,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(got, [Some(50), None, None, None, None, None, Some(100)]);
    }

    #[test]
    fn a_value_nobody_has_entered_is_not_shown() {
        assert!(set(0.06) && set(0.0) && set(-1.0));
        assert!(!set(-9999.0) && !set(f64::from(f32::MAX)) && !set(f64::NAN));
    }

    #[test]
    fn a_land_cover_without_its_classes_says_so() {
        // A terrain's file has no classes either.
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../app/tests/data/ground.hdf");
        let e = classification(Path::new(file), &HashMap::new()).unwrap_err();
        assert!(
            e.starts_with("ground.hdf has no table of its classes"),
            "{e}"
        );
    }

    #[test]
    fn the_whole_list_is_read_without_opening_its_files() {
        let dir = std::env::temp_dir().join(format!("ras-gui-mapper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("a.rasmap"),
            r#"<RASMapper><RASProjectionFilename Filename=".\p.prj" />
              <Features><Layer Name="Gauges" Type="PointFeatureLayer" Checked="True"
                Filename=".\Features\Gauges.shp" /></Features>
              <Geometries Expanded="True">
                <Layer Name="Existing" Type="RASGeometry" Expanded="True" Filename=".\a.g01.hdf">
                  <Layer Type="RASRiver" Checked="True" /><Layer Type="RASXS" />
                  <Layer Type="RASD2FlowArea" Checked="True"><PlotOption Name="Mesh Edges" Value="False" /></Layer>
                  <Layer Type="MeshPerimeterLayer"><Symbology><Pen R="1" G="2" B="3" A="255" Width="2" /></Symbology></Layer>
                  <Layer Name="Final Values" Type="InterpretationRasterizerLayer" /></Layer></Geometries>
              <Results Checked="True"><Layer Name="100YR" Type="RASResults" Filename=".\a.p01.hdf">
                <Layer Name="Geometry" Type="RASGeometry"><Layer Type="RASXS" /></Layer>
                <Layer Name="depth" Type="RASResultsMap" Checked="True">
                  <SurfaceFill Colors="-16711681,-16777077" Values="0,15" /><MapParameters MapType="depth" /></Layer>
                <Layer Name="elevation" Type="RASResultsMap">
                  <SurfaceFill Colors="-1,-1" Values="0,100" /><MapParameters MapType="elevation" /></Layer>
                </Layer></Results>
              <MapLayers><Layer Name="Web" Type="WMSLayer" Filename="x.xml" />
                <Layer Name="Cover" Type="LandCover" Filename=".\c.tif" /></MapLayers>
              <Terrains><Layer Name="T" Type="TerrainLayer" Filename=".\Terrain\t.hdf" /></Terrains></RASMapper>"#,
        )
        .unwrap();
        std::fs::write(dir.join("p.prj"), "PROJCS[\"x\"]\n").unwrap();
        let mut m = read(&dir.join("a.prj"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(m.crs, Ok(Some("PROJCS[\"x\"]".into())));
        let item = |m: &mut Mapper, group: &str, i: usize| m.group(group).items[i].clone();
        let gauges = item(&mut m, "Features", 0);
        assert!(gauges.on && gauges.path.ends_with("Features/Gauges.shp"));
        assert_eq!(gauges.what, What::Shapes(None));
        let g = m.group("Geometries");
        assert!(!g.on && g.open && g.items[0].open && !g.items[0].on);
        let What::Geometry(parts) = &g.items[0].what else {
            panic!("{g:?}");
        };
        let parts: Vec<_> = parts.iter().map(|p| (p.name, p.on)).collect();
        assert_eq!(
            parts,
            [
                ("Rivers", true),
                ("Cross Sections", false),
                ("2D Flow Areas", true),
                ("Cell Faces", false),
                ("Perimeters", true)
            ]
        );
        let What::Results(parts) = item(&mut m, "Results", 0).what else {
            panic!("no results");
        };
        let named = |name| parts.iter().find(|p| p.name == name).unwrap();
        assert!(named("Cross Sections").on, "nothing of it is ticked");
        assert!(named("Depth").on && !named("Depth").stretched);
        assert_eq!(named("Depth").colors[1], (15.0, [0, 0, 139, 255]));
        assert!(!named("WSE").on && named("WSE").stretched);
        let web = item(&mut m, "Map Layers", 0).what;
        assert!(matches!(web, What::Other(_)), "{web:?}");
        let cover = item(&mut m, "Map Layers", 1).what;
        assert!(matches!(cover, What::Classes(_)), "{cover:?}");
        assert_eq!(item(&mut m, "Terrains", 0).name, "T");
        let gone = terrain(Path::new("nowhere/t.hdf")).unwrap_err();
        assert!(gone.ends_with("is missing"), "{gone}");
        let none = read(Path::new("nowhere/b.prj"));
        assert!(none.groups.iter().all(|g| g.items.is_empty()));
    }
}

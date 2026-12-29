//! The terrains and classification layers (land cover, soils, infiltration) a project shows in RAS
//! Mapper, from its `.rasmap` file. Nothing here reads pixels.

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

#[derive(Debug, Clone, PartialEq)]
pub enum Style {
    /// Elevations with RAS Mapper's colours. Without colours the map chooses its own.
    Terrain {
        colors: Vec<(f64, Color)>,
    },
    Classes(Vec<Class>),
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

#[derive(Debug, Clone, PartialEq)]
pub struct Raster {
    pub name: String,
    /// "Terrain", "Land cover", "Soils", "Infiltration" and so on.
    pub kind: String,
    /// The layer's HDF.
    pub path: PathBuf,
    /// Whether RAS Mapper has it turned on.
    pub checked: bool,
    pub crs: Option<String>,
    pub style: Style,
    /// Why the layer cannot be drawn, when it cannot.
    pub pixels: Result<Pixels, String>,
    /// What is drawn differently from RAS Mapper.
    pub note: Option<String>,
}

impl Raster {
    pub fn is_terrain(&self) -> bool {
        matches!(self.style, Style::Terrain { .. })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Mapper {
    /// The text of the project's projection file.
    pub crs: Option<String>,
    /// Classification layers, then terrains, each in RAS Mapper's order.
    pub rasters: Vec<Raster>,
    pub notes: Vec<String>,
}

/// `name` as HEC-RAS stores it, relative to `dir`.
pub(crate) fn resolve(dir: &Path, name: &str) -> PathBuf {
    let name = name.trim().replace('\\', std::path::MAIN_SEPARATOR_STR);
    let relative = Path::new(&name);
    dir.join(relative.strip_prefix(".").unwrap_or(relative))
}

/// Reads the `.rasmap` file beside the project file. A project without one has no such layers.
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
        match std::fs::read_to_string(&path) {
            Ok(text) if !text.trim().is_empty() => out.crs = Some(text.trim().to_owned()),
            Ok(_) => {}
            Err(e) => out
                .notes
                .push(format!("projection file {}: {e}", path.display())),
        }
    }
    for (group, wanted) in [
        ("MapLayers", "LandCoverLayer"),
        ("Terrains", "TerrainLayer"),
    ] {
        let layers = child(root, group)
            .into_iter()
            .flat_map(|g| g.children())
            .filter(|n| n.attribute("Type") == Some(wanted));
        for layer in layers {
            let Some(name) = layer.attribute("Filename") else {
                continue;
            };
            let path = resolve(dir, name);
            let label = layer.attribute("Name").unwrap_or(name).to_owned();
            let mut raster = if wanted == "TerrainLayer" {
                terrain(label, path, layer)
            } else {
                classification(label, path, layer)
            };
            raster.checked = layer.attribute("Checked") == Some("True");
            out.rasters.push(raster);
        }
    }
    out
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.has_tag_name(name))
}

/// The colours of a `SurfaceFill` or `ColorByteMap` element by value.
fn colors(layer: Node, element: &str) -> (Vec<(f64, Color)>, Option<u8>) {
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
    let alpha = node
        .attribute("Alpha")
        .or_else(|| node.attribute("AlphaTag"))
        .and_then(|a| a.parse().ok());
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

fn existing(path: PathBuf) -> Result<PathBuf, String> {
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("{} is missing", path.display()))
    }
}

fn terrain(name: String, path: PathBuf, layer: Node) -> Raster {
    let (mut stops, _) = colors(layer, "SurfaceFill");
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Raster {
        name,
        kind: "Terrain".into(),
        path: path.clone(),
        checked: false,
        crs: None,
        style: Style::Terrain { colors: stops },
        pixels: Err(String::new()),
        note: None,
    };
    out.pixels = existing(path).and_then(|p| open(&p)).and_then(|s| {
        out.crs = first(&s, "/", "Projection");
        if s.group_members("Modifications")
            .is_ok_and(|m| !m.groups.is_empty())
        {
            out.note = Some(
                "This terrain has modifications, which are not drawn: it is shown as it was \
                 before them."
                    .into(),
            );
        }
        terrain_files(&s)
    });
    out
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

fn classification(name: String, path: PathBuf, layer: Node) -> Raster {
    let mut out = Raster {
        name,
        kind: "Classification".into(),
        path: path.clone(),
        checked: false,
        crs: None,
        style: Style::Classes(Vec::new()),
        pixels: Err(String::new()),
        note: None,
    };
    let (by_value, alpha) = colors(layer, "ColorByteMap");
    let colors: HashMap<i64, Color> = by_value
        .into_iter()
        .map(|(v, [r, g, b, a])| (v as i64, [r, g, b, alpha.unwrap_or(a)]))
        .collect();
    out.pixels = existing(path).and_then(|p| open(&p)).and_then(|s| {
        out.crs = first(&s, "/", "Projection");
        let kind = first(&s, "/", "LC Type").unwrap_or_else(|| "LandCover".into());
        out.kind = match kind.as_str() {
            "LandCover" => "Land cover".into(),
            "SedimentBedMaterial" => "Sediment materials".into(),
            k if k.starts_with("Infiltration") => "Infiltration".into(),
            k => k.into(),
        };
        let picture = s.path().with_extension("tif");
        let dependencies = attribute(&s, "/", "Virtual Dependencies").unwrap_or_default();
        let (names, pixels) = match dependencies.as_slice() {
            [a, b] if !picture.is_file() => combined(&s, a, b)?,
            _ => (class_names(&s)?, Pixels::Files(vec![existing(picture)?])),
        };
        let mut details = details(&s);
        let mut classes: Vec<Class> = names
            .into_iter()
            .map(|(id, name)| Class {
                id,
                detail: details.remove(&name).unwrap_or_default(),
                color: colors.get(&id).copied(),
                name,
            })
            .collect();
        classes.sort_by_key(|c| c.id);
        out.style = Style::Classes(classes);
        Ok(pixels)
    });
    out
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
        return Err("the layer has no class table".into());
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

/// HEC-RAS stores the largest `f32` for a value nobody has entered.
fn set(v: f64) -> bool {
    v.abs() < f64::from(f32::MAX)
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
    fn a_missing_file_is_named_and_the_rest_is_still_listed() {
        let dir = std::env::temp_dir().join(format!("ras-gui-mapper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("a.rasmap"),
            r#"<RASMapper><RASProjectionFilename Filename=".\p.prj" /><MapLayers>
               <Layer Name="Web" Type="WMSLayer" Filename="x.xml" />
               <Layer Name="Soils" Type="LandCoverLayer" Filename=".\Soils\s.hdf" /></MapLayers>
               <Terrains><Layer Name="T" Type="TerrainLayer" Filename=".\Terrain\t.hdf" /></Terrains></RASMapper>"#,
        )
        .unwrap();
        std::fs::write(dir.join("p.prj"), "PROJCS[\"x\"]\n").unwrap();
        let m = read(&dir.join("a.prj"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(m.crs.as_deref(), Some("PROJCS[\"x\"]"));
        let names: Vec<_> = m.rasters.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Soils", "T"], "web layers are not ours to draw");
        for r in &m.rasters {
            assert!(r.pixels.as_ref().unwrap_err().ends_with("is missing"));
        }
        assert!(read(Path::new("nowhere/b.prj")).rasters.is_empty());
    }
}

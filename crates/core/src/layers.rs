//! Map layers from a plan or geometry HDF, as delimited text with WKT geometry, which RustGIS
//! places with the model's own coordinate system.

use crate::results::{AREAS, areas, cell_max_wse, floats, open, xs_max_wse};
use crate::{META_BYTES, VALUE_BYTES};
use ras_commander_fast_hdf::hdf::lines::GeometryFamily;
use ras_commander_fast_hdf::hdf::metadata::{CompoundTable, MetadataValue};
use ras_commander_fast_hdf::hdf::xs_geometry::OneDLineFamily;
use ras_commander_fast_hdf::hdf::{NumericArray, NumericValues, ReadOnlyHdfSession};
use ras_commander_fast_hdf::mesh::GeometryPolicy;
use std::fmt::Write as _;
use std::ops::Range;
use std::path::Path;

/// Cells drawn per 2D flow area. A larger area is drawn as its outline.
pub const MAX_CELLS: usize = 250_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    /// Mesh cells with a `max_depth` column.
    CellResults,
    /// Mesh cells without results.
    Cells,
    AreaOutline,
    Lines,
    /// Regions, storage areas and other polygons.
    Polygons,
    Points,
}

#[derive(Debug, Clone)]
pub struct Layer {
    pub name: String,
    pub kind: LayerKind,
    /// CSV with a `wkt` column.
    pub csv: String,
    pub features: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Layers {
    /// Bottom layer first.
    pub layers: Vec<Layer>,
    /// The projection text stored in the file.
    pub crs: Option<String>,
    pub notes: Vec<String>,
    /// The terrain, land cover and other layers the geometry was made with, as the file names them.
    pub sources: Vec<String>,
}

impl Layers {
    /// Multiplies every coordinate by `factor`.
    pub fn scale(&mut self, factor: f64) {
        for layer in &mut self.layers {
            let mut csv = String::with_capacity(layer.csv.len());
            for line in layer.csv.split_inclusive('\n') {
                // The WKT is the last column and the only text after the last `,"`.
                let (attributes, wkt) = line.split_at(line.rfind(",\"").unwrap_or(line.len()));
                csv.push_str(attributes);
                for word in wkt.split_inclusive([' ', ',', '(', ')', '"']) {
                    let number = word.trim_end_matches([' ', ',', '(', ')', '"']);
                    match number.parse::<f64>() {
                        Ok(v) => {
                            let _ = write!(csv, "{}{}", v * factor, &word[number.len()..]);
                        }
                        Err(_) => csv.push_str(word),
                    }
                }
            }
            layer.csv = csv;
        }
    }
}

fn coordinates(out: &mut String, points: impl Iterator<Item = [f64; 2]>) {
    for (i, [x, y]) in points.enumerate() {
        let comma = if i == 0 { "" } else { ", " };
        let _ = write!(out, "{comma}{x} {y}");
    }
}

fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

fn number(v: Option<f64>) -> String {
    v.filter(|v| v.is_finite())
        .map(|v| v.to_string())
        .unwrap_or_default()
}

fn mesh(s: &ReadOnlyHdfSession, area: &str, notes: &mut Vec<String>) -> Result<Layer, String> {
    let topology = s
        .read_topology_bounded(area, VALUE_BYTES)
        .map_err(|e| e.to_string())?
        .topology;
    if topology.cell_info.nrows() > MAX_CELLS {
        notes.push(format!(
            "2D flow area {area} has more than {MAX_CELLS} cells: only its outline is drawn"
        ));
        let p = s
            .read_mesh_perimeter(area, VALUE_BYTES)
            .map_err(|e| e.to_string())?;
        let mut csv = String::from("name,wkt\n");
        let ring = p.ring;
        let _ = write!(csv, "{},\"POLYGON((", quote(area));
        coordinates(&mut csv, ring.into_iter());
        csv.push_str("))\"\n");
        return Ok(Layer {
            name: format!("{area} outline"),
            kind: LayerKind::AreaOutline,
            csv,
            features: 1,
        });
    }
    let packed = topology
        .assemble(GeometryPolicy::QuarantineInvalid, 2)
        .map_err(|e| e.to_string())?;
    let wse = cell_max_wse(s, area).ok();
    let ground = s
        .read_numeric_bounded(
            &format!("{AREAS}/{area}/Cells Minimum Elevation"),
            None,
            VALUE_BYTES,
        )
        .ok()
        .and_then(|a| floats(&a).ok());
    let mut csv = String::from("cell_id,max_wse,max_depth,wkt\n");
    for (i, id) in packed.cell_ids.iter().enumerate() {
        let cell = *id as usize;
        let w = wse.as_ref().and_then(|v| v.get(cell).copied());
        let g = ground.as_ref().and_then(|v| v.get(cell).copied());
        let depth = w.zip(g).map(|(w, g)| (w - g).max(0.0));
        let _ = write!(csv, "{id},{},{},\"POLYGON((", number(w), number(depth));
        let ring = &packed.coordinates[packed.offsets[i] as usize..packed.offsets[i + 1] as usize];
        coordinates(&mut csv, close(ring.to_vec()).into_iter());
        csv.push_str("))\"\n");
    }
    let has_results = wse.is_some() && ground.is_some();
    Ok(Layer {
        name: if has_results {
            format!("{area} maximum depth")
        } else {
            format!("{area} mesh")
        },
        kind: if has_results {
            LayerKind::CellResults
        } else {
            LayerKind::Cells
        },
        csv,
        features: packed.cell_ids.len(),
    })
}

fn close(mut ring: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    if ring.first() != ring.last() {
        ring.extend(ring.first().copied());
    }
    ring
}

/// Rows of lines from a shared point array: (first column, second column, parts).
fn lines<'a>(
    name: &str,
    header: &str,
    points: &NumericArray,
    rows: impl Iterator<Item = (String, &'a [Range<u64>])>,
) -> Result<Layer, String> {
    let xy = floats(points)?;
    let mut csv = format!("{header},wkt\n");
    let mut features = 0;
    for (attributes, parts) in rows {
        let mut wkt = String::new();
        for part in parts.iter().filter(|p| p.end - p.start > 1) {
            if !wkt.is_empty() {
                wkt.push_str(", ");
            }
            wkt.push('(');
            let part = xy
                .get(part.start as usize * 2..part.end as usize * 2)
                .ok_or("a line's points are outside the table")?;
            coordinates(&mut wkt, part.as_chunks::<2>().0.iter().copied());
            wkt.push(')');
        }
        if !wkt.is_empty() {
            let _ = writeln!(csv, "{attributes},\"MULTILINESTRING({wkt})\"");
            features += 1;
        }
    }
    Ok(Layer {
        name: name.into(),
        kind: LayerKind::Lines,
        csv,
        features,
    })
}

fn one_d(s: &ReadOnlyHdfSession, out: &mut Layers) -> Result<(), String> {
    let centerlines = s
        .one_d_line_family(OneDLineFamily::RiverCenterlines, VALUE_BYTES)
        .map_err(|e| e.to_string())?;
    if let Some(d) = centerlines.value() {
        out.layers.push(lines(
            "River centerlines",
            "row",
            &d.points,
            d.features
                .iter()
                .map(|f| (f.id.row.to_string(), f.parts.as_slice())),
        )?);
    }
    let cuts = s
        .one_d_line_family(OneDLineFamily::CrossSectionCutLines, VALUE_BYTES)
        .map_err(|e| e.to_string())?;
    if let Some(d) = cuts.value() {
        let sections = s.cross_sections(META_BYTES).map_err(|e| e.to_string())?;
        let wse = xs_max_wse(s).unwrap_or_default();
        out.layers.push(lines(
            "Cross sections",
            "river,reach,station,max_wse",
            &d.points,
            d.features.iter().map(|f| {
                let row = f.id.row as usize;
                let (river, reach, station) = sections
                    .sections
                    .get(row)
                    .map_or(("", "", ""), |x| (&x.river, &x.reach, &x.station));
                let attributes = format!(
                    "{},{},{},{}",
                    quote(river),
                    quote(reach),
                    quote(station),
                    number(wse.get(row).map(|w| w.1))
                );
                (attributes, f.parts.as_slice())
            }),
        )?);
    }
    Ok(())
}

fn boundaries(s: &ReadOnlyHdfSession, out: &mut Layers) -> Result<(), String> {
    let bc = s
        .geometry_family(GeometryFamily::BoundaryConditions, VALUE_BYTES)
        .map_err(|e| e.to_string())?;
    if let Some(d) = bc.value() {
        out.layers.push(lines(
            "2D boundary condition lines",
            "name",
            &d.points,
            d.features
                .iter()
                .map(|f| (quote(&f.name), f.parts.as_slice())),
        )?);
    }
    Ok(())
}

/// The text of a table's column.
pub(crate) fn strings(table: &CompoundTable, name: &str) -> Option<Vec<String>> {
    match &table.columns.iter().find(|c| c.name == name)?.value {
        MetadataValue::Strings(v) => Some(v.clone()),
        _ => None,
    }
}

/// How RAS Mapper names a geometry group. `None` for a group drawn by another function.
fn family(group: &str) -> Option<&str> {
    Some(match group {
        "Cross Sections" | "River Centerlines" | "Boundary Condition Lines" => return None,
        "2D Flow Areas" => "2D flow area perimeters",
        "2D Flow Area Break Lines" => "Breaklines",
        "2D Flow Area Refinement Regions" => "Refinement regions",
        "Land Cover (Manning's n)" => "Manning's n regions",
        "Infiltration" => "Infiltration regions",
        "Percent Impervious" => "Percent impervious regions",
        "Storage Areas" => "Storage areas",
        "Structures" => "Structures",
        "River Bank Lines" => "Bank lines",
        "River Edge Lines" => "Edge lines",
        "River Flow Paths" => "Flow paths",
        "Reference Lines" => "Reference lines",
        "Reference Points" => "Reference points",
        // HEC-RAS stores every family alike, so one this program does not know is drawn too.
        other => other,
    })
}

/// The packed rows of `Info` and `Parts`: each feature's parts as ranges of `Points`.
fn packed(info: &[i32], parts: &[i32]) -> Option<Vec<Vec<Range<u64>>>> {
    let parts = parts.as_chunks::<2>().0;
    let info = info.as_chunks::<4>().0;
    // Each part belongs to one feature. Rows that claim more would fill the memory.
    let claimed = info.iter().map(|row| usize::try_from(row[3]).ok());
    let claimed = claimed.sum::<Option<usize>>()?;
    if claimed > parts.len() {
        return None;
    }
    info.iter()
        .map(|[start, count, first, n]| {
            let first = usize::try_from(*first).ok()?;
            let own = parts.get(first..first.checked_add(usize::try_from(*n).ok()?)?)?;
            own.iter()
                .map(|[a, n]| {
                    let (a, n) = (u64::try_from(*a).ok()?, u64::try_from(*n).ok()?);
                    if a + n > u64::try_from(*count).ok()? {
                        return None;
                    }
                    let a = u64::try_from(*start).ok()? + a;
                    Some(a..a + n)
                })
                .collect()
        })
        .collect()
}

/// One geometry group's lines, polygons or points, with the names its table holds.
fn group_layer(s: &ReadOnlyHdfSession, group: &str, label: &str) -> Result<Option<Layer>, String> {
    let root = format!("Geometry/{group}");
    let text = |e: ras_commander_fast_hdf::Error| e.to_string();
    let members = s.group_members(&root).map_err(text)?.datasets;
    let has = |name: &str| members.iter().any(|d| d == name);
    let read = |name: &str| {
        s.read_numeric_bounded(&format!("{root}/{name}"), None, VALUE_BYTES)
            .map_err(text)
    };
    // Any of these names a feature, or says what it is.
    let table = |rows: usize| -> (String, Vec<String>) {
        let mut header = String::from("row");
        let mut cells: Vec<String> = (0..rows).map(|i| i.to_string()).collect();
        let table = has("Attributes")
            .then(|| s.simple_compound(&format!("{root}/Attributes"), META_BYTES))
            .and_then(Result::ok);
        for name in ["Name", "Type", "Connection", "River", "Reach", "RS"] {
            let Some(column) = table.as_ref().and_then(|t| strings(t, name)) else {
                continue;
            };
            if column.len() == rows {
                let _ = write!(header, ",{}", name.to_lowercase());
                for (cell, value) in cells.iter_mut().zip(column) {
                    let _ = write!(cell, ",{}", quote(value.trim()));
                }
            }
        }
        (header, cells)
    };
    if group == "Reference Points" {
        let Some(name) = ["Points", "Polyline Points"].into_iter().find(|n| has(n)) else {
            return Ok(None);
        };
        let xy = floats(&read(name)?)?;
        let (header, cells) = table(xy.len() / 2);
        return Ok(Some(points(label, &header, &cells, &xy)));
    }
    let Some(prefix) = ["Polygon", "Polyline", "Centerline", "Flow Path Lines"]
        .into_iter()
        .find(|p| {
            ["Info", "Parts", "Points"]
                .iter()
                .all(|d| has(&format!("{p} {d}")))
        })
    else {
        return Ok(None);
    };
    let info = read(&format!("{prefix} Info"))?;
    let parts = read(&format!("{prefix} Parts"))?;
    let xy = read(&format!("{prefix} Points"))?;
    let (NumericValues::I32(info), NumericValues::I32(parts)) = (&info.values, &parts.values)
    else {
        return Err("its table of points is not stored as HEC-RAS stores it".into());
    };
    let features = packed(info, parts).ok_or("its table of points is damaged")?;
    let (header, cells) = table(features.len());
    if prefix != "Polygon" {
        let rows = cells.into_iter().zip(features.iter().map(Vec::as_slice));
        return lines(label, &header, &xy, rows).map(Some);
    }
    let xy = floats(&xy)?;
    let xy = xy.as_chunks::<2>().0;
    let mut csv = format!("{header},wkt\n");
    let mut count = 0;
    for (cell, parts) in cells.iter().zip(&features) {
        for part in parts.iter().filter(|p| p.end - p.start > 2) {
            let ring = xy
                .get(part.start as usize..part.end as usize)
                .ok_or("a polygon's points are outside the table")?;
            let _ = write!(csv, "{cell},\"POLYGON((");
            coordinates(&mut csv, close(ring.to_vec()).into_iter());
            csv.push_str("))\"\n");
            count += 1;
        }
    }
    Ok(Some(Layer {
        name: label.into(),
        kind: LayerKind::Polygons,
        csv,
        features: count,
    }))
}

fn points(name: &str, header: &str, cells: &[String], xy: &[f64]) -> Layer {
    let mut csv = format!("{header},wkt\n");
    let xy = xy.as_chunks::<2>().0;
    for (cell, [x, y]) in cells.iter().zip(xy) {
        let _ = writeln!(csv, "{cell},\"POINT({x} {y})\"");
    }
    Layer {
        name: name.into(),
        kind: LayerKind::Points,
        csv,
        features: xy.len(),
    }
}

/// Every other family of lines, regions and points in the geometry.
fn families(s: &ReadOnlyHdfSession, out: &mut Layers) -> Result<(), String> {
    let mut groups = s
        .group_members("Geometry")
        .map_err(|e| e.to_string())?
        .groups;
    // Regions under lines, so that neither hides the other.
    groups.sort_by_key(|g| !(g.contains("Area") || g.contains("Land Cover")));
    for group in groups {
        let Some(label) = family(&group) else {
            continue;
        };
        match group_layer(s, &group, label) {
            Ok(Some(layer)) => out.layers.push(layer),
            Ok(None) => {}
            Err(e) => out.notes.push(format!("{label}: {e}")),
        }
    }
    let cells = "Geometry/2D Flow Areas/Cell Points";
    if let Ok(a) = s.read_numeric_bounded(cells, None, VALUE_BYTES) {
        let xy = floats(&a)?;
        let n = xy.len() / 2;
        if n > MAX_CELLS {
            out.notes.push(format!(
                "Computation points: more than {MAX_CELLS}, so they are not drawn"
            ));
        } else {
            let rows: Vec<String> = (0..n).map(|i| i.to_string()).collect();
            let layer = points("Computation points", "row", &rows, &xy);
            out.layers.push(layer);
        }
    }
    Ok(())
}

/// Reads the layers a file holds. A layer that cannot be read becomes a note.
pub fn read(path: &Path) -> Result<Layers, String> {
    let s = open(path)?;
    let mut out = Layers::default();
    match s.raw_crs_evidence() {
        Ok(r) => {
            out.crs = r
                .evidence
                .iter()
                .map(|e| e.exact_wkt.trim().to_owned())
                .find(|t| !t.is_empty());
        }
        Err(e) => out.notes.push(format!("coordinate system: {e}")),
    }
    for area in areas(&s)? {
        match mesh(&s, &area, &mut out.notes) {
            Ok(l) => out.layers.push(l),
            Err(e) => out.notes.push(format!("2D flow area {area}: {e}")),
        }
    }
    if let Err(e) = families(&s, &mut out) {
        out.notes.push(format!("geometry: {e}"));
    }
    if let Ok(attributes) = s.typed_group_attributes("Geometry") {
        for a in attributes {
            if let (true, MetadataValue::Strings(v)) = (a.name.ends_with(" Filename"), a.value) {
                out.sources.extend(v);
            }
        }
    }
    if let Err(e) = one_d(&s, &mut out) {
        out.notes.push(format!("1D geometry: {e}"));
    }
    if let Err(e) = boundaries(&s, &mut out) {
        out.notes.push(format!("boundary condition lines: {e}"));
    }
    out.layers.retain(|l| l.features > 0);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_rows_outside_their_tables_are_refused() {
        let parts = [0, 3, 0, 2, 2, 2];
        let info = [0, 3, 0, 1, 3, 4, 1, 2];
        assert_eq!(
            packed(&info, &parts),
            Some(vec![vec![0..3], vec![3..5, 5..7]])
        );
        for bad in [[0, 3, 2, 2], [0, 1, 0, 1], [0, -1, 0, 1], [0, 3, -1, 1]] {
            assert_eq!(packed(&bad, &parts), None, "{bad:?}");
        }
    }

    #[test]
    fn scaling_changes_coordinates_and_nothing_else() {
        let csv = "river,station,wkt\n\"Big, \"\"8\"\" 4\",10,\"MULTILINESTRING((2 -4, 1e3 6), (0 1, 2 3))\"\n";
        let mut l = Layers::default();
        l.layers.push(Layer {
            name: "a".into(),
            kind: LayerKind::Lines,
            csv: csv.into(),
            features: 1,
        });
        l.scale(0.5);
        assert_eq!(
            l.layers[0].csv,
            "river,station,wkt\n\"Big, \"\"8\"\" 4\",10,\"MULTILINESTRING((1 -2, 500 3), (0 0.5, 1 1.5))\"\n"
        );
    }
}

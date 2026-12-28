//! Map layers from a plan or geometry HDF, as delimited text with WKT geometry, which RustGIS
//! places with the model's own coordinate system.

use crate::results::{AREAS, areas, cell_max_wse, floats, open, xs_max_wse};
use crate::{META_BYTES, VALUE_BYTES};
use ras_commander_fast_hdf::hdf::lines::GeometryFamily;
use ras_commander_fast_hdf::hdf::xs_geometry::OneDLineFamily;
use ras_commander_fast_hdf::hdf::{NumericArray, ReadOnlyHdfSession};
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

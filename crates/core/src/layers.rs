//! Map layers from a plan or geometry HDF, in the model's own coordinates.

use crate::results::{AREAS, areas, cell_max_wse, floats, open, xs_max_wse};
use crate::tables::clean;
use crate::{META_BYTES, VALUE_BYTES};
use ras_commander_fast_hdf::hdf::lines::GeometryFamily;
use ras_commander_fast_hdf::hdf::metadata::{CompoundTable, MetadataValue};
use ras_commander_fast_hdf::hdf::xs_geometry::OneDLineFamily;
use ras_commander_fast_hdf::hdf::xs1d::CrossSection;
use ras_commander_fast_hdf::hdf::{NumericArray, NumericValues, ReadOnlyHdfSession};
use ras_commander_fast_hdf::mesh::{GeometryPolicy, Topology};
use std::iter::repeat_n;
use std::ops::Range;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    /// Mesh cells. With results they have a column for each of [`MAPS`] that the file holds.
    Cells,
    Lines,
    /// Regions, storage areas and other polygons.
    Polygons,
    Points,
}

/// The layers of a geometry, in the order of RAS Mapper's list and by its names.
const ORDER: [&str; 19] = [
    "Rivers",
    "Junctions",
    "Bank Lines",
    "Flow Paths",
    "Cross Sections",
    "Edge Lines",
    "Storage Areas",
    "Perimeters",
    "Breaklines",
    "Refinement Regions",
    "Cell Faces",
    "Computation Points",
    "Structures",
    "Boundary Condition Lines",
    "Reference Lines",
    "Reference Points",
    "Manning's n Regions",
    "Infiltration Regions",
    "Percent Impervious Regions",
];

/// Whether RAS Mapper has the layer under a geometry's "2D Flow Areas".
pub fn of_2d_area(name: &str) -> bool {
    let place = |name| ORDER.iter().position(|n| *n == name);
    (place("Perimeters")..=place("Computation Points")).contains(&place(name))
}

/// RAS Mapper's maps of a plan's results, with the column that holds the highest value of a cell.
pub const MAPS: [(&str, &str); 3] = [
    ("Depth", "max_depth"),
    ("Velocity", "max_velocity"),
    ("WSE", "max_wse"),
];

/// One value for each feature.
#[derive(Debug, Clone, PartialEq)]
pub enum Column {
    Text(Vec<String>),
    Number(Vec<Option<f64>>),
    Row(Vec<i64>),
}

impl Column {
    /// The values of these rows, in this order.
    fn take(&self, rows: &[usize]) -> Self {
        match self {
            Self::Text(v) => Self::Text(rows.iter().map(|i| v[*i].clone()).collect()),
            Self::Number(v) => Self::Number(rows.iter().map(|i| v[*i]).collect()),
            Self::Row(v) => Self::Row(rows.iter().map(|i| v[*i]).collect()),
        }
    }
}

/// The features' points in one list. A large mesh has millions of them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shapes {
    points: Vec<[f64; 2]>,
    /// Where each part ends in `points`.
    parts: Vec<usize>,
    /// Where each feature ends in `parts`.
    features: Vec<usize>,
}

impl Shapes {
    /// Adds a feature made of these parts.
    pub fn push<P: IntoIterator<Item = [f64; 2]>>(&mut self, parts: impl IntoIterator<Item = P>) {
        for part in parts {
            self.points.extend(part);
            self.parts.push(self.points.len());
        }
        self.features.push(self.parts.len());
    }

    pub fn scale(&mut self, factor: f64) {
        for p in &mut self.points {
            *p = p.map(|v| v * factor);
        }
    }

    pub fn len(&self) -> usize {
        self.features.len()
    }

    pub fn is_empty(&self) -> bool {
        self.features.is_empty()
    }

    /// Each feature's parts.
    pub fn iter(&self) -> impl Iterator<Item = impl Iterator<Item = &[[f64; 2]]>> {
        let start = |ends: &[usize], i: usize| if i == 0 { 0 } else { ends[i - 1] };
        (0..self.features.len()).map(move |i| {
            (start(&self.features, i)..self.features[i])
                .map(move |p| &self.points[start(&self.parts, p)..self.parts[p]])
        })
    }
}

#[derive(Debug, Clone)]
pub struct Layer {
    pub name: String,
    pub kind: LayerKind,
    /// The names of the columns and their values.
    pub columns: Vec<(String, Column)>,
    pub shapes: Shapes,
}

#[derive(Debug, Clone, Default)]
pub struct Layers {
    /// True only where a cell has both a level and a ground height, and no depth.
    pub dry: Vec<bool>,
    /// In the order of RAS Mapper's list, top layer first.
    pub layers: Vec<Layer>,
    /// Whether the file holds results.
    pub results: bool,
    /// The projection text stored in the file.
    pub crs: Option<String>,
    pub notes: Vec<String>,
    /// The terrain, land cover and other layers the geometry was made with, as the file names them.
    pub sources: Vec<String>,
    /// The name of each 2D area and how many of the drawn cells are its own, in their order.
    pub areas: Vec<(String, usize)>,
}

impl Layers {
    /// Multiplies every coordinate by `factor`.
    pub fn scale(&mut self, factor: f64) {
        for layer in &mut self.layers {
            layer.shapes.scale(factor);
        }
    }
}

fn column(name: &str, values: Column) -> (String, Column) {
    (name.into(), values)
}

fn finite(v: Option<f64>) -> Option<f64> {
    v.filter(|v| v.is_finite())
}

/// The cells of every 2D flow area, with the highest values of each. RAS Mapper has the areas in
/// one layer too.
#[derive(Default)]
struct Cells {
    dry: Vec<bool>,
    /// The name of each area and how many cells it has.
    areas: Vec<(String, usize)>,
    id: Vec<i64>,
    /// In the order of [`MAPS`].
    highest: [Vec<Option<f64>>; 3],
    shapes: Shapes,
    results: bool,
}

impl Cells {
    fn add(
        &mut self,
        s: &ReadOnlyHdfSession,
        area: &str,
        notes: &mut Vec<String>,
    ) -> Result<(), String> {
        let topology = s
            .read_topology_bounded(area, VALUE_BYTES)
            .map_err(|e| e.to_string())?
            .topology;
        let packed = topology
            .assemble(GeometryPolicy::QuarantineInvalid, 2)
            .map_err(|e| e.to_string())?;
        let wse = cell_max_wse(s, area).ok();
        let ground = format!("{AREAS}/{area}/Cells Minimum Elevation");
        let ground = s.read_numeric_bounded(&ground, None, VALUE_BYTES).ok();
        let ground = ground.and_then(|a| floats(&a).ok());
        let velocity = cell_max_velocity(s, area, &topology);
        let at = |v: &Option<Vec<f64>>, id: i64| finite(v.as_ref()?.get(id as usize).copied());
        let mut any = false;
        let mut wet = false;
        for (&id, ends) in packed.cell_ids.iter().zip(packed.offsets.windows(2)) {
            let ring = &packed.coordinates[ends[0] as usize..ends[1] as usize];
            self.shapes.push([close(ring)]);
            self.id.push(id);
            let level = at(&wse, id);
            let depth = level.zip(at(&ground, id)).map(|(w, g)| (w - g).max(0.0));
            any |= depth.is_some();
            // A dry cell has the level of its ground, which is not a water surface.
            let is_wet = depth.is_some_and(|d| d > 0.0);
            self.dry.push(depth == Some(0.));
            wet |= is_wet;
            let values = [depth, at(&velocity, id), level];
            for (all, v) in self.highest.iter_mut().zip(values) {
                all.push(v.filter(|_| is_wet));
            }
        }
        self.areas.push((clean(area), packed.cell_ids.len()));
        self.results |= wse.is_some();
        if wse.is_some() && !wet {
            let why = if any {
                "every cell stays dry"
            } else {
                "the file has no maximum water surface for any cell"
            };
            notes.push(format!(
                "2D flow area {area}: {why}, so no depths are drawn"
            ));
        }
        Ok(())
    }

    fn layer(self) -> Layer {
        let mut columns = vec![column("cell_id", Column::Row(self.id))];
        if self.areas.len() > 1 {
            let names = self.areas.into_iter();
            let names = names.flat_map(|(name, cells)| repeat_n(name, cells));
            columns.push(column("area", Column::Text(names.collect())));
        }
        for ((_, name), values) in MAPS.into_iter().zip(self.highest) {
            if values.iter().any(Option::is_some) {
                columns.push(column(name, Column::Number(values)));
            }
        }
        Layer {
            name: "Cell Faces".into(),
            kind: LayerKind::Cells,
            columns,
            shapes: self.shapes,
        }
    }
}

/// The highest velocity at any face of each cell. `None` without velocities in the file.
fn cell_max_velocity(s: &ReadOnlyHdfSession, area: &str, mesh: &Topology) -> Option<Vec<f64>> {
    let faces = face_velocities(s, area)?;
    let cells = mesh.cell_info.rows().into_iter().map(|cell| {
        let own = (cell[0]..cell[0] + cell[1]).filter_map(|i| mesh.cell_faces.get([i as usize, 0]));
        let own = own.filter_map(|face| faces.get(*face as usize));
        own.fold(f64::NAN, |high, v| high.max(v.abs()))
    });
    Some(cells.collect())
}

pub(crate) fn face_velocities(s: &ReadOnlyHdfSession, area: &str) -> Option<Vec<f64>> {
    let name = "Maximum Face Velocity";
    let faces = s.read_mesh_summary_values(area, name, None, META_BYTES, VALUE_BYTES);
    // The value of every face furthest from zero comes first, with the sign of its direction, then
    // its time. A flow that turned is in it: HEC-RAS writes -5 for a face that had -5 and +1.
    floats(&faces.ok()?).ok()
}

/// The ring's points, with the first one again at the end.
pub(crate) fn close(ring: &[[f64; 2]]) -> impl Iterator<Item = [f64; 2]> {
    let first = ring.first().filter(|p| ring.last() != Some(p));
    ring.iter().chain(first).copied()
}

/// Rows of lines from a shared point array. A row without a line is left out.
pub(crate) fn lines<'a>(
    name: &str,
    columns: Vec<(String, Column)>,
    points: &NumericArray,
    rows: impl Iterator<Item = &'a [Range<u64>]>,
) -> Result<Layer, String> {
    let xy = floats(points)?;
    let xy = xy.as_chunks::<2>().0;
    let mut shapes = Shapes::default();
    let mut kept = Vec::new();
    for (row, parts) in rows.enumerate() {
        let parts = parts.iter().filter(|p| p.end - p.start > 1);
        let parts: Option<Vec<_>> = parts
            .map(|p| xy.get(p.start as usize..p.end as usize))
            .collect();
        let parts = parts.ok_or("a line's points are outside the table")?;
        if !parts.is_empty() {
            shapes.push(parts.into_iter().map(|p| p.iter().copied()));
            kept.push(row);
        }
    }
    Ok(Layer {
        name: name.into(),
        kind: LayerKind::Lines,
        columns: taken(&columns, &kept),
        shapes,
    })
}

fn taken(columns: &[(String, Column)], rows: &[usize]) -> Vec<(String, Column)> {
    let all = columns.iter();
    all.map(|(name, c)| (name.clone(), c.take(rows))).collect()
}

fn row_numbers(n: usize) -> (String, Column) {
    column("row", Column::Row((0..n as i64).collect()))
}

fn one_d(s: &ReadOnlyHdfSession, out: &mut Layers) -> Result<(), String> {
    let centerlines = s
        .one_d_line_family(OneDLineFamily::RiverCenterlines, VALUE_BYTES)
        .map_err(|e| e.to_string())?;
    if let Some(d) = centerlines.value() {
        out.layers.push(lines(
            "Rivers",
            vec![row_numbers(d.features.len())],
            &d.points,
            d.features.iter().map(|f| f.parts.as_slice()),
        )?);
    }
    let cuts = s
        .one_d_line_family(OneDLineFamily::CrossSectionCutLines, VALUE_BYTES)
        .map_err(|e| e.to_string())?;
    if let Some(d) = cuts.value() {
        let sections = s.cross_sections(META_BYTES).map_err(|e| e.to_string())?;
        let wse = xs_max_wse(s).unwrap_or_default();
        out.results |= !wse.is_empty();
        let rows = || d.features.iter().map(|f| f.id.row as usize);
        let wse = rows().map(|r| finite(wse.get(r).map(|w| w.1))).collect();
        let text = |of: fn(&CrossSection) -> &String| {
            let all = rows().map(|r| sections.sections.get(r).map(|x| clean(of(x))));
            Column::Text(all.map(Option::unwrap_or_default).collect())
        };
        out.layers.push(lines(
            "Cross Sections",
            vec![
                column("river", text(|x| &x.river)),
                column("reach", text(|x| &x.reach)),
                column("station", text(|x| &x.station)),
                column("max_wse", Column::Number(wse)),
            ],
            &d.points,
            d.features.iter().map(|f| f.parts.as_slice()),
        )?);
    }
    Ok(())
}

fn boundaries(s: &ReadOnlyHdfSession, out: &mut Layers) -> Result<(), String> {
    let bc = s
        .geometry_family(GeometryFamily::BoundaryConditions, VALUE_BYTES)
        .map_err(|e| e.to_string())?;
    if let Some(d) = bc.value() {
        let names = d.features.iter().map(|f| f.name.clone());
        out.layers.push(lines(
            "Boundary Condition Lines",
            vec![column("name", Column::Text(names.collect()))],
            &d.points,
            d.features.iter().map(|f| f.parts.as_slice()),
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
        "2D Flow Areas" => "Perimeters",
        "2D Flow Area Break Lines" => "Breaklines",
        "2D Flow Area Refinement Regions" => "Refinement Regions",
        "Land Cover (Manning's n)" => "Manning's n Regions",
        "Infiltration" => "Infiltration Regions",
        "Percent Impervious" => "Percent Impervious Regions",
        "River Bank Lines" => "Bank Lines",
        "River Edge Lines" => "Edge Lines",
        "River Flow Paths" => "Flow Paths",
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
    let table = |rows: usize| {
        let mut columns = vec![row_numbers(rows)];
        let table = has("Attributes")
            .then(|| s.simple_compound(&format!("{root}/Attributes"), META_BYTES))
            .and_then(Result::ok);
        for name in ["Name", "Type", "Connection", "River", "Reach", "RS"] {
            let values = table.as_ref().and_then(|t| strings(t, name));
            if let Some(values) = values.filter(|v| v.len() == rows) {
                let values = values.iter().map(|v| clean(v)).collect();
                columns.push(column(&name.to_lowercase(), Column::Text(values)));
            }
        }
        columns
    };
    if group == "Reference Points" {
        let Some(name) = ["Points", "Polyline Points"].into_iter().find(|n| has(n)) else {
            return Ok(None);
        };
        let xy = floats(&read(name)?)?;
        return Ok(Some(points(label, table(xy.len() / 2), &xy)));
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
    let columns = table(features.len());
    if prefix != "Polygon" {
        let rows = features.iter().map(Vec::as_slice);
        return lines(label, columns, &xy, rows).map(Some);
    }
    let xy = floats(&xy)?;
    let xy = xy.as_chunks::<2>().0;
    let mut shapes = Shapes::default();
    let mut rows = Vec::new();
    for (row, parts) in features.iter().enumerate() {
        let parts = parts.iter().filter(|p| p.end - p.start > 2);
        let rings: Option<Vec<_>> = parts
            .map(|p| xy.get(p.start as usize..p.end as usize))
            .collect();
        let rings = rings.ok_or("a polygon's points are outside the table")?;
        if !rings.is_empty() {
            shapes.push(rings.into_iter().map(close));
            rows.push(row);
        }
    }
    Ok(Some(Layer {
        name: label.into(),
        kind: LayerKind::Polygons,
        columns: taken(&columns, &rows),
        shapes,
    }))
}

fn points(name: &str, columns: Vec<(String, Column)>, xy: &[f64]) -> Layer {
    let mut shapes = Shapes::default();
    for point in xy.as_chunks::<2>().0 {
        shapes.push([[*point]]);
    }
    Layer {
        name: name.into(),
        kind: LayerKind::Points,
        columns,
        shapes,
    }
}

/// Every other family of lines, regions and points in the geometry.
fn families(
    s: &ReadOnlyHdfSession,
    out: &mut Layers,
    go_on: &dyn Fn() -> Result<(), String>,
) -> Result<(), String> {
    let groups = s.group_members("Geometry").map_err(|e| e.to_string())?;
    for group in groups.groups {
        let Some(label) = family(&group) else {
            continue;
        };
        go_on()?;
        match group_layer(s, &group, label) {
            Ok(Some(layer)) => out.layers.push(layer),
            Ok(None) => {}
            Err(e) => out.notes.push(format!("{label}: {e}")),
        }
    }
    go_on()?;
    let cells = "Geometry/2D Flow Areas/Cell Points";
    if let Ok(a) = s.read_numeric_bounded(cells, None, VALUE_BYTES) {
        let xy = floats(&a)?;
        let layer = points("Computation Points", vec![row_numbers(xy.len() / 2)], &xy);
        out.layers.push(layer);
    }
    Ok(())
}

/// The answer of a reading that nobody waited for any more.
pub const GIVEN_UP: &str = "nobody waits for this";

/// The coordinate system that a file itself states.
pub fn system(path: &Path) -> Result<Option<String>, String> {
    stated(&open(path)?)
}

fn stated(s: &ReadOnlyHdfSession) -> Result<Option<String>, String> {
    let found = s.raw_crs_evidence().map_err(|e| e.to_string())?;
    let mut texts = found.evidence.iter().map(|e| e.exact_wkt.trim());
    Ok(texts.find(|t| !t.is_empty()).map(str::to_owned))
}

/// Reads the layers a file holds. A layer that cannot be read becomes a note.
pub fn read(path: &Path) -> Result<Layers, String> {
    read_while(path, &|| true)
}

/// Reads them as long as somebody wants them. The reading of a large mesh is given up between its
/// parts, not within one.
pub fn read_while(path: &Path, wanted: &dyn Fn() -> bool) -> Result<Layers, String> {
    let go_on = || wanted().then_some(()).ok_or_else(|| GIVEN_UP.to_owned());
    go_on()?;
    let s = open(path)?;
    let mut out = Layers::default();
    match stated(&s) {
        Ok(crs) => out.crs = crs,
        Err(e) => out.notes.push(format!("coordinate system: {e}")),
    }
    let mut cells = Cells::default();
    for area in areas(&s)? {
        go_on()?;
        if let Err(e) = cells.add(&s, &area, &mut out.notes) {
            out.notes.push(format!("2D flow area {area}: {e}"));
        }
    }
    go_on()?;
    out.results = cells.results;
    out.dry = std::mem::take(&mut cells.dry);
    out.areas = cells.areas.clone();
    out.layers.push(cells.layer());
    go_on()?;
    match families(&s, &mut out, &go_on) {
        Err(e) if e == GIVEN_UP => return Err(e),
        Err(e) => out.notes.push(format!("geometry: {e}")),
        Ok(()) => {}
    }
    if let Ok(attributes) = s.typed_group_attributes("Geometry") {
        for a in attributes {
            if let (true, MetadataValue::Strings(v)) = (a.name.ends_with(" Filename"), a.value) {
                out.sources.extend(v);
            }
        }
    }
    go_on()?;
    if let Err(e) = one_d(&s, &mut out) {
        out.notes.push(format!("1D geometry: {e}"));
    }
    go_on()?;
    if let Err(e) = boundaries(&s, &mut out) {
        out.notes.push(format!("boundary condition lines: {e}"));
    }
    out.layers.retain(|l| !l.shapes.is_empty());
    let place = |l: &Layer| ORDER.iter().position(|n| *n == l.name);
    out.layers.sort_by_key(|l| place(l).unwrap_or(ORDER.len()));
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
    fn a_file_that_is_cut_off_is_called_that() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/mesh-2d-no-xs.hdf");
        let bytes = std::fs::read(data).unwrap();
        let file = std::env::temp_dir().join(format!("ras-gui-cut-{}.hdf", std::process::id()));
        let name = file.file_name().unwrap().to_string_lossy();
        let said = Err(format!("{name} is cut off or still being written"));
        for size in [0, bytes.len() / 2, bytes.len() - 1] {
            std::fs::write(&file, &bytes[..size]).unwrap();
            assert_eq!(read(&file).map(drop), said);
            assert_eq!(crate::results::summary(&file).map(drop), said);
        }
        std::fs::write(&file, &bytes).unwrap();
        assert!(read(&file).is_ok());
        std::fs::remove_file(&file).unwrap();
        let gone = read(&file).map(drop).unwrap_err();
        assert!(gone.contains("cannot be read"), "{gone}");
    }

    #[test]
    fn reading_ends_when_nobody_waits_for_it_any_more() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/mesh-2d-no-xs.hdf");
        let asked = std::cell::Cell::new(0);
        let count = || asked.set(asked.get() + 1);
        read_while(&file, &|| (count(), true).1).unwrap();
        // At the start, for the area, after it, before its lines, for each other family and the
        // points, and before the 1D geometry and the boundaries.
        let all = asked.replace(0);
        assert_eq!(
            all, 8,
            "a part is read without asking, or there is a new one"
        );
        for most in 0..all {
            let read = read_while(&file, &|| (count(), asked.get() <= most).1);
            assert_eq!(read.err().as_deref(), Some(GIVEN_UP));
            assert_eq!(asked.replace(0), most + 1, "it went on");
        }
    }

    #[test]
    fn scaling_changes_every_coordinate() {
        let mut shapes = Shapes::default();
        shapes.push([vec![[2.0, -4.0], [1e3, 6.0]], vec![[0.0, 1.0], [2.0, 3.0]]]);
        shapes.push([[[8.0, 8.0]]]);
        let mut l = Layers::default();
        l.layers.push(Layer {
            name: "a".into(),
            kind: LayerKind::Lines,
            columns: vec![row_numbers(2)],
            shapes,
        });
        l.scale(0.5);
        let features: Vec<Vec<&[[f64; 2]]>> =
            l.layers[0].shapes.iter().map(Iterator::collect).collect();
        let first: [&[[f64; 2]]; 2] = [&[[1.0, -2.0], [500.0, 3.0]], &[[0.0, 0.5], [1.0, 1.5]]];
        assert_eq!(features, [first.to_vec(), vec![&[[4.0, 4.0]]]]);
    }

    #[test]
    fn rows_without_a_shape_leave_their_values_out_too() {
        let columns = [
            column("name", Column::Text(vec!["a".into(), "b".into()])),
            column("max_wse", Column::Number(vec![None, Some(2.0)])),
        ];
        assert_eq!(
            taken(&columns, &[1, 1]),
            [
                column("name", Column::Text(vec!["b".into(), "b".into()])),
                column("max_wse", Column::Number(vec![Some(2.0), Some(2.0)])),
            ]
        );
    }
}

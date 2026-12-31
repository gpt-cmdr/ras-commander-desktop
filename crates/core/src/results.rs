//! What a plan HDF holds, and a quick comparison of two.

use crate::{META_BYTES, VALUE_BYTES};
use ras_commander_fast_hdf::hdf::mesh_geometry::MeshGeometryField;
use ras_commander_fast_hdf::hdf::metadata::MetadataValue;
use ras_commander_fast_hdf::hdf::{NumericArray, NumericValues, ReadOnlyHdfSession};
use std::path::Path;

pub(crate) const AREAS: &str = "Geometry/2D Flow Areas";
pub(crate) const MAX_WSE: &str = "Maximum Water Surface";
const XS: &str = "Cross Sections";

/// Largest maximum water surface of one 2D flow area or of the cross sections.
#[derive(Debug, Clone, PartialEq)]
pub struct Peak {
    pub name: String,
    /// Computation cells (without HEC-RAS's ghost cells) or cross sections.
    pub elements: usize,
    pub highest_wse: f64,
    pub at: String,
}

#[derive(Debug, Clone, Default)]
pub struct Summary {
    /// Run attributes as stored: (group, name, value).
    pub attributes: Vec<(String, String, String)>,
    pub peaks: Vec<Peak>,
    pub notes: Vec<String>,
}

/// Difference in maximum water surface between two results of the same plan.
#[derive(Debug, Clone, PartialEq)]
pub struct Difference {
    pub name: String,
    /// Those with a value. What neither of the two results has one for is left out.
    pub elements: usize,
    pub identical: usize,
    pub largest: f64,
    pub at: String,
}

/// Opens an HDF file. One that is cut off is not read at all: some of it could be, and then a part
/// would pass for the whole.
pub(crate) fn open(path: &Path) -> Result<ReadOnlyHdfSession, String> {
    crate::prepared::whole(path)?;
    ReadOnlyHdfSession::open(path).map_err(|e| format!("{}: {e}", path.display()))
}

pub(crate) fn floats(a: &NumericArray) -> Result<Vec<f64>, String> {
    match &a.values {
        NumericValues::F32(v) => Ok(v.iter().map(|x| f64::from(*x)).collect()),
        NumericValues::F64(v) => Ok(v.clone()),
        _ => Err("expected floating-point values".into()),
    }
}

/// The names of the 2D flow areas that hold a mesh.
pub(crate) fn areas(s: &ReadOnlyHdfSession) -> Result<Vec<String>, String> {
    let root = s.group_members("Geometry").map_err(|e| e.to_string())?;
    if !root.groups.iter().any(|g| g == "2D Flow Areas") {
        return Ok(Vec::new());
    }
    let groups = s.group_members(AREAS).map_err(|e| e.to_string())?.groups;
    let mut out = Vec::new();
    for g in groups {
        let members = s
            .group_members(&format!("{AREAS}/{g}"))
            .map_err(|e| e.to_string())?;
        if members
            .datasets
            .iter()
            .any(|d| d == "Cells Face and Orientation Info")
        {
            out.push(g);
        }
    }
    Ok(out)
}

/// Cells of an area that HEC-RAS computes: the ones after them in the tables are ghost cells,
/// which list a single face.
fn real_cells(s: &ReadOnlyHdfSession, area: &str) -> Result<usize, String> {
    let info = s
        .read_numeric_bounded(
            &format!("{AREAS}/{area}/Cells Face and Orientation Info"),
            None,
            VALUE_BYTES,
        )
        .map_err(|e| e.to_string())?;
    match &info.values {
        NumericValues::I32(v) => Ok(v.as_chunks::<2>().0.iter().take_while(|c| c[1] > 1).count()),
        _ => Err("unexpected cell table type".into()),
    }
}

/// The first stored row of a summary, which holds the values (a second row holds their times).
fn first_row(a: &NumericArray) -> Result<Vec<f64>, String> {
    let n = *a.shape.last().unwrap_or(&0) as usize;
    let mut v = floats(a)?;
    v.truncate(n);
    Ok(v)
}

/// Maximum water surface of every computation cell, in cell order.
pub(crate) fn cell_max_wse(s: &ReadOnlyHdfSession, area: &str) -> Result<Vec<f64>, String> {
    let a = s
        .read_mesh_summary_values(area, MAX_WSE, None, META_BYTES, VALUE_BYTES)
        .map_err(|e| e.to_string())?;
    let mut v = first_row(&a)?;
    v.truncate(real_cells(s, area)?);
    Ok(v)
}

/// (river reach station, maximum water surface) of every cross section, in stored order; empty
/// without 1D results or when placeholder results have no cross sections in a 2D model.
pub(crate) fn xs_max_wse(s: &ReadOnlyHdfSession) -> Result<Vec<(String, f64)>, String> {
    Ok(xs_max_wse_with_omitted(s)?.0)
}

fn xs_max_wse_with_omitted(s: &ReadOnlyHdfSession) -> Result<(Vec<(String, f64)>, usize), String> {
    let inventory = s
        .one_d_summary_inventory(META_BYTES)
        .map_err(|e| e.to_string())?;
    let Some(variable) = inventory
        .variables
        .iter()
        .find(|v| v.family == XS && v.name == MAX_WSE)
    else {
        return Ok((Vec::new(), 0));
    };
    let geometry = s.group_members("Geometry").map_err(|e| e.to_string())?;
    if !geometry
        .groups
        .iter()
        .chain(&geometry.datasets)
        .any(|name| name == XS)
        && !areas(s)?.is_empty()
    {
        let values = s
            .read_numeric_bounded(&variable.path, None, VALUE_BYTES)
            .map_err(|e| e.to_string())?;
        return Ok((Vec::new(), first_row(&values)?.len()));
    }
    let sections = s.cross_sections(META_BYTES).map_err(|e| e.to_string())?;
    let values = s
        .read_one_d_summary(XS, MAX_WSE, None, META_BYTES, VALUE_BYTES)
        .map_err(|e| e.to_string())?;
    let values = first_row(&values.values)?;
    if values.len() != sections.sections.len() {
        return Err(format!(
            "{} cross sections but {} maximum water surfaces",
            sections.sections.len(),
            values.len()
        ));
    }
    Ok((
        sections
            .sections
            .iter()
            .zip(values)
            .map(|(x, v)| (format!("{} {} {}", x.river, x.reach, x.station), v))
            .collect(),
        0,
    ))
}

fn omitted_note(count: usize) -> String {
    if count == 1 {
        "1 cross section in the results is not in this model, so it is left out.".into()
    } else {
        format!(
            "{count} cross sections in the results are not in this model, so they are left out."
        )
    }
}

fn peak(name: &str, values: impl Iterator<Item = (String, f64)>) -> Peak {
    let mut elements = 0;
    let mut best = (String::new(), f64::NAN);
    for (at, v) in values {
        elements += 1;
        if v > best.1 || best.1.is_nan() {
            best = (at, v);
        }
    }
    Peak {
        name: name.into(),
        elements,
        highest_wse: best.1,
        at: best.0,
    }
}

fn cells(values: Vec<f64>) -> impl Iterator<Item = (String, f64)> {
    values
        .into_iter()
        .enumerate()
        .map(|(i, v)| (format!("cell {i}"), v))
}

pub(crate) fn text(v: &MetadataValue) -> String {
    let join = |v: Vec<String>| v.join(", ");
    match v {
        MetadataValue::Signed(v) => join(v.iter().map(ToString::to_string).collect()),
        MetadataValue::Unsigned(v) => join(v.iter().map(ToString::to_string).collect()),
        MetadataValue::Float(v) => join(v.iter().map(ToString::to_string).collect()),
        MetadataValue::Strings(v) => v.join(", "),
        _ => "(not readable)".into(),
    }
}

/// Reads a results summary. A part that cannot be read becomes a note, never an empty value.
pub fn summary(path: &Path) -> Result<Summary, String> {
    let s = open(path)?;
    let mut out = Summary::default();
    match s.run_summary(META_BYTES) {
        Ok(r) if r.is_supported() => {
            for g in r.value().into_iter().flatten() {
                let group = g.path.rsplit('/').next().unwrap_or(&g.path).to_owned();
                for a in &g.attributes {
                    out.attributes
                        .push((group.clone(), a.name.clone(), text(&a.value)));
                }
            }
        }
        Ok(_) => return Err("this file holds no unsteady results".into()),
        Err(e) => out.notes.push(format!("run summary: {e}")),
    }
    for area in areas(&s)? {
        match cell_max_wse(&s, &area) {
            Ok(v) => out.peaks.push(peak(&area, cells(v))),
            Err(e) => out.notes.push(format!("2D flow area {area}: {e}")),
        }
    }
    match xs_max_wse_with_omitted(&s) {
        Ok((v, omitted)) => {
            if omitted > 0 {
                out.notes.push(omitted_note(omitted));
            }
            if !v.is_empty() {
                out.peaks.push(peak(XS, v.into_iter()));
            }
        }
        Err(e) => out.notes.push(format!("cross sections: {e}")),
    }
    Ok(out)
}

/// `at` names an element. Both have the same ones, in the same order.
fn difference(
    name: &str,
    a: &[f64],
    b: &[f64],
    at: impl Fn(usize) -> String,
) -> Result<Difference, String> {
    if a.len() != b.len() {
        return Err(format!(
            "{name}: {} maximum water surfaces in one and {} in the other",
            a.len(),
            b.len()
        ));
    }
    let mut out = Difference {
        name: name.into(),
        elements: 0,
        identical: 0,
        largest: 0.0,
        at: String::new(),
    };
    let mut worst = None;
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if x.is_nan() && y.is_nan() {
            continue;
        }
        out.elements += 1;
        if x.to_bits() == y.to_bits() {
            out.identical += 1;
            continue;
        }
        let d = (x - y).abs();
        if d.is_nan() {
            return Err(format!("{name}: {} has a value in only one of them", at(i)));
        }
        if d > out.largest {
            out.largest = d;
            worst = Some(i);
        }
    }
    out.at = worst.map(at).unwrap_or_default();
    Ok(out)
}

/// Why two 2D flow areas of one name are not the same mesh. A remeshed area can keep its number of
/// cells, so their places and what they border on are compared.
fn other_mesh(
    a: &ReadOnlyHdfSession,
    b: &ReadOnlyHdfSession,
    area: &str,
) -> Result<Option<String>, String> {
    let (n, m) = (real_cells(a, area)?, real_cells(b, area)?);
    if n != m {
        return Ok(Some(format!(
            "2D flow area {area} has {n} cells in one and {m} in the other"
        )));
    }
    let same = a
        .compare_mesh_identity(b, area, META_BYTES, VALUE_BYTES)
        .map_err(|e| format!("the meshes of 2D flow area {area} could not be compared: {e}"))?;
    // HEC-RAS versions may round the lengths of the same faces differently.
    let other = same.first_mismatch;
    let other = other.filter(|m| m.field != MeshGeometryField::FaceNormalsAndLength);
    Ok(other.map(|_| {
        format!("2D flow area {area} has another mesh, though with the same number of cells")
    }))
}

pub(crate) fn length_unit(s: &ReadOnlyHdfSession) -> Result<&'static str, String> {
    let stated = s.unit_system_evidence("/").map_err(|e| e.to_string())?;
    match stated.value.value().map_or("", |s| s.trim()) {
        "US Customary" => Ok("ft"),
        "SI Units" | "SI Metric" => Ok("m"),
        _ => Err(format!(
            "{} doesn't say whether it is in feet or in metres",
            s.path().display()
        )),
    }
}

/// A comparison and any results left out of it.
#[derive(Debug, Clone)]
pub struct Comparison {
    /// `ft` or `m`, as both files say.
    pub unit: &'static str,
    pub rows: Vec<Difference>,
    pub notes: Vec<String>,
}

/// Compares maximum water surfaces on the same mesh and cross sections. Placeholder cross section
/// results without geometry in a 2D model are left out and noted.
pub fn compare(a: &Path, b: &Path) -> Result<Comparison, String> {
    let (a, b) = (open(a)?, open(b)?);
    let unit = length_unit(&a)?;
    if unit != length_unit(&b)? {
        return Err("one is in feet and the other in metres".into());
    }
    let names = areas(&a)?;
    if names != areas(&b)? {
        return Err("they have different 2D flow areas".into());
    }
    let mut out = Vec::new();
    for area in names {
        if let Some(why) = other_mesh(&a, &b, &area)? {
            return Err(why);
        }
        let (x, y) = (cell_max_wse(&a, &area)?, cell_max_wse(&b, &area)?);
        out.push(difference(&area, &x, &y, |i| format!("cell {i}"))?);
    }
    let ((x, omitted_a), (y, omitted_b)) =
        (xs_max_wse_with_omitted(&a)?, xs_max_wse_with_omitted(&b)?);
    let places = |v: &[(String, f64)]| v.iter().map(|x| x.0.clone()).collect::<Vec<_>>();
    if places(&x) != places(&y) {
        return Err("they have different cross sections".into());
    }
    if !x.is_empty() {
        let values = |v: &[(String, f64)]| v.iter().map(|x| x.1).collect::<Vec<_>>();
        out.push(difference(XS, &values(&x), &values(&y), |i| {
            x[i].0.clone()
        })?);
    }
    let omitted = omitted_a.max(omitted_b);
    let notes = if omitted > 0 {
        vec![omitted_note(omitted)]
    } else {
        Vec::new()
    };
    Ok(Comparison {
        unit,
        rows: out,
        notes,
    })
}

/// The most two maximum water surfaces may differ, in `unit`, and still be called a match.
pub fn tolerance(unit: &str) -> f64 {
    if unit == "ft" { 0.01 } else { 0.003 }
}

/// The largest of the differences, or `None` when nothing was compared.
pub fn worst(rows: &[Difference]) -> Option<&Difference> {
    let compared = rows.iter().filter(|d| d.elements > 0);
    compared.max_by(|a, b| a.largest.total_cmp(&b.largest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(a: &[f64], b: &[f64]) -> Result<Difference, String> {
        difference("a", a, b, |i| format!("cell {i}"))
    }

    #[test]
    fn difference_finds_the_worst_cell() {
        let d = rows(&[1.0, 2.0, 3.0], &[1.0, 2.5, 2.9]).unwrap();
        assert_eq!((d.identical, d.largest, d.at.as_str()), (1, 0.5, "cell 1"));
    }

    #[test]
    fn difference_refuses_one_sided_values_and_counts_no_missing_ones() {
        const NONE: f64 = f64::NAN;
        assert!(rows(&[1.0], &[1.0, 2.0]).is_err());
        assert!(rows(&[NONE], &[1.0]).is_err());
        let d = rows(&[NONE, 1.0], &[NONE, 1.0]).unwrap();
        assert_eq!((d.elements, d.identical), (1, 1));
        assert_eq!(worst(&[rows(&[NONE], &[NONE]).unwrap()]), None);
    }

    #[test]
    fn worst_is_the_largest_of_what_was_compared() {
        assert_eq!(worst(&[]), None);
        assert_eq!(worst(&[rows(&[], &[]).unwrap()]), None);
        let two = [rows(&[1.0], &[1.5]), rows(&[1.0], &[1.25])].map(Result::unwrap);
        assert_eq!(worst(&two).unwrap().largest, 0.5);
    }

    /// `mesh.hdf` has three cells, one of them dry, and two cross sections.
    #[test]
    fn results_are_compared_on_the_same_mesh_only() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/mesh.hdf");
        let bytes = std::fs::read(&here).unwrap();
        let other = std::env::temp_dir().join(format!("ras-gui-mesh-{}.hdf", std::process::id()));
        // Everything of `old` in the file becomes `new`, of the same length.
        let against = |old: &[u8], new: &[u8]| {
            let mut changed = bytes.clone();
            let places = 0..=bytes.len() - old.len();
            let places = places.filter(|&i| bytes[i..].starts_with(old));
            for i in places {
                changed[i..i + old.len()].copy_from_slice(new);
            }
            assert!(old == new || changed != bytes);
            std::fs::write(&other, changed).unwrap();
            compare(&here, &other)
        };
        let same = against(b"", b"").unwrap().rows;
        let seen: Vec<_> = same.iter().map(|d| (d.elements, d.identical)).collect();
        assert_eq!(
            seen,
            [(2, 2), (2, 2)],
            "a dry cell is not a cell that agrees"
        );
        let higher = against(&7.5_f32.to_le_bytes(), &7.75_f32.to_le_bytes()).unwrap();
        assert_eq!(worst(&higher.rows).unwrap().at, "White Upper 900");
        let moved = against(&15_f64.to_le_bytes(), &14_f64.to_le_bytes()).unwrap_err();
        assert!(moved.contains("another mesh"), "{moved}");
        let fewer = [[4_i32, 2], [6, 1]].map(|r| r.map(i32::to_le_bytes).concat());
        let fewer = against(&fewer[0], &fewer[1]).unwrap_err();
        assert!(fewer.contains("3 cells in one and 2"), "{fewer}");
        let named = against(b"1000\0", b"1100\0").unwrap_err();
        assert!(named.contains("cross sections"), "{named}");
        assert_eq!(against(b"", b"").unwrap().unit, "ft");
        for (stated, why) in [
            (
                b"SI Units\0\0\0\0",
                "one is in feet and the other in metres",
            ),
            (
                b"Fathoms\0\0\0\0\0",
                "doesn't say whether it is in feet or in metres",
            ),
        ] {
            let units = against(b"US Customary", stated).unwrap_err();
            assert!(units.contains(why), "{units}");
        }
        for stated in [b"SI Units\0\0\0\0", b"SI Units  \0\0"] {
            against(b"US Customary", stated).unwrap_err();
            assert_eq!(compare(&other, &other).unwrap().unit, "m");
        }
        std::fs::remove_file(&other).unwrap();
    }

    #[test]
    fn two_dimensional_results_ignore_placeholder_cross_sections() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
        let placeholder = data.join("mesh-2d-placeholder.hdf");
        let no_xs = data.join("mesh-2d-no-xs.hdf");
        for other in [&placeholder, &no_xs] {
            for (a, b) in [(&placeholder, other), (other, &placeholder)] {
                let comparison = compare(a, b).unwrap();
                assert_eq!(
                    comparison.notes,
                    [
                        "2 cross sections in the results are not in this model, so they are left out."
                    ]
                );
                assert_eq!(comparison.rows.len(), 1);
                let row = &comparison.rows[0];
                assert_eq!(
                    (row.name.as_str(), row.elements, row.identical, row.largest),
                    ("Area", 2, 2, 0.0)
                );
            }
        }
        let one = data.join("mesh-one-xs.hdf");
        let single = compare(&one, &no_xs).unwrap();
        assert_eq!(
            single.notes,
            ["1 cross section in the results is not in this model, so it is left out."]
        );
        let both = compare(&one, &placeholder).unwrap();
        assert_eq!(
            both.notes,
            ["2 cross sections in the results are not in this model, so they are left out."]
        );
        let result = summary(&placeholder).unwrap();
        assert_eq!(result.peaks.len(), 1);
        assert_eq!(
            (result.peaks[0].name.as_str(), result.peaks[0].highest_wse),
            ("Area", 7.0)
        );
        assert!(compare(&placeholder, &data.join("mesh.hdf")).is_err());
        assert_eq!(
            result.notes,
            ["2 cross sections in the results are not in this model, so they are left out."]
        );
        let broken = data.join("mesh-broken-xs.hdf");
        assert!(compare(&broken, &broken).is_err());
        assert!(
            summary(&broken)
                .unwrap()
                .notes
                .iter()
                .any(|n| n.contains("cross sections:"))
        );
        let mismatch = data.join("mesh-mismatched-xs.hdf");
        assert!(
            compare(&mismatch, &mismatch)
                .unwrap_err()
                .contains("2 cross sections but 1")
        );
    }

    #[test]
    fn missing_sections_note_uses_plain_words() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
        for (file, note) in [
            (
                "mesh-one-xs.hdf",
                "1 cross section in the results is not in this model, so it is left out.",
            ),
            (
                "mesh-2d-placeholder.hdf",
                "2 cross sections in the results are not in this model, so they are left out.",
            ),
        ] {
            assert_eq!(summary(&data.join(file)).unwrap().notes, [note]);
        }
    }

    #[test]
    fn missing_sections_without_a_mesh_are_an_error() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/mesh-1d-missing.hdf");
        assert!(compare(&data, &data).is_err());
    }

    #[test]
    fn unreadable_placeholder_values_are_an_error() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/mesh-invalid-xs.hdf");
        assert!(compare(&data, &data).is_err());
    }

    #[test]
    fn peak_skips_nan() {
        let values = cells(vec![f64::NAN, 2.0, 1.0]);
        assert_eq!(peak("a", values).at, "cell 1");
    }
}

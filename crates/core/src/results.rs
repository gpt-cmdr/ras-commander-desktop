//! What a plan HDF holds, and a quick comparison of two.

use crate::{META_BYTES, VALUE_BYTES};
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
    pub elements: usize,
    pub identical: usize,
    pub largest: f64,
    pub at: String,
}

pub(crate) fn open(path: &Path) -> Result<ReadOnlyHdfSession, String> {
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
/// without 1D results.
pub(crate) fn xs_max_wse(s: &ReadOnlyHdfSession) -> Result<Vec<(String, f64)>, String> {
    let inventory = s
        .one_d_summary_inventory(META_BYTES)
        .map_err(|e| e.to_string())?;
    if !inventory
        .variables
        .iter()
        .any(|v| v.family == XS && v.name == MAX_WSE)
    {
        return Ok(Vec::new());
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
    Ok(sections
        .sections
        .iter()
        .zip(values)
        .map(|(x, v)| (format!("{} {} {}", x.river, x.reach, x.station), v))
        .collect())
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
    match xs_max_wse(&s) {
        Ok(v) if v.is_empty() => {}
        Ok(v) => out.peaks.push(peak(XS, v.into_iter())),
        Err(e) => out.notes.push(format!("cross sections: {e}")),
    }
    Ok(out)
}

fn difference(name: &str, a: &[(String, f64)], b: &[(String, f64)]) -> Result<Difference, String> {
    if a.len() != b.len() || a.iter().zip(b).any(|(x, y)| x.0 != y.0) {
        return Err(format!("{name}: the two files have different elements"));
    }
    let mut out = Difference {
        name: name.into(),
        elements: a.len(),
        identical: 0,
        largest: 0.0,
        at: String::new(),
    };
    for ((at, x), (_, y)) in a.iter().zip(b) {
        if x.to_bits() == y.to_bits() {
            out.identical += 1;
            continue;
        }
        let d = (x - y).abs();
        if d.is_nan() {
            return Err(format!("{name}: {at} has a value in only one of the files"));
        }
        if d > out.largest {
            out.largest = d;
            out.at.clone_from(at);
        }
    }
    Ok(out)
}

/// Compares maximum water surfaces. A quick check of one variable, not an equivalence test.
pub fn compare(a: &Path, b: &Path) -> Result<Vec<Difference>, String> {
    let (a, b) = (open(a)?, open(b)?);
    let names = areas(&a)?;
    if names != areas(&b)? {
        return Err("the two files have different 2D flow areas".into());
    }
    let mut out = Vec::new();
    for area in names {
        let x: Vec<_> = cells(cell_max_wse(&a, &area)?).collect();
        let y: Vec<_> = cells(cell_max_wse(&b, &area)?).collect();
        out.push(difference(&area, &x, &y)?);
    }
    let (x, y) = (xs_max_wse(&a)?, xs_max_wse(&b)?);
    if !(x.is_empty() && y.is_empty()) {
        out.push(difference(XS, &x, &y)?);
    }
    Ok(out)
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

    fn v(values: &[f64]) -> Vec<(String, f64)> {
        cells(values.to_vec()).collect()
    }

    #[test]
    fn difference_finds_the_worst_cell() {
        let d = difference("a", &v(&[1.0, 2.0, 3.0]), &v(&[1.0, 2.5, 2.9])).unwrap();
        assert_eq!((d.identical, d.largest, d.at.as_str()), (1, 0.5, "cell 1"));
    }

    #[test]
    fn difference_refuses_other_shapes_and_one_sided_nan() {
        assert!(difference("a", &v(&[1.0]), &v(&[1.0, 2.0])).is_err());
        assert!(difference("a", &v(&[f64::NAN]), &v(&[1.0])).is_err());
        assert_eq!(
            difference("a", &v(&[f64::NAN]), &v(&[f64::NAN]))
                .unwrap()
                .identical,
            1
        );
    }

    #[test]
    fn worst_is_the_largest_of_what_was_compared() {
        let row = |a: &[f64], b: &[f64]| difference("a", &v(a), &v(b)).unwrap();
        assert_eq!(worst(&[]), None);
        assert_eq!(worst(&[row(&[], &[])]), None);
        let rows = [row(&[1.0], &[1.5]), row(&[1.0], &[1.25])];
        assert_eq!(worst(&rows).unwrap().largest, 0.5);
    }

    #[test]
    fn peak_skips_nan() {
        assert_eq!(peak("a", v(&[f64::NAN, 2.0, 1.0]).into_iter()).at, "cell 1");
    }
}

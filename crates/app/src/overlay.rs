//! Two classification rasters combined into one, as RAS Mapper does for an infiltration layer.

use rustgis_engine::data::raster::{ColorHint, Crs, GeoTransform, Raster, geotiff, read_path_with};
use std::collections::HashMap;
use std::path::PathBuf;

/// Most cells of a combined raster. A larger one is drawn with larger cells.
const MAX_CELLS: f64 = 40e6;
/// The value of cells whose two classes the infiltration table does not name.
const UNNAMED: f32 = -9999.0;

pub type Source = (PathBuf, HashMap<i64, String>);

/// A GeoTIFF of class IDs, and what is drawn differently from RAS Mapper.
pub fn combine(
    first: &Source,
    second: &Source,
    classes: &HashMap<(String, String), i64>,
    crs: &str,
) -> Result<(Vec<u8>, Vec<String>), String> {
    let read = |s: &Source| {
        read_path_with(&s.0, None, Some(crs)).map_err(|e| format!("{}: {e}", s.0.display()))
    };
    let (raster, notes) = overlay(&read(first)?, &first.1, &read(second)?, &second.1, classes)?;
    let file = geotiff::write(&raster, 0).map_err(|e| e.to_string())?;
    Ok((file, notes))
}

/// West, south, east and north.
fn edges(r: &Raster) -> [f64; 4] {
    let t = r.transform;
    let (x, y) = (
        t.origin_x + f64::from(r.width) * t.pixel_width,
        t.origin_y + f64::from(r.height) * t.pixel_height,
    );
    [
        t.origin_x.min(x),
        t.origin_y.min(y),
        t.origin_x.max(x),
        t.origin_y.max(y),
    ]
}

fn overlay(
    a: &Raster,
    a_names: &HashMap<i64, String>,
    b: &Raster,
    b_names: &HashMap<i64, String>,
    classes: &HashMap<(String, String), i64>,
) -> Result<(Raster, Vec<String>), String> {
    if a.crs != b.crs {
        return Err("the two layers it comes from use different coordinate systems".into());
    }
    let (ea, eb) = (edges(a), edges(b));
    let [west, south] = [ea[0].max(eb[0]), ea[1].max(eb[1])];
    let [east, north] = [ea[2].min(eb[2]), ea[3].min(eb[3])];
    if west >= east || south >= north {
        return Err("the two layers it comes from do not overlap".into());
    }
    let finest = [a, b]
        .iter()
        .flat_map(|r| {
            [
                r.transform.pixel_width.abs(),
                r.transform.pixel_height.abs(),
            ]
        })
        .fold(f64::INFINITY, f64::min);
    let cells = (east - west) / finest * ((north - south) / finest);
    let size = finest * (cells / MAX_CELLS).sqrt().max(1.0);
    let mut notes = Vec::new();
    if size > finest || a.overview.is_some() || b.overview.is_some() {
        notes.push("It is large, so it is drawn with larger cells than its sources.".into());
    }
    let (width, height) = (
        ((east - west) / size).ceil() as u32,
        ((north - south) / size).ceil() as u32,
    );
    // The class of each pair of pixel values, found once.
    let mut pairs: HashMap<(i64, i64), f32> = HashMap::new();
    let mut unnamed = 0_u64;
    let mut out = Vec::with_capacity(width as usize * height as usize);
    let position = |r: &Raster, x: f64, y: f64| {
        let t = r.transform;
        (
            ((x - t.origin_x) / t.pixel_width).floor() as i64,
            ((y - t.origin_y) / t.pixel_height).floor() as i64,
        )
    };
    // No data is class 0, which HEC-RAS names NoData.
    let class = |r: &Raster, (col, row)| r.value(0, col, row).map_or(0, |v| v as i64);
    let mut last = ((i64::MIN, i64::MIN), UNNAMED);
    for row in 0..height {
        let y = north - (f64::from(row) + 0.5) * size;
        for col in 0..width {
            let x = west + (f64::from(col) + 0.5) * size;
            let pair = (class(a, position(a, x, y)), class(b, position(b, x, y)));
            if pair != last.0 {
                let id = *pairs.entry(pair).or_insert_with(|| {
                    let name = a_names.get(&pair.0).zip(b_names.get(&pair.1));
                    name.and_then(|(a, b)| classes.get(&(a.clone(), b.clone())))
                        .map_or(UNNAMED, |id| *id as f32)
                });
                last = (pair, id);
            }
            if last.1 == UNNAMED && pair != (0, 0) {
                unnamed += 1;
            }
            out.push(last.1);
        }
    }
    if unnamed > 0 {
        let share = 100.0 * unnamed as f64 / out.len() as f64;
        notes.push(format!(
            "{share:.1}% of it has a combination of classes its table does not list, and is blank."
        ));
    }
    let transform = GeoTransform {
        origin_x: west,
        origin_y: north,
        pixel_width: size,
        pixel_height: -size,
    };
    let crs: Crs = a.crs;
    let raster = Raster::new(
        "classes",
        width,
        height,
        vec![out],
        transform,
        crs,
        Some(f64::from(UNNAMED)),
        ColorHint::Gray,
        "Int16",
    )
    .map_err(|e| e.to_string())?;
    Ok((raster, notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raster(width: u32, cell: f64, values: &[f32]) -> Raster {
        let transform = GeoTransform {
            origin_x: 100.0,
            origin_y: 200.0,
            pixel_width: cell,
            pixel_height: -cell,
        };
        let height = values.len() as u32 / width;
        let crs = Crs::Epsg(2965);
        let hint = ColorHint::Gray;
        let bands = vec![values.to_vec()];
        Raster::new(
            "r",
            width,
            height,
            bands,
            transform,
            crs,
            Some(0.0),
            hint,
            "UInt8",
        )
        .unwrap()
    }

    #[test]
    fn every_cell_gets_the_class_of_its_pair() {
        let names = |n: &[(i64, &str)]| n.iter().map(|(i, n)| (*i, n.to_string())).collect();
        let cover = names(&[(0, "NoData"), (1, "Forest"), (2, "Water")]);
        let soils = names(&[(0, "NoData"), (1, "A"), (2, "B")]);
        let pair = |a: &str, b: &str, id| ((a.to_string(), b.to_string()), id);
        let classes = [
            pair("Forest", "A", 5),
            pair("Forest", "B", 6),
            pair("NoData", "B", 7),
        ];
        // One coarse cell of cover over four fine cells of soils.
        let a = raster(1, 20.0, &[1.0]);
        let b = raster(2, 10.0, &[1.0, 2.0, 0.0, 2.0]);
        let (r, notes) = overlay(&a, &cover, &b, &soils, &classes.clone().into()).unwrap();
        assert_eq!((r.width, r.height), (2, 2));
        let at = |c, w| r.value(0, c, w);
        assert_eq!([at(0, 0), at(1, 0)], [Some(5.0), Some(6.0)]);
        assert_eq!(
            [at(0, 1), at(1, 1)],
            [None, Some(6.0)],
            "an unlisted pair is blank"
        );
        assert_eq!(notes.len(), 1, "and it is said: {notes:?}");
        // No data in one source is a class of its own.
        let (r, _) = overlay(
            &raster(1, 20.0, &[0.0]),
            &cover,
            &b,
            &soils,
            &classes.into(),
        )
        .unwrap();
        assert_eq!(r.value(0, 1, 1), Some(7.0));
    }
}

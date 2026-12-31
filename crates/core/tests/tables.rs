use ras_gui_core::tables::{Catalog, Kind, Number, Place::*, open};
use std::path::Path;

fn file(name: &str) -> Catalog {
    open(&Path::new("tests/data").join(format!("{name}.hdf"))).unwrap()
}

#[test]
fn missing_tables_explain_how_to_make_them() {
    let f = file("prepared");
    assert_eq!(f.kind, Kind::Prepared);
    assert!(f.no_tables().unwrap().contains("fast-preprocess"));
    assert_eq!(file("mesh").kind, Kind::Results);
}

#[test]
fn names_follow_values_and_copy_round_trips() {
    let f = file("tables");
    assert_eq!(f.kind, Kind::Geometry);
    assert_eq!(f.version.as_deref(), Some("HEC-RAS 6.6"));
    let a = &f.areas[0];
    assert_eq!(a.computed.as_deref(), Some("01Jan2026"));
    assert_eq!(a.settings.len(), 3);
    assert!(f.not_shown.contains(&"Ground along faces"));
    let t = f.read(Cell("Pool", 0)).unwrap();
    assert!(t.note.unwrap().contains("surface area"));
    assert_eq!(t.singles[2].column.name, "Roughness");
    assert_eq!(t.singles[2].value, Number::Float(0.04));
    let c = t.curve.unwrap();
    assert_eq!(c.elevation, 1);
    assert_eq!(c.columns[0].unit, "ft³");
    assert!(!c.columns[2].compare);
    let text = c.copy();
    assert!(text.starts_with("Volume (ft³)\tWater surface (ft)\tExtra (unit not recorded)\n"));
    let bits: Vec<_> = text
        .lines()
        .skip(1)
        .flat_map(|s| s.split('\t'))
        .map(|x| x.parse::<f32>().unwrap().to_bits())
        .collect();
    assert_eq!(
        bits,
        c.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
    assert_eq!(bits.len(), 6);
}

#[test]
fn damage_stays_at_one_cell() {
    let f = file("tables");
    for (i, why) in [
        (1, "negative"),
        (2, "negative"),
        (3, "outside"),
        (4, "missing"),
        (5, "lower"),
        (6, "empty"),
        (8, "ghost"),
        (9, "outside"),
    ] {
        let e = f.read(Cell("Pool", i)).unwrap_err();
        assert!(e.contains(why), "{i}: {e}");
        assert_eq!(
            f.read(Cell("Pool", 7)).unwrap().curve.unwrap().values,
            [0., 2., 4.]
        );
    }
}

#[test]
fn metric_and_mesh_values() {
    let f = file("metric");
    assert_eq!(f.unassigned_rows(), 0..2);
    let t = f.read(Face("Pool", 0)).unwrap();
    assert_eq!(t.singles[1].value, Number::Float(9.));
    assert_eq!(t.singles[3].value, Number::Index(8));
    assert!(t.singles.iter().all(|v| !v.column.compare));
    let c = t.curve.unwrap();
    assert_eq!(c.values, [1., 0., 5., 0.03]);
    assert_eq!(c.columns[0].unit, "unit not recorded");
    assert!(!c.columns[0].compare);
    assert!(c.columns[3].compare);
    assert_eq!(c.columns[3].unit, "");
}

#[test]
fn section_counts_and_structure() {
    let f = file("tables");
    assert_eq!(f.unassigned_rows(), 2..3);
    let section = Section("A", "B", "1");
    assert_eq!(f.sections[1].friction.as_deref(), Some("Seasonal"));
    assert_eq!(f.sections[1].changes.len(), 2);
    let c = f.read(section).unwrap().curve.unwrap();
    assert_eq!(c.values, [1., 1., 1.]);
    assert!(c.columns.iter().all(|v| v.compare));
    for (name, n) in [("short", 1), ("extra", 4)] {
        let why = file(name).read(section).unwrap_err();
        assert!(
            why.contains("2 cross sections") && why.contains(&format!("{n} table")),
            "{why}"
        );
    }
}

#[test]
fn storage_uses_acre_feet_and_simple_area_has_both_numbers() {
    let f = file("tables");
    let c = f.read(Storage("Lake")).unwrap().curve.unwrap();
    assert_eq!(c.columns[0].unit, "acre-feet");
    assert_eq!(c.elevation, 1);
    let t = f.read(Storage("Pond")).unwrap();
    assert!(t.curve.unwrap_err().contains("no curve"));
    assert_eq!(t.singles[0].value, Number::Float(5.));
    assert_eq!(t.singles[1].value, Number::Float(2.));
}

#[test]
fn replacement_and_truncation() {
    let p = std::env::temp_dir().join(format!("tables-{}.hdf", std::process::id()));
    std::fs::copy("tests/data/tables.hdf", &p).unwrap();
    let f = open(&p).unwrap();
    f.read(Cell("Pool", 0)).unwrap();
    std::fs::remove_file(&p).unwrap();
    std::fs::copy("tests/data/metric.hdf", &p).unwrap();
    assert!(f.read(Cell("Pool", 0)).unwrap_err().contains("out of date"));
    std::fs::OpenOptions::new()
        .write(true)
        .open(&p)
        .unwrap()
        .set_len(1000)
        .unwrap();
    assert!(open(&p).unwrap_err().contains("cut off"));
    std::fs::remove_file(p).unwrap();
}

#[test]
fn units_from_file_and_wrong_counts() {
    let c = file("tables").read(Face("Pool", 0)).unwrap().curve.unwrap();
    assert_eq!(c.columns[1].unit, "ft^2");
    assert_eq!(c.columns[3].unit, "");
    let short = file("short");
    assert!(
        short
            .read(Face("Pool", 0))
            .unwrap_err()
            .contains("2 names for 4 columns")
    );
    assert!(short.read(Cell("Pool", 0)).is_ok());
    assert!(
        file("extra")
            .read(Storage("Lake"))
            .unwrap_err()
            .contains("2 names but the index has 1")
    );
}

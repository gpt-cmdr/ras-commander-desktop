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
        c.values
            .iter()
            .map(|v| match v {
                Number::Float(x) => x.to_bits(),
                _ => panic!("expected f32"),
            })
            .collect::<Vec<_>>()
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
            [0., 2., 4.].map(Number::Float)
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
    assert_eq!(c.values, [1., 0., 5., 0.03].map(Number::Float));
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
    assert_eq!(f.sections[1].changes.len(), 1);
    let c = f.read(section).unwrap().curve.unwrap();
    assert_eq!(c.values, [1., 1., 1.].map(Number::Float));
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

#[test]
fn settings_keep_precision_and_only_active_changes() {
    let f = file("tables");
    assert_eq!(f.areas[0].settings[0].1, "Yes");
    assert_eq!(f.areas[0].settings[1].1, "No");
    assert_eq!(
        f.sections[1].changes,
        [("Flow Roughness".into(), "Yes".into())]
    );
}

#[test]
fn units_must_agree() {
    for (name, area) in [
        ("conflict", "Pool"),
        ("no-values", "Pool"),
        ("guards", "Wrong"),
    ] {
        let c = file(name).read(Cell(area, 0)).unwrap().curve.unwrap();
        assert!(
            c.columns
                .iter()
                .all(|c| c.unit == "units differ in this file" && !c.compare),
            "{name}"
        );
    }
}

#[test]
fn units_of_the_whole_file() {
    const DIFFER: &str = "units differ in this file";
    for (name, units, plain, feet) in [
        ("si-metric", Some("SI"), "unit not recorded", DIFFER),
        ("si-metric-conflict", Some(DIFFER), DIFFER, DIFFER),
        ("unknown-units", Some(DIFFER), DIFFER, DIFFER),
        ("no-units", None, "unit not recorded", "ft"),
    ] {
        let f = file(name);
        assert_eq!(f.units.as_deref(), units, "{name}");
        for (area, unit) in [("Plain", plain), ("Feet", feet)] {
            let c = f.read(Cell(area, 0)).unwrap().curve.unwrap();
            assert_eq!(c.columns[0].unit, unit, "{name} {area}");
            assert_eq!(c.columns[0].compare, unit == "ft", "{name} {area}");
        }
    }
}

#[test]
fn empty_root_and_lowercase_units() {
    for name in ["legacy", "guards"] {
        assert_eq!(file(name).units.as_deref(), Some("US Customary"));
    }
}

#[test]
fn wide_and_integer_storage() {
    let a = file("legacy").read(Storage("Pond")).unwrap();
    assert_eq!(a.singles[0].value, Number::Double(1e40));
    assert_eq!(a.singles[1].value, Number::Double(937.123456789));
    assert!(a.copy().contains("937.123456789"));
    let t = file("conflict").read(Storage("Pond")).unwrap();
    assert!(t.copy().contains("9007199254740993"));
    assert_eq!(t.not_recorded, ["Lowest level"]);
}

#[test]
fn copy_keeps_the_dataset_type() {
    let f = file("precision");
    for (name, text) in [("Wide", "937.123456789"), ("Whole", "9007199254740993")] {
        assert!(
            f.read(Cell(name, 0))
                .unwrap()
                .curve
                .unwrap()
                .copy()
                .ends_with(text)
        );
    }
}

#[test]
fn old_section_group_and_renamed_column() {
    let f = file("legacy");
    assert!(f.not_shown.contains(&"Structure rating curves"));
    let c = f.read(Section("A", "B", "1")).unwrap().curve.unwrap();
    assert_eq!(c.elevation, 1);
    assert_eq!(c.columns[0].unit, "ft^2");
    assert!(!c.columns[0].compare);
}

#[test]
fn complete_section_groups_must_agree() {
    let why = file("conflict").section_tables.unwrap_err();
    assert!(why.contains("Hyd Property Tables") && why.contains("/Property Tables"));
    assert_eq!(file("guards").unassigned, 1);
}

#[test]
fn unassigned_requires_values() {
    assert_eq!(file("no-values").unassigned, 0);
}

#[test]
fn settings_are_readable() {
    let f = file("legacy");
    let s = &f.areas[0].settings;
    for (key, v) in [
        ("Cell Volume Tolerance", "0.01"),
        ("Face Area Conveyance Ratio", "0.02"),
        ("Laminar Depth", "1"),
    ] {
        assert!(s.contains(&(key.into(), v.into())), "{s:?}");
    }
}

#[test]
fn raw_group_and_clean_choice() {
    let f = file("legacy");
    for name in ["Pool", "Pool "] {
        assert!(f.read(Cell(name, 0)).is_ok());
    }
    let f = file("tables");
    assert!(f.read(Storage("Lake ")).is_ok());
    assert!(f.read(Section("A ", "B ", "1 ")).is_ok());
    assert_eq!(file("guards").areas.last().unwrap().name, "Wrong");
    assert!(
        open(Path::new("tests/data/collision.hdf"))
            .unwrap_err()
            .contains("same name")
    );
}

#[test]
fn empty_storage_and_wrong_file() {
    assert!(file("guards").read(Cell("Good", 0)).is_ok());
    assert_eq!(
        open(Path::new("tests/data/no-geometry.hdf")).unwrap_err(),
        "This file has no HEC-RAS geometry"
    );
}

#[test]
fn omitted_layers_inside_areas() {
    let f = file("legacy");
    assert!(f.not_shown.contains(&"Infiltration"));
    assert!(f.not_shown.contains(&"Percent Impervious"));
    assert!(file("guards").not_shown.contains(&"Percent Impervious"));
}

#[test]
fn inconsistent_columns_and_singles() {
    let f = file("guards");
    let c = f.read(Cell("Unstated", 0)).unwrap().curve.unwrap();
    assert_eq!(c.columns[0].unit, "ft");
    for (area, why) in [
        ("Numbered", "Cannot read Units"),
        ("Units", "unit count is 1 for 2 columns"),
        ("Repeated", "repeated"),
        ("Blank", "Missing"),
        (
            "Short",
            "place count is 1 but Cells Surface Area has 2 rows",
        ),
    ] {
        assert!(f.read(Cell(area, 0)).unwrap_err().contains(why), "{area}");
    }
}

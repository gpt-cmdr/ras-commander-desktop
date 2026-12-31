use ras_gui_core::layers::Column;
use ras_gui_core::tables::{Catalog, Kind, Number, Place, Place::*, Refusal, open};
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
    assert!(f.not_shown.contains(&"Ground profiles along faces"));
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
        let e = f.read(Cell("Pool", i)).unwrap_err().to_string();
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
        let why = file(name).read(section).unwrap_err().to_string();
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

/// A sentence for everybody, and the technical reason apart from it.
fn passing(refusal: Refusal) -> (&'static str, String) {
    match refusal {
        Refusal::File(why, reason) => (why, reason),
        Refusal::Place(why) => panic!("not the file: {why}"),
    }
}

#[test]
fn what_is_wrong_with_the_file_may_pass() {
    let p = std::env::temp_dir().join(format!("tables-{}.hdf", std::process::id()));
    std::fs::copy("tests/data/tables.hdf", &p).unwrap();
    let f = open(&p).unwrap();
    f.read(Cell("Pool", 0)).unwrap();
    let read = |f: &Catalog| passing(f.read(Cell("Pool", 0)).unwrap_err());
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let all = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&p);
        let (why, reason) = read(&f);
        assert!(why.starts_with("Another program"), "{why}");
        assert!(reason.contains("os error 32"), "{reason}");
        drop(all);
        f.read(Cell("Pool", 0)).unwrap();
    }
    std::fs::remove_file(&p).unwrap();
    let (why, reason) = read(&f);
    assert_eq!(why, "The file isn't there any more");
    assert!(reason.contains("os error 2"), "{reason}");
    std::fs::copy("tests/data/metric.hdf", &p).unwrap();
    assert!(read(&f).0.starts_with("Out of date"));
    std::fs::OpenOptions::new()
        .write(true)
        .open(&p)
        .unwrap()
        .set_len(1000)
        .unwrap();
    let (why, reason) = passing(open(&p).unwrap_err());
    assert!(why.starts_with("The file isn't complete"), "{why}");
    assert!(reason.contains("cut off"), "{reason}");
    std::fs::remove_file(p).unwrap();
}

#[test]
fn units_from_file_and_wrong_counts() {
    let c = file("tables").read(Face("Pool", 0)).unwrap().curve.unwrap();
    assert_eq!(c.columns[1].unit, "ft²");
    assert_eq!(c.columns[3].unit, "");
    let short = file("short");
    assert!(
        short
            .read(Face("Pool", 0))
            .unwrap_err()
            .to_string()
            .contains("2 names for 4 columns")
    );
    assert!(short.read(Cell("Pool", 0)).is_ok());
    assert!(
        file("extra")
            .read(Storage("Lake"))
            .unwrap_err()
            .to_string()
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
    assert_eq!(c.columns[0].unit, "ft²");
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
    // Stored with 64 bits, but it is a number with 32.
    let s = &file("places").areas[0].settings;
    let ratio = ("Min Face Length Ratio".into(), "0.05".into());
    assert!(s.contains(&ratio), "{s:?}");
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
    let (_, reason) = passing(open(Path::new("tests/data/collision.hdf")).unwrap_err());
    assert!(reason.contains("same name"));
}

#[test]
fn empty_storage_and_wrong_file() {
    assert!(file("guards").read(Cell("Good", 0)).is_ok());
    let (_, reason) = passing(open(Path::new("tests/data/no-geometry.hdf")).unwrap_err());
    assert_eq!(reason, "This file has no HEC-RAS geometry");
}

#[test]
fn omitted_layers_inside_areas() {
    let f = file("legacy");
    assert!(f.not_shown.contains(&"Infiltration layers"));
    assert!(f.not_shown.contains(&"Percent Impervious layers"));
    assert!(
        file("guards")
            .not_shown
            .contains(&"Percent Impervious layers")
    );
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
        let said = f.read(Cell(area, 0)).unwrap_err().to_string();
        assert!(said.contains(why), "{area}");
    }
}

/// The volume or area in the last row, which the made-up file has only at this place.
fn last(f: &Catalog, place: Place<&str>) -> Number {
    let c = f.read(place).unwrap().curve.unwrap();
    let column = usize::from(c.elevation == 0);
    c.values[c.values.len() - c.columns.len() + column]
}

fn sorted(points: impl IntoIterator<Item = [f64; 2]>) -> Vec<[u64; 2]> {
    let mut all: Vec<_> = points.into_iter().map(|p| p.map(f64::to_bits)).collect();
    all.sort();
    all.dedup();
    all
}

/// What is drawn has the numbers its tables have: the same corners stand at both.
#[test]
fn a_drawn_cell_is_the_cell_with_that_number() {
    for name in [
        "places",
        "places-metric",
        "places-degrees",
        "places-several",
    ] {
        let f = file(name);
        let drawn = ras_gui_core::layers::read(&f.path).unwrap();
        assert_eq!(
            drawn.areas,
            [("East".to_owned(), 3), ("West".to_owned(), 2)]
        );
        let mesh = drawn
            .layers
            .iter()
            .find(|l| l.name == "Cell Faces")
            .unwrap();
        let areas = drawn
            .areas
            .iter()
            .flat_map(|(a, n)| std::iter::repeat_n(a, *n));
        let Column::Row(ids) = &mesh.columns[0].1 else {
            panic!("no numbers")
        };
        // Cell 1 of West can't be drawn, so its second drawn cell is number 2.
        assert_eq!(ids, &[0, 1, 2, 0, 2]);
        for ((area, id), mut ring) in areas.zip(ids).zip(mesh.shapes.iter()) {
            let id = *id as usize;
            let faces = f.faces(&[(area, id)]).unwrap().remove(0);
            assert_eq!(
                sorted(ring.next().unwrap().iter().copied()),
                sorted(faces.into_iter().flat_map(|(_, line)| line)),
                "{name} {area} {id}"
            );
            let first = if area == "West" { 100 } else { 200 };
            assert_eq!(last(&f, Cell(area, id)), Number::Float((first + id) as f32));
        }
    }
}

/// One row on the map is one place, with all of its parts, under the name its table has.
#[test]
fn a_drawn_section_or_storage_area_has_all_its_parts() {
    let f = file("places-several");
    let drawn = ras_gui_core::layers::read(&f.path).unwrap();
    let rows = |name: &str| {
        let layer = drawn.layers.iter().find(|l| l.name == name).unwrap();
        let parts = |parts: &mut dyn Iterator<Item = &[[f64; 2]]>| {
            parts.map(<[_]>::to_vec).collect::<Vec<_>>()
        };
        let shapes = layer.shapes.iter().map(|mut row| parts(&mut row));
        let texts = layer.columns.iter().filter_map(|(_, c)| match c {
            Column::Text(all) => Some(all.clone()),
            _ => None,
        });
        (texts.collect::<Vec<_>>(), shapes.collect::<Vec<_>>())
    };
    let (names, shapes) = rows("Storage Areas");
    assert_eq!(names[0], ["Lake", "Pond", "Basin"]);
    // Two points are no area.
    assert_eq!(shapes.iter().map(Vec::len).collect::<Vec<_>>(), [3, 1, 1]);
    for (name, shape) in names[0].iter().zip(shapes) {
        assert_eq!(f.shape(Storage(name)).unwrap(), shape);
    }
    let (names, shapes) = rows("Cross Sections");
    assert_eq!(names, [["White"; 2], ["Upper"; 2], ["1000", "900"]]);
    assert_eq!(shapes.iter().map(Vec::len).collect::<Vec<_>>(), [1, 2]);
    for (station, shape) in names[2].iter().zip(shapes) {
        let section = Section("White", "Upper", station.as_str());
        assert_eq!(f.shape(section).unwrap(), shape);
    }
}

#[test]
fn every_place_has_its_shape() {
    let f = file("places-degrees");
    let at = |x: f64, y: f64| [-85.4 + x * 1e-5, 40.2 + y * 1e-5];
    let near = |a: &[[f64; 2]], b: &[[f64; 2]]| {
        a.len() == b.len()
            && a.iter()
                .flatten()
                .zip(b.iter().flatten())
                .all(|(a, b)| (a - b).abs() < 1e-9)
    };
    let shape = |place| f.shape(place).unwrap();
    // The face between two cells, with the points between its ends.
    let bent = [
        at(100., 100.),
        at(120., 130.),
        at(120., 170.),
        at(100., 200.),
    ];
    let face = shape(Face("West", 1));
    assert!(face.len() == 1 && near(&face[0], &bent), "{face:?}");
    let faces = f.faces(&[("West", 0), ("West", 2)]).unwrap();
    let numbers = |i: usize| faces[i].iter().map(|f| f.0).collect::<Vec<_>>();
    assert_eq!(
        (numbers(0), numbers(1)),
        (vec![0, 1, 2, 3], vec![4, 5, 6, 7, 1])
    );
    assert_eq!(shape(Cell("West", 2)).len(), 5);
    assert_eq!(f.beside("West", 1).unwrap(), [0, 2]);
    assert_eq!(f.beside("West", 5).unwrap(), [2]);
    // A cell that doesn't have the face, none at all, one that isn't there, and the same one twice.
    for face in [5, 4, 6, 1] {
        let e = file("places-damaged").beside("West", face).unwrap_err();
        assert!(e.to_string().contains("contradicts itself"), "{e}");
    }
    // A ghost cell is the outer side of a face.
    assert!(near(
        &shape(Cell("West", 3))[0],
        &[at(0., 100.), at(100., 100.)]
    ));
    assert!(near(
        &shape(Section("White", "Upper", "900"))[0],
        &[at(50., 60.), at(50., 240.)]
    ));
    let pond = shape(Storage("Pond"));
    let round = [
        (150., -100.),
        (250., -100.),
        (250., 0.),
        (150., 0.),
        (150., -100.),
    ];
    assert!(near(&pond[0], &round.map(|(x, y)| at(x, y))), "{pond:?}");
    for (place, why) in [
        (Cell("West", 9), "outside"),
        (Face("West", 8), "outside"),
        (Face("North", 0), "not in this file"),
        (Storage("Sea"), "not in this file"),
    ] {
        let e = f.shape(place).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
    }
    // This file has the tables of a cell without its faces, and the next one a mesh without tables.
    assert!(file("tables").shape(Cell("Pool", 0)).is_err());
    assert_eq!(
        file("places-no-tables")
            .shape(Cell("West", 2))
            .unwrap()
            .len(),
        5
    );
}

#[test]
fn a_place_is_found_by_number_and_name() {
    let f = file("places");
    let find =
        |text: &str| -> Vec<String> { f.find(text).iter().map(ToString::to_string).collect() };
    assert_eq!(find("cell west 2"), ["Cell 2 in West"]);
    assert_eq!(find("West, 4"), ["Cell 4 in West", "Face 4 in West"]);
    assert_eq!(find("face 9"), ["Face 9 in East"]);
    // A number that is typed twice, like that of a cell and of its area, is one place.
    assert_eq!(find("cell 2 west 2"), ["Cell 2 in West"]);
    assert_eq!(
        find("white/upper/1000"),
        ["Cross section White / Upper / 1000"]
    );
    assert_eq!(find("lak"), ["Storage area Lake"]);
    // One that has just this name comes before one that begins with it.
    assert_eq!(find("section 9"), ["Cross section White / Upper / 900"]);
    assert_eq!(find("100"), ["Cross section White / Upper / 1000"]);
    assert_eq!(
        file("tables").find("a 1")[0].to_string(),
        "Cross section A / B / 1"
    );
    for text in ["cell 5", "face west 8", "north", "-1", "lake pond"] {
        assert_eq!(find(text), [""; 0], "{text}");
    }
}

#[test]
fn a_rounded_number_says_so() {
    for (number, text) in [
        (Number::Float(0.035), "0.035"),
        (Number::Float(937.12), "937.12"),
        (Number::Float(3300000.5), "3300000.5"),
        (Number::Double(937.123456789), "≈ 937.123"),
        (Number::Double(-1234567.25), "≈ -1234567"),
        (Number::Double(0.000123456789), "≈ 0.000123457"),
        (Number::Double(1.23456789e40), "≈ 1.23457e40"),
        (Number::Double(1.23456789e-17), "≈ 1.23457e-17"),
        // Written shorter, but nothing is left out.
        (Number::Double(1_000_000_000.0), "1e9"),
        (Number::Double(1_234_560_000.0), "1.23456e9"),
        (Number::Double(1_234_567_000.0), "≈ 1.23457e9"),
        (Number::Float(1e-10), "1e-10"),
        (Number::Double(0.000012345), "0.000012345"),
        (Number::Float(f32::NAN), "missing"),
        (Number::Signed(9007199254740993), "9007199254740993"),
    ] {
        assert_eq!(number.short(), text);
    }
}

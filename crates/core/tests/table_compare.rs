//! Rules 3.5 to 3.7: the geometry tables of two files side by side.
use ras_gui_core::table_compare::{Beside, Comparison, Limits, Places, Row, compare};
use ras_gui_core::tables::{Place as At, Refusal};
use ras_gui_core::validate::{Kind, Place, State, Tolerance, Word, Word::*};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[allow(dead_code)]
#[path = "data/hdf.rs"]
mod hdf;
#[allow(dead_code)]
#[path = "data/models.rs"]
mod models;

use hdf::{File, Values, texts};
use models::mesh;

const XS: &str = "Geometry/GeomPreprocess/Property Tables/XSEC Value";
const XS_INDEX: &str = "Geometry/GeomPreprocess/Property Tables/XSEC Info";
const SECTIONS: &str = "Geometry/Cross Sections/Attributes";
const PONDS: &str = "Geometry/Storage Areas/Attributes";
const POND: &str = "Geometry/Storage Areas/Volume Elevation Values";
const POND_INDEX: &str = "Geometry/Storage Areas/Volume Elevation Info";
const GROUND: &str = "Cells Minimum Elevation";
const SURFACE: &str = "Cells Surface Area";
const CELLS: &str = "Cells Volume Elevation Values";
const CELLS_INDEX: &str = "Cells Volume Elevation Info";
const FACES: &str = "Faces Area Elevation Values";
const FACES_INDEX: &str = "Faces Area Elevation Info";
const LOWEST: &str = "Lowest elevation";
const HIGHEST: &str = "Highest elevation";

/// The columns of a cross section and their units.
const SECTION: [(&str, &str); 10] = [
    ("Elevation", "ft"),
    ("Area Chan", "ft^2"),
    ("Area Ineff LOB", "ft^2"),
    ("Conv Chan", "cfs"),
    ("WP ROB", "ft"),
    ("Mann N Chan", ""),
    ("Top Width", "ft"),
    ("Alpha", ""),
    ("Storage Area", "ft^2"),
    ("Beta", ""),
];

fn named(f: &mut File, path: &str, columns: &[&str], units: &[&str]) {
    let text = |all: &[&str]| Values::Text(texts(all));
    f.say(path, "Column", &[columns.len()], text(columns));
    if !units.is_empty() {
        f.say(path, "Units", &[units.len()], text(units));
    }
}

fn index(f: &mut File, path: &str, counts: &[usize]) {
    let mut start = 0;
    let rows = counts.iter().flat_map(|n| {
        start += n;
        [(start - n) as i32, *n as i32]
    });
    f.put(path, &[counts.len(), 2], Values::I32(rows.collect()));
    named(f, path, &["Starting Index", "Count"], &[]);
}

fn rows<const N: usize>(f: &mut File, path: &str, all: &[[f64; N]]) {
    f.put(path, &[all.len(), N], Values::F64(all.concat()));
}

/// Replaces the tables of cells by one table for each.
fn cell_tables(f: &mut File, area: &str, tables: &[&[[f64; 2]]]) {
    let mut counts: Vec<_> = tables.iter().map(|t| t.len()).collect();
    counts.extend([0, 0]);
    index(f, &mesh(area, CELLS_INDEX), &counts);
    rows(f, &mesh(area, CELLS), &tables.concat());
}

fn ponds(f: &mut File, modes: [&str; 3]) {
    let columns = vec![
        ("Name", Values::Text(texts(&["Pond", "Lake", "Tank"]))),
        ("Mode", Values::Text(texts(&modes))),
        ("Avg Area", Values::F64(vec![0.0, 0.0, 5.0])),
        ("Min Elev", Values::F64(vec![0.0, 0.0, 900.0])),
    ];
    f.put(PONDS, &[3], Values::Record(columns));
}

/// Two 2D areas of three cells and two ghost cells, two cross sections, two storage areas with a
/// curve and one without. No results.
fn model() -> File {
    let mut f = models::mixed();
    f.tables.retain(|path, _| path.starts_with("Geometry"));
    f.attributes
        .retain(|(path, _), _| path.is_empty() || path.starts_with("Geometry"));
    for (area, base) in [("North", 10.0), ("South", 20.0)] {
        named(
            &mut f,
            &mesh(area, "Cells Minimum Elevation"),
            &["Minimum Elevation"],
            &[],
        );
        named(
            &mut f,
            &mesh(area, "Cells Surface Area"),
            &["Surface Area"],
            &[],
        );
        let roughness = mesh(area, "Cells Center Manning's n");
        f.put(&roughness, &[5], Values::F32(vec![0.04; 5]));
        named(&mut f, &roughness, &["Index"], &[]);
        let table = |n: f64| [0.0, 1.0, 2.0].map(|up| [base + up, up * up * 100.0 * n]);
        let tables = [1.0, 2.0, 3.0].map(table);
        cell_tables(&mut f, area, &tables.each_ref().map(|t| &t[..]));
        named(
            &mut f,
            &mesh(area, CELLS),
            &["Elevation", "Volume"],
            &["ft", "ft^3"],
        );
        named(
            &mut f,
            &mesh(area, "Faces Minimum Elevation"),
            &["Minimum Elevation"],
            &[],
        );
        let sides = mesh(area, "Faces Cell Indexes");
        named(&mut f, &sides, &["Cell 0", "Cell 1"], &[]);
        let length = mesh(area, "Faces NormalUnitVector and Length");
        named(&mut f, &length, &["X", "Y", "Face Length"], &[]);
        index(&mut f, &mesh(area, FACES_INDEX), &[2; 4]);
        let table = |n: f64| [[base, 0.0, 5.0, 0.05], [base + 2.0, 20.0 * n, 14.0, 0.03]];
        let tables = [1.0, 2.0, 3.0, 4.0].map(table).concat();
        rows(&mut f, &mesh(area, FACES), &tables);
        named(
            &mut f,
            &mesh(area, FACES),
            &["Z", "Area", "Wetted Perimeter", "Manning's n"],
            &["ft", "ft^2", "ft", "s/m^(1/3)"],
        );
    }
    index(&mut f, XS_INDEX, &[3, 3]);
    let table = |n: f64| {
        [0.0, 1.0, 2.0].map(|up| {
            let wide = 50.0 * n * (1.0 + up);
            let flow = 1000.0 * 10_f64.powf(up);
            [
                900.0 + up,
                wide,
                wide,
                flow,
                wide,
                0.03,
                wide,
                1.0,
                wide,
                1.0,
            ]
        })
    };
    rows(&mut f, XS, &[1.0, 2.0].map(table).concat());
    let all = SECTION.iter().flat_map(|(name, unit)| [*name, *unit]);
    let all = Values::Text(texts(&all.collect::<Vec<_>>()));
    f.say(XS, "Variables", &[SECTION.len(), 2], all);
    ponds(&mut f, ["Elev Vol RC", "Elev Vol RC", "Simple Area"]);
    index(&mut f, POND_INDEX, &[2, 2, 0]);
    let table = [[0.0, 30.0], [40.0, 35.0], [0.0, 20.0], [80.0, 25.0]];
    rows(&mut f, POND, &table);
    named(&mut f, POND, &["Volume", "Elevation"], &[]);
    f
}

struct Written([PathBuf; 2]);

impl Drop for Written {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn written(first: &File, second: &File) -> Written {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    Written([first, second].map(|f| {
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("tables-{}-{count}.hdf", std::process::id()));
        std::fs::write(&path, f.bytes()).unwrap();
        path
    }))
}

fn paths(files: &Written) -> [&Path; 2] {
    files.0.each_ref().map(PathBuf::as_path)
}

fn tried(first: &File, second: &File, limits: Option<Limits>) -> Result<Comparison, String> {
    let files = written(first, second);
    let [a, b] = paths(&files);
    let found = compare(a, b, limits, &AtomicBool::new(false), &|_| {});
    let found = found.map_err(|refused| refused.reason);
    found.map(|c| c.expect("nobody stopped it"))
}

fn both(first: &File, second: &File) -> Comparison {
    tried(first, second, None).unwrap()
}

/// One place of two files that are still there.
fn beside(first: &File, second: &File, place: &At) -> Beside {
    let files = written(first, second);
    let [a, b] = paths(&files);
    let c = compare(a, b, None, &AtomicBool::new(false), &|_| {});
    let c = c.unwrap().unwrap();
    c.place(place, c.limits).unwrap()
}

fn cells(area: &str) -> Kind {
    Kind::Cells(area.into())
}

fn faces(area: &str) -> Kind {
    Kind::Faces(area.into())
}

fn row<'a>(c: &'a Comparison, kind: &Kind, column: &str) -> &'a Row {
    let mut found = c
        .rows
        .iter()
        .filter(|r| r.kind == *kind && r.column == column);
    let row = found
        .next()
        .unwrap_or_else(|| panic!("no row {column} of {kind}"));
    assert!(found.next().is_none(), "two rows {column} of {kind}");
    row
}

fn reason(row: &Row) -> &str {
    row.reason.as_deref().unwrap_or_default()
}

/// The rows that don't say *Identical*.
fn others(c: &Comparison) -> Vec<(String, String)> {
    let all = c.rows.iter().filter(|r| r.word != Identical);
    all.map(|r| (r.kind.to_string(), r.column.clone()))
        .collect()
}

fn words(identical: u64, within: u64, differs: u64, not_compared: u64) -> Places {
    Places {
        identical,
        within,
        differs,
        not_compared,
    }
}

fn section(station: &str) -> At {
    At::Section("White".into(), "Upper".into(), station.into())
}

/// The file, the row and the column of a number, what it becomes, and the row and the place where that
/// has to be found.
type Change = (String, [usize; 2], f64, Kind, &'static str, At);

/// One in every column of every table.
fn changes() -> Vec<Change> {
    let (sections, storage) = (Kind::CrossSections, Kind::StorageAreas);
    let south = || "South".to_owned();
    let mut all = vec![
        (
            mesh("South", CELLS),
            [4, 1],
            201.0,
            cells("South"),
            "Volume",
            At::Cell(south(), 1),
        ),
        (
            mesh("South", "Cells Center Manning's n"),
            [2, 0],
            0.05,
            cells("South"),
            "Roughness",
            At::Cell(south(), 2),
        ),
        (
            mesh("South", GROUND),
            [1, 0],
            9.0,
            cells("South"),
            "Lowest ground",
            At::Cell(south(), 1),
        ),
        (
            mesh("South", SURFACE),
            [2, 0],
            302.0,
            cells("South"),
            "Surface Area",
            At::Cell(south(), 2),
        ),
        (
            mesh("South", FACES),
            [5, 1],
            61.0,
            faces("South"),
            "Area",
            At::Face(south(), 2),
        ),
        (
            mesh("South", FACES),
            [6, 2],
            6.0,
            faces("South"),
            "Wetted Perimeter",
            At::Face(south(), 3),
        ),
        (
            mesh("South", FACES),
            [0, 3],
            0.06,
            faces("South"),
            "Roughness",
            At::Face(south(), 0),
        ),
        (
            mesh("South", "Faces Minimum Elevation"),
            [3, 0],
            20.5,
            faces("South"),
            "Lowest ground",
            At::Face(south(), 3),
        ),
        (
            POND.into(),
            [3, 0],
            81.0,
            storage.clone(),
            "Volume",
            At::Storage("Lake".into()),
        ),
    ];
    let names = [
        "Area (channel)",
        "Ineffective area (left bank)",
        "Conveyance (channel)",
        "Wetted perimeter (right bank)",
        "Roughness (channel)",
        "Top Width",
        "Alpha",
        "Storage Area",
        "Beta",
    ];
    for (i, name) in names.into_iter().enumerate() {
        all.push((
            XS.into(),
            [4, i + 1],
            0.5,
            sections.clone(),
            name,
            section("900"),
        ));
    }
    all
}

#[test]
fn the_same_tables_are_identical() {
    let c = both(&model(), &model());
    assert_eq!(others(&c), []);
    assert_eq!((c.unit, c.limits), (Some("ft"), Limits::of("ft")));
    assert_eq!(c.sha256[0], c.sha256[1]);
    // Six rows of cells, six of faces, eleven of sections, and five of storage areas.
    assert_eq!(c.rows.len(), 2 * (6 + 6) + 11 + 5);
    let volume = row(&c, &cells("North"), "Volume");
    assert_eq!(
        (volume.places, volume.unit.as_str()),
        (words(3, 0, 0, 0), "ft³")
    );
    let n = &volume.numbers;
    assert_eq!((n.values, n.places, n.equal, n.inside), (9, 3, 9, 9));
    assert_eq!((n.mean, n.size_99), (Some(0.0), Some(0.0)));
    let lowest = row(&c, &cells("North"), LOWEST);
    assert_eq!((lowest.numbers.values, lowest.unit.as_str()), (3, "ft"));
    // The one without a curve has its area and its lowest level, and no missing table.
    let storage = Kind::StorageAreas;
    assert_eq!(row(&c, &storage, "Volume").places, words(2, 0, 0, 0));
    assert_eq!(row(&c, &storage, "Volume").unit, "acre-feet");
    assert_eq!(row(&c, &storage, "Area").places, words(1, 0, 0, 0));
    assert_eq!(row(&c, &storage, "Lowest level").numbers.values, 1);
    assert!(c.not_in_model.is_empty());
}

#[test]
fn a_change_in_each_column_changes_only_its_row_and_leads_to_its_place() {
    for (path, at, to, kind, column, place) in changes() {
        let a = model();
        let mut b = model();
        b.set(&path, at, to);
        let c = both(&a, &b);
        let what = format!("{column} of {kind}");
        assert_eq!(
            others(&c),
            [(kind.to_string(), column.to_owned())],
            "{what}"
        );
        let r = row(&c, &kind, column);
        assert_eq!((r.word, r.places.differs), (Differs, 1), "{what}");
        assert_eq!(r.place(), Some(place), "{what}");
        let largest = r.numbers.largest.as_ref().unwrap();
        assert!((largest.values[1] - to).abs() < 1e-6, "{what}");
        assert_eq!(largest.difference, largest.values[1] - largest.values[0]);
        assert_eq!((r.numbers.outside, r.tables_missing), (1, [0; 2]));
    }
    // Where it is in its table.
    let mut b = model();
    b.set(&mesh("South", CELLS), [4, 1], 201.0);
    let c = both(&model(), &b);
    assert_eq!(row(&c, &cells("South"), "Volume").elevation, Some(21.0));
}

#[test]
fn a_simple_storage_area_has_rows_of_its_own() {
    let mut b = model();
    let Values::Record(columns) = &mut b.table(PONDS).values else {
        panic!("no columns")
    };
    columns[2].1 = Values::F64(vec![0.0, 0.0, 6.0]);
    let c = both(&model(), &b);
    assert_eq!(
        others(&c),
        [("storage areas".to_owned(), "Area".to_owned())]
    );
    let r = row(&c, &Kind::StorageAreas, "Area");
    assert_eq!(r.place(), Some(At::Storage("Tank".into())));
    assert_eq!((r.numbers.mean, r.unit.as_str()), (Some(1.0), "acres"));
}

/// Both ends of a table have a row of their own. Without their own row they would only be rows that
/// lie outside.
#[test]
fn the_ends_of_a_table_are_compared() {
    for (at, to, column) in [(3, 19.0, LOWEST), (5, 23.0, HIGHEST)] {
        let mut b = model();
        b.set(&mesh("South", CELLS), [at, 0], to);
        let c = both(&model(), &b);
        let kind = cells("South");
        let r = row(&c, &kind, column);
        assert_eq!((r.word, r.places), (Differs, words(2, 0, 1, 0)));
        assert_eq!(r.place(), Some(At::Cell("South".into(), 1)));
        let other = if column == LOWEST { HIGHEST } else { LOWEST };
        assert_eq!(row(&c, &kind, other).word, Identical);
        assert_eq!(row(&c, &kind, "Volume").between_rows, 1);
        assert_eq!(row(&c, &cells("North"), column).word, Identical);
    }
}

#[test]
fn exchanged_files_change_every_sign_and_no_count() {
    let mut a = model();
    let mut b = model();
    for (path, at, to, ..) in changes() {
        b.set(&path, at, to);
    }
    a.set(&mesh("North", CELLS), [1, 1], 400.0);
    a.set(&mesh("North", CELLS), [4, 1], f64::NAN);
    b.set(&mesh("North", CELLS_INDEX), [2, 1], 0.0);
    // A table with a row less, read between its rows.
    a.set(&mesh("South", CELLS_INDEX), [0, 1], 2.0);
    let (one, other) = (both(&a, &b), both(&b, &a));
    assert_eq!(one.rows.len(), other.rows.len());
    for (x, y) in one.rows.iter().zip(&other.rows) {
        let what = format!("{} of {}", x.column, x.kind);
        assert_eq!((&x.column, &x.kind), (&y.column, &y.kind));
        assert_eq!((x.word, x.places), (y.word, y.places), "{what}");
        let (n, m) = (&x.numbers, &y.numbers);
        assert_eq!(
            (n.values, n.equal, n.inside, n.outside, n.size_99),
            (m.values, m.equal, m.inside, m.outside, m.size_99),
            "{what}"
        );
        assert_eq!(n.mean.map(|x| -x), m.mean, "{what}");
        let turned = |[a, b]: [u64; 2]| [b, a];
        assert_eq!(n.missing, turned(m.missing), "{what}");
        assert_eq!(x.tables_missing, turned(y.tables_missing), "{what}");
        assert_eq!(x.rows_outside, turned(y.rows_outside), "{what}");
        assert_eq!(
            (x.between_rows, x.other_row_count),
            (y.between_rows, y.other_row_count)
        );
        let largest = |r: &Row| r.numbers.largest.clone().map(|l| (l.place, l.difference));
        let turned = largest(y).map(|(place, d)| (place, -d));
        assert_eq!(largest(x), turned, "{what}");
        assert_eq!((x.place(), x.elevation), (y.place(), y.elevation), "{what}");
    }
    let r = row(&one, &cells("North"), "Volume");
    assert_eq!(
        (r.tables_missing, r.numbers.missing, r.places),
        ([0, 1], [1, 0], words(0, 0, 3, 0))
    );
}

/// Issue 61: the place counts once, whatever its table has of rows.
#[test]
fn a_table_that_only_one_file_has_is_one_missing_place() {
    let mut b = model();
    b.set(&mesh("South", CELLS_INDEX), [1, 1], 0.0);
    let kind = cells("South");
    for (c, lacks) in [(both(&model(), &b), [0, 1]), (both(&b, &model()), [1, 0])] {
        for column in [LOWEST, HIGHEST, "Volume"] {
            let r = row(&c, &kind, column);
            assert_eq!((r.word, r.places), (Differs, words(2, 0, 1, 0)));
            assert_eq!(r.tables_missing, lacks);
            assert_eq!(r.numbers.missing, [0; 2], "no number of it");
            let file = usize::from(lacks[1] == 1);
            let missing = r.first_missing[file].as_ref().unwrap();
            assert_eq!(missing.0, Place::Number(1));
            assert!(missing.1.contains("empty"), "{}", missing.1);
            assert_eq!(r.first_missing[1 - file], None);
            assert_eq!(r.place(), Some(At::Cell("South".into(), 1)));
        }
        assert_eq!(row(&c, &kind, "Roughness").word, Identical);
        assert_eq!(others(&c).len(), 3);
    }
    // In both it is no agreement and no difference.
    let c = both(&b, &b);
    let r = row(&c, &kind, "Volume");
    assert_eq!((r.word, r.places), (WithinTolerance, words(2, 0, 0, 1)));
    assert!(reason(r).contains('1') && reason(r).contains("empty"));
    assert_eq!((r.place(), r.tables_missing), (None, [0; 2]));
    for i in [0, 2] {
        b.set(&mesh("South", CELLS_INDEX), [i, 1], 0.0);
    }
    let c = both(&b, &b);
    let r = row(&c, &kind, "Volume");
    assert_eq!((r.word, r.places), (NotCompared, words(0, 0, 0, 3)));
    assert!(!reason(r).is_empty());
}

#[test]
fn a_curve_in_one_file_and_none_in_the_other() {
    let curve = "Elev Vol RC";
    let mut b = model();
    ponds(&mut b, ["Simple Area", curve, "Simple Area"]);
    let check = |c: &Comparison| {
        for column in [LOWEST, HIGHEST, "Volume"] {
            let r = row(c, &Kind::StorageAreas, column);
            assert_eq!((r.word, r.places), (Differs, words(1, 0, 1, 0)), "{column}");
            assert_eq!(r.tables_missing, [0, 1]);
            assert_eq!(r.place(), Some(At::Storage("Pond".into())));
        }
        // And its two numbers are only in the other one.
        for column in ["Area", "Lowest level"] {
            let r = row(c, &Kind::StorageAreas, column);
            assert_eq!((r.word, r.tables_missing), (Differs, [1, 0]), "{column}");
        }
    };
    check(&both(&model(), &b));
    // The same with no table of curves at all.
    let mut a = model();
    for f in [&mut a, &mut b] {
        ponds(f, [curve, "Simple Area", "Simple Area"]);
    }
    ponds(&mut b, ["Simple Area"; 3]);
    b.remove(POND);
    b.remove(POND_INDEX);
    let c = both(&a, &b);
    let r = row(&c, &Kind::StorageAreas, "Volume");
    assert_eq!((r.word, r.places), (Differs, words(0, 0, 1, 0)));
    assert_eq!(r.tables_missing, [0, 1]);
}

/// Cell 0 of the north with these tables, and the row of its volumes.
fn volumes(a: &[[f64; 2]], b: &[[f64; 2]]) -> (Comparison, Row) {
    let files = [a, b].map(|table| {
        let mut f = model();
        let rest = [[10.0, 0.0]];
        cell_tables(&mut f, "North", &[table, &rest, &rest]);
        named(
            &mut f,
            &mesh("North", CELLS),
            &["Elevation", "Volume"],
            &["ft", "ft^3"],
        );
        f
    });
    let c = both(&files[0], &files[1]);
    let r = row(&c, &cells("North"), "Volume").clone();
    (c, r)
}

const LINE: [[f64; 2]; 4] = [[10.0, 0.0], [11.0, 64.0], [12.0, 128.0], [13.0, 192.0]];

#[test]
fn a_row_left_out_on_the_straight_line_is_no_difference() {
    let less = [LINE[0], LINE[1], LINE[3]];
    for (a, b) in [(&LINE[..], &less[..]), (&less, &LINE)] {
        let (c, r) = volumes(a, b);
        assert_eq!((r.word, r.places), (WithinTolerance, words(2, 1, 0, 0)));
        assert_eq!((r.between_rows, r.other_row_count), (1, 1));
        assert_eq!(r.rows_outside, [0; 2]);
        let n = &r.numbers;
        // At four elevations, and one for each of the other two cells.
        assert_eq!((n.values, n.equal), (6, 6));
        assert_eq!(n.largest.as_ref().unwrap().difference, 0.0);
        for column in [LOWEST, HIGHEST] {
            let r = row(&c, &cells("North"), column);
            assert_eq!((r.word, r.other_row_count), (Identical, 1));
            assert_eq!(r.between_rows, 0);
        }
        assert_eq!(others(&c).len(), 1);
    }
}

/// The steps of a 32-bit number, kept in 64 bits.
fn steps(of: f64, count: u32) -> f64 {
    f64::from(f32::from_bits((of as f32).to_bits() + count))
}

#[test]
fn elevations_that_differ_by_rounding_are_the_same_rows() {
    for (count, between) in [(1, 0), (2, 0), (3, 1)] {
        let mut b = LINE;
        b[1][0] = steps(11.0, count);
        let (_, r) = volumes(&LINE, &b);
        assert_eq!(r.between_rows, between, "{count}");
        let word = if between == 0 {
            Identical
        } else {
            WithinTolerance
        };
        assert_eq!((r.word, r.other_row_count), (word, 0), "{count}");
    }
    // Across zero, where the two signs meet.
    for (low, between) in [(-0.0, 0), (-f64::from(f32::from_bits(1)), 0), (-0.001, 1)] {
        let (_, r) = volumes(&[[0.0, 0.0], [1.0, 1.0]], &[[low, 0.0], [1.0, 1.0]]);
        assert_eq!(r.between_rows, between, "{low}");
    }
}

/// Whatever the tolerance for elevations is: changing it never changes a difference.
#[test]
fn a_row_moved_along_the_straight_line_is_no_difference() {
    let moved = f64::from(11.005_f32);
    let a = [[10.0, 0.0], [11.0, 1.0], [12.0, 2.0]];
    let b = [[10.0, 0.0], [moved, moved - 10.0], [12.0, 2.0]];
    let (_, r) = volumes(&a, &b);
    assert_eq!((r.word, r.between_rows), (WithinTolerance, 1));
    assert_eq!(r.numbers.largest.unwrap().difference, 0.0);
    let files = [a, b].map(|table| {
        let mut f = model();
        cell_tables(&mut f, "North", &[&table[..]; 3]);
        f
    });
    for elevation in [0.0, 0.01, 5.0] {
        let limits = Limits {
            elevation: Tolerance::Fixed(elevation),
            ..Limits::of("ft")
        };
        let c = tried(&files[0], &files[1], Some(limits)).unwrap();
        assert_eq!(c.limits, limits);
        let r = row(&c, &cells("North"), "Volume");
        assert_eq!((r.between_rows, r.word), (3, WithinTolerance));
        assert_eq!(r.numbers.size_99, Some(0.0));
    }
}

#[test]
fn a_row_far_above_the_others_lies_outside() {
    let mut more = LINE.to_vec();
    more.push([31.0, 5000.0]);
    for (a, b, outside) in [(&LINE[..], &more[..], [0, 1]), (&more, &LINE, [1, 0])] {
        let (c, r) = volumes(a, b);
        assert_eq!((r.word, r.places), (WithinTolerance, words(2, 1, 0, 0)));
        assert_eq!((r.rows_outside, r.numbers.outside), (outside, 0));
        let highest = row(&c, &cells("North"), HIGHEST);
        assert_eq!((highest.word, highest.places.differs), (Differs, 1));
        let size = highest.numbers.largest.as_ref().unwrap().difference.abs();
        assert_eq!(size, 18.0);
        assert_eq!(row(&c, &cells("North"), LOWEST).word, Identical);
    }
}

#[test]
fn a_flat_cell_with_one_row_against_two() {
    let (c, r) = volumes(&LINE[..1], &LINE[..2]);
    assert_eq!((r.word, r.between_rows), (WithinTolerance, 1));
    assert_eq!((r.rows_outside, r.numbers.values), ([0, 1], 3));
    assert_eq!(row(&c, &cells("North"), HIGHEST).word, Differs);
}

#[test]
fn a_jump_is_read_from_below_and_from_above() {
    let jump = [[100.0, 0.0], [101.0, 10.0], [101.0, 15.0], [102.0, 30.0]];
    let plain = [[100.0, 0.0], [101.0, 15.0], [102.0, 30.0]];
    for (a, b, difference) in [(&jump[..], &plain[..], 5.0), (&plain, &jump, -5.0)] {
        let (_, r) = volumes(a, b);
        assert_eq!((r.word, r.numbers.outside), (Differs, 1));
        // At 100, twice at 101 and at 102, and the other two cells.
        assert_eq!(r.numbers.values, 6);
        let largest = r.numbers.largest.as_ref().unwrap();
        assert_eq!((largest.difference, r.elevation), (difference, Some(101.0)));
        assert_eq!(
            largest.values,
            if difference > 0.0 {
                [10.0, 15.0]
            } else {
                [15.0, 10.0]
            }
        );
    }
    // Two jumps at the same elevation are rows with rows.
    let (_, r) = volumes(&jump, &jump);
    assert_eq!(
        (r.word, r.between_rows, r.numbers.values),
        (Identical, 0, 6)
    );
}

/// Issue 61. The common part ends where one table jumps. The other goes on.
#[test]
fn a_jump_at_the_end_of_the_common_part_is_read_twice_too() {
    let up = [[100.0, 0.0], [101.0, 10.0], [101.0, 15.0]];
    let (_, r) = volumes(&up, &[[100.0, 0.0], [102.0, 20.0]]);
    assert_eq!((r.word, r.numbers.values), (Differs, 5));
    let largest = r.numbers.largest.as_ref().unwrap();
    assert_eq!((largest.values, r.elevation), ([15.0, 10.0], Some(101.0)));
    let down = [[101.0, 10.0], [101.0, 15.0], [102.0, 30.0]];
    let (_, r) = volumes(&down, &[[100.0, 0.0], [102.0, 30.0]]);
    assert_eq!((r.word, r.numbers.values), (Differs, 5));
    assert_eq!(r.numbers.largest.unwrap().values, [10.0, 15.0]);
}

#[test]
fn tables_without_a_common_elevation_are_not_compared() {
    let (c, r) = volumes(&LINE, &[[50.0, 1.0], [51.0, 2.0]]);
    assert_eq!((r.word, r.places), (WithinTolerance, words(2, 0, 0, 1)));
    assert!(reason(&r).contains("no elevation"), "{}", reason(&r));
    assert_eq!((r.rows_outside, r.tables_missing), ([4, 2], [0; 2]));
    assert_eq!(r.numbers.values, 2);
    for column in [LOWEST, HIGHEST] {
        let r = row(&c, &cells("North"), column);
        assert_eq!((r.word, r.places.differs), (Differs, 1));
        assert_eq!(r.place(), Some(At::Cell("North".into(), 0)));
    }
}

/// The word of a row if both files have only this number there.
fn counted(path: &str, at: [usize; 2], kind: &Kind, column: &str, pair: [f64; 2]) -> Word {
    let files = pair.map(|value| {
        let mut f = model();
        f.set(path, at, value);
        f
    });
    row(&both(&files[0], &files[1]), kind, column).word
}

/// 0.1 ft³ and less than half a last digit of both numbers together, one of which is read between two
/// rows. What it is compared with is the last digit that 32 bits hold.
#[test]
fn a_number_between_two_rows_has_a_last_digit_too() {
    let (mut a, mut b) = (model(), model());
    let ends = [[10.0, 0.375], [11.0, 0.708_333_3]];
    let outside = [ends[0], [10.5, 0.641_666_8], ends[1]];
    let inside = [ends[0], [10.5, 0.641_666_7], ends[1]];
    cell_tables(&mut a, "North", &[&ends, &ends, &ends]);
    cell_tables(&mut b, "North", &[&inside, &outside, &ends]);
    for file in [&mut a, &mut b] {
        let table = file.table(&mesh("North", CELLS));
        let Values::F64(all) = &table.values else {
            panic!("other numbers")
        };
        table.values = Values::F32(all.iter().map(|x| *x as f32).collect());
    }
    for c in [both(&a, &b), both(&b, &a)] {
        let r = row(&c, &cells("North"), "Volume");
        assert_eq!((r.word, r.places), (Differs, words(1, 1, 1, 0)));
        assert_eq!(r.place(), Some(At::Cell("North".into(), 1)));
    }
}

#[test]
fn each_kind_of_column_has_its_tolerance() {
    let (sections, storage) = (Kind::CrossSections, Kind::StorageAreas);
    let [ground, surface, volume, face] = [GROUND, SURFACE, CELLS, FACES].map(|t| mesh("North", t));
    // The value, and the one exactly on the tolerance. Shares are of the larger one.
    for (path, at, kind, column, value, on) in [
        (XS, [0, 0], &sections, LOWEST, 890.0, 890.01),
        (XS, [0, 5], &sections, "Roughness (channel)", 0.03, 0.0301),
        (XS, [0, 7], &sections, "Alpha", 1.0, 1.001),
        (XS, [0, 9], &sections, "Beta", 1.0, 1.001),
        (XS, [0, 1], &sections, "Area (channel)", 1000.0, 999.0),
        (XS, [0, 1], &sections, "Area (channel)", 0.0, 0.01),
        (XS, [0, 8], &sections, "Storage Area", 0.0, 0.01),
        (XS, [0, 6], &sections, "Top Width", -1000.0, -999.0),
        (XS, [0, 6], &sections, "Top Width", 0.0, 0.01),
        (
            XS,
            [0, 4],
            &sections,
            "Wetted perimeter (right bank)",
            0.0,
            0.01,
        ),
        (XS, [0, 3], &sections, "Conveyance (channel)", 1e6, 999e3),
        (XS, [0, 3], &sections, "Conveyance (channel)", 0.0, 0.1),
        (&volume, [0, 1], &cells("North"), "Volume", 1000.0, 999.0),
        (&volume, [0, 1], &cells("North"), "Volume", 0.0, 0.1),
        (&ground, [0, 0], &cells("North"), "Lowest ground", 9.0, 9.01),
        (
            &surface,
            [0, 0],
            &cells("North"),
            "Surface Area",
            1e3,
            999.0,
        ),
        (&surface, [0, 0], &cells("North"), "Surface Area", 0.0, 0.01),
        (&face, [0, 1], &faces("North"), "Area", 0.0, 0.01),
        (
            &face,
            [0, 2],
            &faces("North"),
            "Wetted Perimeter",
            0.0,
            0.01,
        ),
        (&face, [0, 3], &faces("North"), "Roughness", 0.03, 0.0301),
        (POND, [0, 0], &storage, "Volume", 1000.0, 999.0),
        (POND, [0, 0], &storage, "Volume", 0.0, 0.001),
    ] {
        let off = on - value;
        for (part, word) in [
            (0.99, WithinTolerance),
            (1.0, WithinTolerance),
            (1.01, Differs),
        ] {
            let other = value + part * off;
            let other = if part == 1.0 { on } else { other };
            for pair in [[value, other], [other, value]] {
                let found = counted(path, at, kind, column, pair);
                assert_eq!(found, word, "{column}: {pair:?}");
            }
        }
    }
    let metric = Limits::of("m");
    for (limit, least) in [
        (metric.area, 0.001),
        (metric.length, 0.003),
        (metric.cell_volume, 0.003),
        (metric.storage_volume, 1.0),
        (metric.storage_area, 4.0),
        (metric.conveyance, 0.003),
    ] {
        assert_eq!(
            limit,
            Tolerance::OfLargest {
                share: 0.001,
                least
            }
        );
    }
    assert_eq!(metric.elevation, Tolerance::Fixed(0.003));
}

/// A share of the largest conveyance of the section would hide it.
#[test]
fn the_lowest_conveyance_set_to_zero_differs() {
    let (path, kind) = (XS, Kind::CrossSections);
    let word = counted(path, [0, 3], &kind, "Conveyance (channel)", [920.0, 0.0]);
    assert_eq!(word, Differs);
    let mut a = model();
    for i in 0..6 {
        a.set(XS, [i, 1], 0.0);
    }
    let mut b = a.clone();
    b.set(XS, [2, 1], 1e-6);
    let c = both(&a, &b);
    let r = row(&c, &kind, "Area (channel)");
    assert_eq!((r.word, r.places), (WithinTolerance, words(1, 1, 0, 0)));
    assert_eq!(r.tolerance, Some(Limits::of("ft").area));
}

#[test]
fn a_changed_tolerance_counts_again_and_changes_no_difference() {
    let mut b = model();
    b.set(&mesh("North", CELLS), [1, 1], 105.0);
    let limits = Limits {
        cell_volume: Tolerance::Fixed(5.0),
        ..Limits::of("ft")
    };
    let c = [None, Some(limits)].map(|l| tried(&model(), &b, l).unwrap());
    let r = c.each_ref().map(|c| row(c, &cells("North"), "Volume"));
    assert_eq!(r.map(|r| r.word), [Differs, WithinTolerance]);
    assert_eq!(r.map(|r| r.numbers.outside), [1, 0]);
    let difference = |r: &Row| r.numbers.largest.as_ref().unwrap().difference;
    assert_eq!(r.map(difference), [5.0; 2]);
    assert_eq!(r[0].numbers.mean, r[1].numbers.mean);
}

/// A file that isn't prepared yet. Its areas with a curve aren't empty.
#[test]
fn curves_that_are_still_to_be_made_are_not_compared() {
    let mut b = model();
    b.remove(POND);
    b.remove(POND_INDEX);
    for (c, file) in [
        (both(&model(), &b), "Second file"),
        (both(&b, &model()), "First file"),
        (both(&b, &b), "First file"),
    ] {
        for column in [LOWEST, HIGHEST, "Volume"] {
            let r = row(&c, &Kind::StorageAreas, column);
            assert_eq!((r.word, r.places), (NotCompared, Places::default()));
            let said = reason(r);
            assert!(
                said.starts_with(file) && said.contains("fast-preprocess"),
                "{said}"
            );
        }
        assert_eq!(others(&c).len(), 3);
    }
    let pond = beside(&model(), &b, &At::Storage("Pond".into()));
    let why = pond.tables[1].as_ref().unwrap().curve.as_ref().unwrap_err();
    assert!(why.contains("fast-preprocess"), "{why}");
    // Nobody can make those of areas for which no row was entered.
    let Values::Record(columns) = &mut b.table(PONDS).values else {
        panic!("no columns")
    };
    columns.push(("Elev Vol Count", Values::I32(vec![0; 3])));
    let c = both(&b, &b);
    let r = row(&c, &Kind::StorageAreas, "Volume");
    assert!(reason(r).contains("empty"), "{}", reason(r));
    let c = both(&model(), &b);
    let r = row(&c, &Kind::StorageAreas, "Volume");
    assert_eq!((r.word, r.tables_missing), (Differs, [0, 2]));
}

/// An area without a curve is no reason to say less of those with one, and the other way round.
#[test]
fn a_storage_area_in_one_file_only_counts_for_its_own_table() {
    let curve = "Elev Vol RC";
    for (mode, column, others) in [
        (
            "Simple Area",
            "Area",
            [LOWEST, HIGHEST, "Volume"].as_slice(),
        ),
        (curve, "Volume", &["Area", "Lowest level"]),
    ] {
        let mut b = model();
        let columns = vec![
            (
                "Name",
                Values::Text(texts(&["Pond", "Lake", "Tank", "New"])),
            ),
            (
                "Mode",
                Values::Text(texts(&[curve, curve, "Simple Area", mode])),
            ),
            ("Avg Area", Values::F64(vec![0.0, 0.0, 5.0, 6.0])),
            ("Min Elev", Values::F64(vec![0.0, 0.0, 900.0, 800.0])),
        ];
        b.put(PONDS, &[4], Values::Record(columns));
        index(&mut b, POND_INDEX, &[2, 2, 0, 0]);
        for (c, file) in [(both(&model(), &b), 1), (both(&b, &model()), 0)] {
            let r = row(&c, &Kind::StorageAreas, column);
            assert_eq!(r.word, WithinTolerance);
            assert_eq!(r.left_out[file], [Place::Name(texts(&["New"]))]);
            for column in others {
                let r = row(&c, &Kind::StorageAreas, column);
                assert_eq!(
                    (r.word, r.left_out.concat().len()),
                    (Identical, 0),
                    "{column}"
                );
            }
        }
    }
}

#[test]
fn a_damaged_index_refuses_its_place_and_no_other() {
    for (path, at, to, why) in [
        (CELLS_INDEX, [1, 0], -1.0, "negative"),
        (CELLS_INDEX, [1, 1], -3.0, "negative"),
        (CELLS_INDEX, [1, 0], 8.0, "outside"),
        (CELLS_INDEX, [1, 0], f64::from(i32::MAX), "outside"),
        (CELLS_INDEX, [1, 1], f64::from(i32::MAX), "outside"),
        (CELLS, [4, 0], f64::NAN, "missing"),
        (CELLS, [5, 0], 10.5, "lower"),
    ] {
        let mut b = model();
        b.set(&mesh("North", path), at, to);
        let c = both(&model(), &b);
        let r = row(&c, &cells("North"), "Volume");
        assert_eq!((r.word, r.places), (Differs, words(2, 0, 1, 0)), "{why}");
        assert_eq!(r.tables_missing, [0, 1]);
        let missing = r.first_missing[1].as_ref().unwrap();
        assert_eq!(missing.0, Place::Number(1));
        assert!(missing.1.contains(why), "{}", missing.1);
        let c = both(&b, &b);
        let r = row(&c, &cells("North"), "Volume");
        assert_eq!(r.places, words(2, 0, 0, 1), "{why}");
        // One place says the same.
        let place = beside(&b, &b, &At::Cell("North".into(), 1));
        let table = place.tables[1].as_ref().unwrap();
        assert!(table.curve.as_ref().unwrap_err().contains(why));
    }
}

/// Half of a table can't be read: its rows say so, and all others stay.
#[test]
fn a_table_that_cannot_be_read_stops_only_its_own_rows() {
    let mut b = model();
    b.lose(&mesh("North", CELLS), &[4, 2], 1);
    for (c, file) in [
        (both(&model(), &b), "Second file"),
        (both(&b, &model()), "First file"),
    ] {
        for column in [LOWEST, HIGHEST, "Volume"] {
            let r = row(&c, &cells("North"), column);
            assert_eq!((r.word, r.places), (NotCompared, Places::default()));
            assert_eq!((r.numbers.values, r.place()), (0, None));
            assert!(reason(r).contains(file) && reason(r).contains("read"));
        }
        assert_eq!(others(&c).len(), 3);
    }
}

/// An index or a list for another number of places isn't for this mesh, or not for these names.
#[test]
fn a_table_for_another_number_of_places_is_not_compared() {
    let curves = "Geometry/Storage Areas/Volume Elevation Info";
    let faces = mesh("North", FACES_INDEX);
    for (path, kind, column, sizes) in [
        (&*faces, self::faces("North"), "Area", [3, 5]),
        (curves, Kind::StorageAreas, "Volume", [2, 4]),
        (
            &*mesh("North", CELLS_INDEX),
            cells("North"),
            "Volume",
            [2, 6],
        ),
    ] {
        for size in sizes {
            let mut b = model();
            index(&mut b, path, &vec![1; size]);
            let c = both(&model(), &b);
            let r = row(&c, &kind, column);
            assert_eq!(r.word, NotCompared, "{path} {size}");
            let why = format!("Second file: the table is for {size} places");
            assert!(reason(r).starts_with(&why), "{}", reason(r));
        }
    }
    let roughness = mesh("North", "Cells Center Manning's n");
    for size in [2, 6] {
        let mut b = model();
        b.put(&roughness, &[size], Values::F32(vec![0.04; size]));
        named(&mut b, &roughness, &["Index"], &[]);
        let c = both(&model(), &b);
        assert_eq!(
            others(&c),
            [(cells("North").to_string(), "Roughness".into())],
            "{size}"
        );
    }
}

/// A file says of a table that it has very many rows, and holds none of them.
fn claimed(f: &mut File, path: &str, rows: usize, none: Values) {
    f.put(path, &[rows, 2], none);
    f.cut(path, &[1024, 2], &[]);
}

/// Rule 2.5a: a damaged file of a few kilobytes can ask for more memory than there is.
#[test]
fn sizes_are_held_against_each_other_before_a_table_is_read() {
    let none = || Values::I32(Vec::new());
    for (path, kind, column) in [
        (mesh("North", CELLS_INDEX), cells("North"), "Volume"),
        (mesh("North", FACES_INDEX), faces("North"), "Area"),
        (POND_INDEX.into(), Kind::StorageAreas, "Volume"),
    ] {
        let mut b = model();
        claimed(&mut b, &path, 1 << 40, none());
        for (c, file) in [
            (both(&model(), &b), "Second"),
            (both(&b, &model()), "First"),
        ] {
            let r = row(&c, &kind, column);
            assert_eq!((r.word, r.places), (NotCompared, Places::default()));
            let why = format!("{file} file: the table is for {} places", 1_u64 << 40);
            assert!(reason(r).starts_with(&why), "{}", reason(r));
        }
    }
    // Those behind the cross sections may belong to inline structures. They aren't read.
    let mut b = model();
    claimed(&mut b, XS_INDEX, 1 << 40, none());
    let inline = Values::Text(texts(&["1099511627776"]));
    b.say("Geometry/Structures", "Inline Structure Count", &[], inline);
    let c = both(&b, &b);
    let r = row(&c, &Kind::CrossSections, "Alpha");
    assert_eq!(r.places, words(0, 0, 0, 2), "{}", reason(r));
    // Two spellings of the tables of cross sections would be gone through to the end.
    let mut b = model();
    for name in ["Property Tables", "Hyd Property Tables"] {
        let group = format!("Geometry/GeomPreprocess/{name}");
        index(&mut b, &format!("{group}/XSEC Info"), &[3, 3]);
        claimed(&mut b, &format!("{group}/XSEC Info"), 1 << 25, none());
    }
    let second = XS.replace("Property", "Hyd Property");
    b.put(&second, &[1], Values::F32(vec![0.0]));
    let c = both(&b, &b);
    let why = reason(row(&c, &Kind::CrossSections, LOWEST));
    assert!(why.contains("two sets of tables"), "{why}");
    assert!(!why.contains('/'), "{why}");
    // One place with more rows than a table has, in a table that isn't there.
    let mut b = model();
    claimed(
        &mut b,
        &mesh("North", CELLS),
        1 << 40,
        Values::F64(Vec::new()),
    );
    b.set(&mesh("North", CELLS_INDEX), [1, 1], 3e6);
    let c = both(&model(), &b);
    let r = row(&c, &cells("North"), "Volume");
    assert_eq!(r.tables_missing, [0, 1]);
    let why = &r.first_missing[1].as_ref().unwrap().1;
    assert!(why.contains("3000000 rows"), "{why}");
}

/// A click goes where a table is missing rather than to a difference inside the tolerance.
#[test]
fn a_missing_table_comes_before_a_small_difference() {
    let mut b = model();
    b.set(&mesh("South", CELLS), [7, 1], 300.0625);
    b.set(&mesh("South", CELLS_INDEX), [1, 1], 0.0);
    let c = both(&model(), &b);
    let r = row(&c, &cells("South"), "Volume");
    assert_eq!(
        (r.numbers.outside, r.numbers.equal + 1),
        (0, r.numbers.values)
    );
    assert_eq!(r.place(), Some(At::Cell("South".into(), 1)));
}

/// A missing number in a table that is there is none of its places.
#[test]
fn numbers_missing_in_one_file_are_counted_one_by_one() {
    for nothing in [f64::NAN, f64::INFINITY] {
        let mut b = model();
        b.set(&mesh("North", CELLS), [4, 1], nothing);
        let c = both(&model(), &b);
        let r = row(&c, &cells("North"), "Volume");
        assert_eq!((r.word, r.places), (Differs, words(2, 0, 1, 0)));
        assert_eq!((r.numbers.missing, r.tables_missing), ([0, 1], [0; 2]));
        assert_eq!(r.numbers.values, 8);
        assert_eq!(r.place(), Some(At::Cell("North".into(), 1)));
        for (c, lacks) in [(&c, 1), (&both(&b, &model()), 0)] {
            let first = &row(c, &cells("North"), "Volume").first_missing;
            let (place, why) = first[lacks].as_ref().unwrap();
            assert_eq!((place, &**why), (&Place::Number(1), "A number is missing"));
            assert!(first[1 - lacks].is_none());
        }
        let r = both(&b, &b);
        let r = row(&r, &cells("North"), "Volume");
        assert_eq!((r.word, r.numbers.missing_in_both), (WithinTolerance, 1));
        assert_eq!(r.places, words(2, 1, 0, 0));
        // A missing number has no size that could be the largest.
        b.set(&mesh("North", CELLS), [8, 1], 1202.0);
        let c = both(&model(), &b);
        let r = row(&c, &cells("North"), "Volume");
        let largest = r.numbers.largest.as_ref().unwrap();
        assert_eq!((largest.difference, r.elevation), (2.0, Some(12.0)));
    }
}

/// Two numbers of 64 bits can be further apart than the largest number there is.
#[test]
fn the_elevation_belongs_to_the_largest_difference() {
    let (mut a, mut b) = (model(), model());
    a.set(&mesh("North", CELLS), [0, 1], 1e308);
    b.set(&mesh("North", CELLS), [0, 1], -1e308);
    b.set(&mesh("North", CELLS), [1, 1], 101.0);
    let c = both(&a, &b);
    let r = row(&c, &cells("North"), "Volume");
    let largest = r.numbers.largest.as_ref().unwrap();
    assert_eq!(largest.values, [1e308, -1e308]);
    assert_eq!(r.elevation, Some(10.0));
}

#[test]
fn ghost_cells_never_count() {
    let mut b = model();
    // They have a table, other numbers, and there is one more of them in neither list.
    b.set(&mesh("North", CELLS_INDEX), [3, 1], 3.0);
    b.set(&mesh("North", "Cells Center Manning's n"), [4, 0], 9.0);
    b.set(&mesh("North", "Cells Surface Area"), [3, 0], 9.0);
    assert_eq!(others(&both(&model(), &b)), []);
}

/// The one-place view takes the ghost cells from this number, so the two have to agree.
#[test]
fn an_area_that_says_another_number_of_cells_is_not_compared() {
    let said = |north: i32| {
        let mut f = model();
        let columns = vec![
            ("Name", Values::Text(texts(&["North", "South"]))),
            ("Cell Count", Values::I32(vec![north, 3])),
        ];
        let path = "Geometry/2D Flow Areas/Attributes";
        f.put(path, &[2], Values::Record(columns));
        f
    };
    assert_eq!(others(&both(&said(3), &said(3))), []);
    for c in [both(&said(3), &said(4)), both(&said(4), &said(3))] {
        let r = row(&c, &cells("North"), "Volume");
        assert_eq!(r.word, NotCompared);
        assert!(reason(r).contains("North says 4 cells"), "{}", reason(r));
        assert_eq!(others(&c).len(), 12);
    }
}

#[test]
fn another_mesh_is_not_compared_and_says_why() {
    for (path, at, to, why) in [
        ("FacePoints Coordinate", [2, 1], 0.5, "corner point"),
        ("Faces Cell Indexes", [1, 1], 2.0, "between other cells"),
        (
            "Faces FacePoint Indexes",
            [1, 0],
            2.0,
            "between other corner points",
        ),
    ] {
        let mut b = model();
        b.set(&mesh("North", path), at, to);
        b.set(&mesh("North", CELLS), [1, 1], 777.0);
        let c = both(&model(), &b);
        for r in &c.rows {
            let north = [cells("North"), faces("North")].contains(&r.kind);
            let what = format!("{} of {}", r.column, r.kind);
            assert_eq!(
                r.word,
                if north { NotCompared } else { Identical },
                "{what}"
            );
            if north {
                let said = reason(r);
                assert!(
                    said.contains(why) && said.contains("another mesh"),
                    "{said}"
                );
                assert_eq!((r.numbers.values, r.places), (0, Places::default()));
            }
        }
        assert_eq!(others(&c).len(), 12);
        let files = written(&model(), &b);
        let [a, b] = paths(&files);
        let c = compare(a, b, None, &AtomicBool::new(false), &|_| {});
        let c = c.unwrap().unwrap();
        let place = c.place(&At::Face("North".into(), 0), c.limits).unwrap_err();
        assert!(place.to_string().contains(why), "{place}");
        assert!(c.place(&At::Face("South".into(), 0), c.limits).is_ok());
    }
    let mut more = model();
    let list = Values::I32(vec![0, 4, 4, 4, 8, 4, 12, 3, 15, 1]);
    let path = mesh("North", "Cells Face and Orientation Info");
    more.put(&path, &[5, 2], list);
    let c = both(&model(), &more);
    let said = reason(row(&c, &cells("North"), "Volume"));
    assert!(
        said.contains("3 cells in the first file and 4 in the second"),
        "{said}"
    );
}

/// Another terrain changes the lowest ground and the surface area of cells. For results that is
/// another mesh, for tables it is what people look for.
#[test]
fn cells_on_another_terrain_are_compared() {
    for (path, column) in [(GROUND, "Lowest ground"), (SURFACE, "Surface Area")] {
        let path = mesh("North", path);
        for (to, missing) in [(777.0, 0), (f64::NAN, 1)] {
            let mut b = model();
            b.set(&path, [1, 0], to);
            let c = both(&model(), &b);
            let only = [(cells("North").to_string(), column.to_owned())];
            assert_eq!(others(&c), only, "{to}");
            let r = row(&c, &cells("North"), column);
            assert_eq!((r.word, r.places), (Differs, words(2, 0, 1, 0)));
            assert_eq!(r.numbers.missing, [0, missing]);
            assert_eq!((r.tables_missing, &r.first_missing[0]), ([0; 2], &None));
            assert_eq!(r.first_missing[1].is_some(), missing == 1);
            assert_eq!(r.place(), Some(At::Cell("North".into(), 1)));
        }
        // What neither file knows is no agreement, and refuses no other cell.
        let mut a = model();
        a.set(&path, [1, 0], f64::NAN);
        let c = both(&a, &a);
        let r = row(&c, &cells("North"), column);
        assert_eq!((r.word, r.places), (WithinTolerance, words(2, 0, 0, 1)));
        assert_eq!(others(&c).len(), 1);
    }
}

/// Its unit stands in no file, and feet are never assumed.
#[test]
fn a_metric_model_compares_what_has_no_unit() {
    let metric = |f: &mut File| {
        f.say("", "Units System", &[], Values::Text(texts(&["SI Units"])));
        for area in ["North", "South"] {
            for path in [CELLS, FACES] {
                f.attributes.remove(&(mesh(area, path), "Units".into()));
            }
        }
        let all = SECTION.iter().flat_map(|(name, _)| [*name, ""]);
        let all = Values::Text(texts(&all.collect::<Vec<_>>()));
        f.say(XS, "Variables", &[SECTION.len(), 2], all);
    };
    let (mut a, mut b) = (model(), model());
    metric(&mut a);
    metric(&mut b);
    b.set(&mesh("North", FACES), [3, 3], 0.9);
    b.set(&mesh("North", FACES), [3, 1], 777.0);
    let c = both(&a, &b);
    assert_eq!((c.unit, c.limits), (Some("m"), Limits::of("m")));
    for r in &c.rows {
        let plain = r.column.starts_with("Roughness") || ["Alpha", "Beta"].contains(&&*r.column);
        let what = format!("{} of {}", r.column, r.kind);
        assert!(!r.unit.contains("ft") && !r.unit.contains("acre"), "{what}");
        if plain {
            assert_ne!(r.word, NotCompared, "{what}");
        } else {
            assert_eq!(r.word, NotCompared, "{what}");
            assert!(reason(r).contains("unit not recorded"), "{what}");
        }
    }
    let r = row(&c, &faces("North"), "Roughness");
    assert_eq!(
        (r.word, r.place()),
        (Differs, Some(At::Face("North".into(), 1)))
    );
    // A unit that the file names is counted in metres.
    for f in [&mut a, &mut b] {
        let units = Values::Text(texts(&["m", "m^3"]));
        f.say(&mesh("North", CELLS), "Units", &[2], units);
    }
    b.set(&mesh("North", CELLS), [0, 1], 0.05);
    let c = both(&a, &b);
    let r = row(&c, &cells("North"), "Volume");
    assert_eq!((r.word, r.unit.as_str()), (Differs, "m³"));
    assert_eq!(r.tolerance, Some(Limits::of("m").cell_volume));
}

/// The file says feet and the elevations of one table metres, or the other way round, or the file
/// doesn't say and a table has metres.
#[test]
fn a_table_in_other_units_than_its_model_is_not_compared() {
    let path = mesh("North", CELLS);
    let metres = |f: &mut File, volume: &str| {
        named(f, &path, &["Elevation", "Volume"], &["m", volume]);
    };
    let mut b = model();
    metres(&mut b, "ft^3");
    let mut unknown = model();
    metres(&mut unknown, "m^3");
    unknown
        .attributes
        .remove(&("".into(), "Units System".into()));
    for (f, why) in [(b, "units differ"), (unknown, "the unit is m")] {
        let c = both(&f, &f);
        for column in [LOWEST, HIGHEST, "Volume"] {
            let r = row(&c, &cells("North"), column);
            assert_eq!(r.word, NotCompared);
            assert!(reason(r).contains(why), "{}", reason(r));
        }
        assert_eq!(row(&c, &cells("South"), "Volume").word, Identical);
    }
    // In a model in metres they are what they should be, with the tolerance for metres.
    let metric = |value: f64| {
        let mut f = model();
        metres(&mut f, "m^3");
        f.say("", "Units System", &[], Values::Text(texts(&["SI Units"])));
        f.set(&path, [3, 1], value);
        f
    };
    for (value, word) in [(0.002, WithinTolerance), (0.004, Differs)] {
        let c = both(&metric(0.0), &metric(value));
        assert_eq!(row(&c, &cells("North"), "Volume").word, word, "{value}");
    }
}

#[test]
fn files_in_different_units_are_not_compared() {
    let mut b = model();
    b.say("", "Units System", &[], Values::Text(texts(&["SI Units"])));
    for (a, b) in [(model(), b.clone()), (b, model())] {
        let why = tried(&a, &b, None).unwrap_err();
        assert!(why.contains("feet") && why.contains("metres"), "{why}");
    }
}

#[test]
fn columns_are_found_by_name_and_units_by_what_they_mean() {
    // The columns the other way round, with their names.
    let mut b = model();
    for area in ["North", "South"] {
        let path = mesh(area, CELLS);
        let Values::F64(all) = &mut b.table(&path).values else {
            panic!("no numbers")
        };
        all.as_chunks_mut::<2>()
            .0
            .iter_mut()
            .for_each(|r| r.reverse());
        named(&mut b, &path, &["Volume", "Elevation"], &["ft^3", "ft"]);
    }
    // HEC-RAS 5.0.7 names no units.
    let units = SECTION.iter().flat_map(|(name, _)| [*name, ""]);
    let units = Values::Text(texts(&units.collect::<Vec<_>>()));
    b.say(XS, "Variables", &[SECTION.len(), 2], units);
    assert_eq!(others(&both(&model(), &b)), []);
    // Another name isn't compared, and neither is the column it replaces.
    let path = mesh("North", CELLS);
    named(&mut b, &path, &["Capacity", "Elevation"], &["ft^3", "ft"]);
    let c = both(&model(), &b);
    let r = row(&c, &cells("North"), "Volume");
    assert_eq!(r.word, NotCompared);
    assert!(reason(r).contains("Second file") && reason(r).contains("Volume"));
    let r = row(&c, &cells("North"), "Capacity");
    assert_eq!(r.word, NotCompared);
    assert_eq!(others(&c).len(), 2);
    let c = both(&b, &b);
    assert!(reason(row(&c, &cells("North"), "Capacity")).contains("doesn't know"));
    named(&mut b, &path, &["Capacity", "Elevation"], &["", "ft"]);
    let c = both(&b, &b);
    assert!(reason(row(&c, &cells("North"), "Capacity")).contains("unit not recorded"));
    // The same name in other units is another number.
    let mut b = model();
    named(
        &mut b,
        &path,
        &["Elevation", "Volume"],
        &["ft", "acre-feet"],
    );
    let r = both(&model(), &b);
    let r = row(&r, &cells("North"), "Volume");
    assert_eq!((r.word, r.numbers.values), (NotCompared, 0));
    assert!(reason(r).contains("ft³") && reason(r).contains("acre-feet"));
}

#[test]
fn a_table_that_one_file_lacks_altogether_is_named() {
    for (name, kind, column) in [
        ("Cells Center Manning's n", cells("North"), "Roughness"),
        ("Faces Minimum Elevation", faces("North"), "Lowest ground"),
    ] {
        let mut b = model();
        b.remove(&mesh("North", name));
        let c = both(&b, &model());
        assert_eq!(others(&c), [(kind.to_string(), column.to_owned())]);
        let r = row(&c, &kind, column);
        assert_eq!(r.word, NotCompared);
        assert!(reason(r).contains("First file"), "{}", reason(r));
        let c = both(&b, &b);
        assert_eq!(row(&c, &kind, column).word, NotCompared);
    }
    // Not prepared.
    let mut b = model();
    for name in [CELLS, CELLS_INDEX, FACES, "Faces Area Elevation Info"] {
        b.remove(&mesh("North", name));
    }
    b.remove(XS);
    b.remove(XS_INDEX);
    let c = both(&model(), &b);
    for (kind, column) in [
        (cells("North"), "Volume"),
        (faces("North"), HIGHEST),
        (Kind::CrossSections, "Alpha"),
    ] {
        let r = row(&c, &kind, column);
        assert_eq!((r.word, r.places), (NotCompared, Places::default()));
        let said = reason(r);
        assert!(
            said.contains("Second file") && said.contains("fast-preprocess"),
            "{said}"
        );
    }
    assert_eq!(row(&c, &cells("South"), "Volume").word, Identical);
}

#[test]
fn a_name_twice_or_none_stops_only_its_kind() {
    let none = "without a name";
    for (river, reach, station, why) in [
        ("White", "Upper", "1000", "two"),
        ("White", "Upper", "", none),
        ("White", "", "900", none),
        ("", "Upper", "900", none),
    ] {
        let mut b = model();
        let columns = vec![
            ("River", texts(&["White", river])),
            ("Reach", texts(&["Upper", reach])),
            ("RS", texts(&["1000", station])),
        ];
        b.put(SECTIONS, &[2], Values::Columns(columns));
        for (a, b) in [(&model(), &b), (&b, &model()), (&b, &b)] {
            let c = both(a, b);
            for r in &c.rows {
                let wrong = r.kind == Kind::CrossSections;
                assert_eq!(r.word, if wrong { NotCompared } else { Identical });
                assert!(!wrong || reason(r).contains(why), "{}", reason(r));
            }
        }
    }
}

#[test]
fn places_are_matched_by_name_and_those_of_one_file_are_left_out() {
    // The sections the other way round, with their tables.
    let mut b = model();
    let columns = |names: &[&str]| {
        vec![
            ("River", texts(&vec!["White"; names.len()])),
            ("Reach", texts(&vec!["Upper"; names.len()])),
            ("RS", texts(names)),
        ]
    };
    b.put(SECTIONS, &[2], Values::Columns(columns(&["900", "1000"])));
    let turned = Values::I32(vec![3, 3, 0, 3]);
    b.put(XS_INDEX, &[2, 2], turned);
    assert_eq!(others(&both(&model(), &b)), []);
    b.put(SECTIONS, &[2], Values::Columns(columns(&["900", "800"])));
    let c = both(&model(), &b);
    let r = row(&c, &Kind::CrossSections, "Top Width");
    assert_eq!((r.word, r.places), (WithinTolerance, words(1, 0, 0, 0)));
    let place = |station: &str| vec![Place::Name(texts(&["White", "Upper", station]))];
    assert_eq!(r.left_out, [place("1000"), place("800")]);
    assert_eq!(r.numbers.equal, r.numbers.values);
    // A 2D area that only one file has.
    let mut b = model();
    b.tables.retain(|path, _| !path.contains("/South/"));
    b.attributes
        .retain(|(path, _), _| !path.contains("/South/"));
    for (c, file) in [
        (both(&model(), &b), "Second"),
        (both(&b, &model()), "First"),
    ] {
        let r = row(&c, &cells("South"), "Volume");
        assert_eq!(r.word, NotCompared);
        let said = reason(r);
        assert!(
            said.contains(file) && said.contains("not in this model"),
            "{said}"
        );
        assert_eq!(others(&c).len(), 12);
    }
    // And what neither has is named once.
    let mut a = model();
    a.tables.retain(|path, _| path.contains("2D Flow Areas"));
    a.attributes
        .retain(|(path, _), _| path.is_empty() || path.contains("2D Flow Areas"));
    let c = both(&a, &a);
    assert_eq!(c.not_in_model, ["cross sections", "storage areas"]);
    let c = both(&model(), &a);
    let r = row(&c, &Kind::CrossSections, "Alpha");
    assert_eq!((r.word, r.left_out[0].len()), (NotCompared, 2));
    assert!(reason(r).contains("not in this model"), "{}", reason(r));
}

/// HEC-RAS 5.0.7 has a blank behind the names of some 2D areas.
#[test]
fn a_blank_behind_a_name_is_no_other_area() {
    let mut b = File::default();
    for (path, table) in model().tables {
        b.tables.insert(path.replace("/North/", "/North /"), table);
    }
    for ((path, name), value) in model().attributes {
        let path = path.replace("/North/", "/North /");
        b.attributes.insert((path, name), value);
    }
    assert_eq!(others(&both(&model(), &b)), []);
}

/// More cells in a row than are looked at before it is asked again whether to stop.
fn strip(n: usize) -> File {
    let mut f = model();
    let path = |name: &str| mesh("South", name);
    let list = (0..n).flat_map(|i| [2 * i, 2]);
    let ghosts = [2 * n, 1, 2 * n + 1, 1];
    let whole = |all: &mut dyn Iterator<Item = usize>| {
        Values::I32(all.map(|i| i as i32).collect::<Vec<_>>())
    };
    let size = [n + 2, 2];
    let info = path("Cells Face and Orientation Info");
    f.put(&info, &size, whole(&mut list.chain(ghosts)));
    let beside = (0..=n).flat_map(|i| {
        [
            if i == 0 { n } else { i - 1 },
            if i == n { n + 1 } else { i },
        ]
    });
    f.put(
        &path("Faces Cell Indexes"),
        &[n + 1, 2],
        whole(&mut { beside }),
    );
    let ends = (0..=n).flat_map(|i| [2 * i, 2 * i + 1]);
    f.put(
        &path("Faces FacePoint Indexes"),
        &[n + 1, 2],
        whole(&mut { ends }),
    );
    let corners = (0..2 * n + 2).flat_map(|i| [(i / 2) as f64, (i % 2) as f64]);
    f.put(
        &path("FacePoints Coordinate"),
        &[2 * n + 2, 2],
        Values::F64(corners.collect()),
    );
    for (name, count, key) in [
        ("Cells Minimum Elevation", n + 2, "Minimum Elevation"),
        ("Cells Surface Area", n + 2, "Surface Area"),
        ("Cells Center Manning's n", n + 2, "Index"),
        ("Faces Minimum Elevation", n + 1, "Minimum Elevation"),
    ] {
        f.put(&path(name), &[count], Values::F32(vec![1.0; count]));
        named(&mut f, &path(name), &[key], &[]);
    }
    let mut counts = vec![1; n];
    counts.extend([0, 0]);
    index(&mut f, &path(CELLS_INDEX), &counts);
    rows(&mut f, &path(CELLS), &vec![[1.0, 2.0]; n]);
    index(&mut f, &path("Faces Area Elevation Info"), &vec![1; n + 1]);
    rows(&mut f, &path(FACES), &vec![[1.0, 2.0, 3.0, 0.04]; n + 1]);
    f
}

#[test]
fn it_says_how_far_it_is_and_stops_at_once() {
    let files = written(&strip(5000), &strip(5000));
    let [a, b] = paths(&files);
    let said = std::cell::RefCell::new(Vec::new());
    let c = compare(a, b, None, &AtomicBool::new(false), &|part| {
        said.borrow_mut().push(part);
    });
    assert_eq!(others(&c.unwrap().unwrap()), []);
    let said = said.into_inner();
    assert!(said.is_sorted() && said.len() > 20, "{said:?}");
    assert_eq!((said[0], said[said.len() - 1]), (0.0, 1.0));
    for at in [0, 1, said.len() / 3, said.len() / 2, said.len() - 2] {
        let go = AtomicBool::new(false);
        let count = AtomicUsize::new(0);
        let c = compare(a, b, None, &go, &|_| {
            if count.fetch_add(1, Ordering::Relaxed) == at {
                go.store(true, Ordering::Relaxed);
            }
        });
        assert!(c.unwrap().is_none(), "stopped at {at}");
        assert_eq!(count.into_inner(), at + 1, "nothing is said after Stop");
    }
}

/// Of 5000 cells every thousand is counted by itself. What comes out is the same as in one go.
#[test]
fn what_is_counted_in_parts_is_added_up() {
    let (mut a, mut b) = (strip(5000), strip(5000));
    let volume = mesh("South", CELLS);
    for file in [&mut a, &mut b] {
        file.set(&volume, [3900, 0], 9.0);
    }
    for (cell, to) in [(10, 3.0), (2100, 1.5), (3900, 7.0), (4800, -3.0)] {
        b.set(&volume, [cell, 1], to);
    }
    for cell in 4000..4060 {
        b.set(&volume, [cell, 1], 2.0625);
    }
    b.set(&volume, [3600, 1], f64::NAN);
    for (cell, in_both) in [(3500, false), (1200, true), (2500, true), (4900, false)] {
        b.set(&mesh("South", CELLS_INDEX), [cell, 1], 0.0);
        if in_both {
            a.set(&mesh("South", CELLS_INDEX), [cell, 1], 0.0);
        }
    }
    let c = both(&a, &b);
    let r = row(&c, &cells("South"), "Volume");
    assert_eq!((r.word, r.places), (Differs, words(4931, 60, 7, 2)));
    let n = &r.numbers;
    assert_eq!((n.values, n.places, n.equal), (4995, 4995, 4931));
    assert_eq!((n.inside, n.outside, n.missing), (4991, 4, [0, 1]));
    assert_eq!(n.mean, Some((0.5 + 60.0 * 0.0625) / 4995.0));
    // 1 % of them are 49, and 64 aren't zero.
    assert_eq!(n.size_99, Some(0.0625));
    // 5 and -5 are as large as each other: the first place counts.
    let largest = n.largest.as_ref().unwrap();
    assert_eq!(largest.difference, 5.0);
    assert_eq!(
        (&largest.place, r.elevation),
        (&Place::Number(3900), Some(9.0))
    );
    assert_eq!(r.tables_missing, [0, 2]);
    let missing = r.first_missing[1].as_ref().unwrap();
    assert_eq!(missing.0, Place::Number(3500));
    assert!(reason(r).contains("1200"), "{}", reason(r));
}

/// The program reads 262,144 rows of a table with two columns together. Cell 436 has some before and
/// some behind that.
#[test]
fn rows_of_one_place_in_two_blocks_are_read() {
    let mut a = strip(1000);
    let mut counts = vec![600; 1000];
    counts.extend([0, 0]);
    index(&mut a, &mesh("South", CELLS_INDEX), &counts);
    let all = (0..600_000).map(|i| [f64::from(i % 600), f64::from(i)]);
    rows(&mut a, &mesh("South", CELLS), &all.collect::<Vec<_>>());
    let mut b = a.clone();
    b.set(&mesh("South", CELLS), [262_150, 1], 262_850.0);
    let c = both(&a, &b);
    let r = row(&c, &cells("South"), "Volume");
    assert_eq!((r.word, r.places), (Differs, words(999, 0, 1, 0)));
    assert_eq!((r.numbers.values, r.numbers.equal), (600_000, 599_999));
    let largest = r.numbers.largest.as_ref().unwrap();
    assert_eq!(largest.values, [262_150.0, 262_850.0]);
    assert_eq!(
        (&largest.place, r.elevation),
        (&Place::Number(436), Some(550.0))
    );
    assert_eq!(others(&c).len(), 1);
}

/// Every cell points at the whole table. Going through that would take hours.
#[test]
fn an_index_that_asks_for_too_much_is_refused() {
    let mut a = strip(5000);
    let all = vec![[1.0, 2.0]; 30_000];
    rows(&mut a, &mesh("South", CELLS), &all);
    let whole = (0..5002).flat_map(|i| [0, if i < 5000 { 30_000 } else { 0 }]);
    let whole = Values::I32(whole.collect());
    a.table(&mesh("South", CELLS_INDEX)).values = whole;
    let c = both(&a, &a);
    let r = row(&c, &cells("South"), "Volume");
    assert_eq!((r.word, r.numbers.values), (NotCompared, 0));
    assert!(reason(r).contains("rows"));
    assert_eq!(others(&c).len(), 3);
}

/// From Stop to the end it takes a small part of what the rest would have taken.
#[test]
fn stop_ends_a_long_table_in_the_middle() {
    let n = 30_000;
    let mut f = strip(n);
    let mut counts = vec![40; n];
    counts.extend([0, 0]);
    index(&mut f, &mesh("South", CELLS_INDEX), &counts);
    let all = (0..40 * n).map(|i| [(i % 40) as f64, i as f64]);
    rows(&mut f, &mesh("South", CELLS), &all.collect::<Vec<_>>());
    let files = written(&f, &f);
    let [a, b] = paths(&files);
    // The six tables of the first area say it once each, and this one is the next.
    let rest = |stop: bool| {
        let (go, count) = (AtomicBool::new(false), AtomicUsize::new(0));
        let since = std::cell::Cell::new(None);
        let c = compare(a, b, None, &go, &|_| {
            if count.fetch_add(1, Ordering::Relaxed) == 8 {
                since.set(Some(std::time::Instant::now()));
                go.store(stop, Ordering::Relaxed);
            }
        });
        assert_eq!(c.unwrap().is_none(), stop);
        since.get().unwrap().elapsed()
    };
    let (stopped, whole) = (rest(true), rest(false));
    assert!(stopped * 8 < whole, "{stopped:?} of {whole:?}");
}

/// Another program can have them for itself afterwards, also if it was stopped.
#[cfg(windows)]
#[test]
fn no_file_stays_open() {
    use std::os::windows::fs::OpenOptionsExt;
    let alone = |path: &Path| {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).share_mode(0).open(path)
    };
    let files = written(&model(), &model());
    let [a, b] = paths(&files);
    for stop in [false, true] {
        let go = AtomicBool::new(false);
        let c = compare(a, b, None, &go, &|part| {
            go.store(stop && part > 0.4, Ordering::Relaxed);
        });
        let c = c.unwrap();
        assert_eq!(c.is_none(), stop);
        for path in [a, b] {
            alone(path).unwrap();
        }
        if let Some(c) = c {
            c.place(&At::Cell("North".into(), 0), c.limits).unwrap();
            alone(a).unwrap();
        }
    }
}

/// Changed to another one of the same size and date, at every moment of the comparison: what comes out
/// belongs to what it says it compared, or nothing does.
#[test]
fn a_file_replaced_while_it_is_read_is_refused() {
    let mut other = model();
    other.set(&mesh("South", CELLS), [7, 1], 555.0);
    replaced_by(&other);
    // The list that the mesh was taken from now has fewer rows than cells, at the same address.
    let list = mesh("South", "Cells Face and Orientation Info");
    other.table(&list).size = vec![1, 10];
    replaced_by(&other);
}

fn replaced_by(other: &File) {
    let second = other.bytes();
    assert_eq!(model().bytes().len(), second.len());
    let known = both(&model(), &model()).sha256[0];
    let mut refused = 0;
    let mut moments = 1;
    let mut at = 0;
    while at < moments {
        for restored in [true, false] {
            let files = written(&model(), &model());
            let [a, b] = paths(&files);
            let count = AtomicUsize::new(0);
            let c = compare(a, b, None, &AtomicBool::new(false), &|_| {
                if count.fetch_add(1, Ordering::Relaxed) != at {
                    return;
                }
                use std::io::Write;
                let mut f = std::fs::OpenOptions::new().write(true).open(b).unwrap();
                let date = f.metadata().unwrap().modified().unwrap();
                f.write_all(&second).unwrap();
                let later = date + std::time::Duration::from_secs(9);
                f.set_modified(if restored { date } else { later }).unwrap();
            });
            moments = count.into_inner();
            match c {
                Ok(c) => {
                    let c = c.unwrap();
                    let same = c.sha256[1] == known;
                    assert_eq!(others(&c).is_empty(), same, "at {at} of {moments}");
                    assert!(!same || at + 1 == moments, "at {at} of {moments}");
                }
                Err(e) => {
                    assert!(e.reason.contains("Second file"), "{}", e.reason);
                    assert!(e.reason.contains("changed"), "{}", e.reason);
                    refused += 1;
                }
            }
        }
        at += 1;
    }
    assert!(refused > 2, "{refused}");
}

#[test]
fn a_file_that_is_no_geometry_is_named() {
    let files = written(&model(), &File::default());
    let [a, b] = paths(&files);
    let tried = |a: &Path, b: &Path| {
        let c = compare(a, b, None, &AtomicBool::new(false), &|_| {});
        c.unwrap_err().reason
    };
    assert!(tried(a, b).contains("Second file"));
    assert!(tried(b, a).contains("First file"));
    std::fs::write(b, &model().bytes()[..2000]).unwrap();
    assert!(tried(a, b).contains("Second file"));
    std::fs::remove_file(b).unwrap();
    assert!(tried(a, b).contains("isn't there"));
}

#[test]
fn one_place_shows_both_tables_and_the_rows_that_differ() {
    let (a, mut b) = (model(), model());
    b.set(&mesh("South", CELLS), [4, 1], 201.0);
    let place = beside(&a, &b, &At::Cell("South".into(), 1));
    let matched = place.rows.as_ref().unwrap();
    assert!(!matched.between_rows && matched.points.len() == 3);
    let point = matched.points[1];
    assert_eq!((point.elevation, point.at.map(|s| s.row)), (21.0, [1, 1]));
    let tables = place.tables.each_ref().map(|t| t.as_ref().unwrap());
    assert_eq!(tables[1].curve.as_ref().unwrap().values.len(), 6);
    let column = |place: &Beside, name: &str| {
        let found = place.columns.iter().find(|c| c.row.column == name);
        found.unwrap_or_else(|| panic!("no {name}")).clone()
    };
    let volume = column(&place, "Volume");
    assert_eq!(volume.row.word, Differs);
    let higher = State::Higher;
    let all = [
        ([0.0; 2], State::Inside),
        ([200.0, 201.0], higher),
        ([800.0; 2], State::Inside),
    ];
    assert_eq!(volume.values, all);
    for name in [
        LOWEST,
        HIGHEST,
        "Lowest ground",
        "Surface Area",
        "Roughness",
    ] {
        let c = column(&place, name);
        assert_eq!((c.row.word, c.values.len()), (Identical, 1), "{name}");
    }
    // As curves: where they are read, and a point between two rows.
    b.set(&mesh("South", CELLS_INDEX), [1, 0], 4.0);
    b.set(&mesh("South", CELLS_INDEX), [1, 1], 2.0);
    let place = beside(&a, &b, &At::Cell("South".into(), 1));
    let matched = place.rows.as_ref().unwrap();
    assert!(matched.between_rows);
    assert_eq!((matched.rows_outside, matched.points.len()), ([1, 0], 2));
    // The same words as in the whole comparison.
    let c = both(&a, &b);
    for (name, word) in [("Volume", Differs), (LOWEST, Differs), (HIGHEST, Identical)] {
        assert_eq!(column(&place, name).row.word, word, "{name}");
        assert_eq!(row(&c, &cells("South"), name).word, word, "{name}");
    }
    // A table in one file only.
    b.set(&mesh("South", CELLS_INDEX), [1, 1], 0.0);
    let place = beside(&a, &b, &At::Cell("South".into(), 1));
    assert!(place.tables[0].is_ok() && place.rows.is_none());
    let volume = column(&place, "Volume");
    assert_eq!((volume.row.word, volume.values.len()), (Differs, 0));
    let missing = volume.row.first_missing[1].as_ref().unwrap();
    assert!(missing.1.contains("empty"));
    let place = beside(&a, &b, &section("900"));
    assert_eq!(column(&place, "Conveyance (channel)").values.len(), 3);
    let place = beside(&a, &b, &At::Storage("Tank".into()));
    assert_eq!(column(&place, "Area").values, [([5.0; 2], State::Inside)]);
}

/// Two files that differ in every way a place can: in numbers, in rows, in tables that are damaged,
/// empty or only in one file, in numbers that are missing, and in places.
fn all_kinds() -> [File; 2] {
    let (mut a, mut b) = (model(), model());
    for (path, at, to, ..) in changes() {
        b.set(&path, at, to);
    }
    let north = |name: &str| mesh("North", name);
    b.set(&north(CELLS_INDEX), [0, 0], -1.0);
    for file in [&mut a, &mut b] {
        file.set(&north(CELLS_INDEX), [1, 1], 50.0);
    }
    b.set(&north(FACES_INDEX), [0, 1], 0.0);
    b.set(&north(FACES), [2, 0], 10.5);
    b.set(&north(FACES), [4, 1], f64::NAN);
    a.set(&north(FACES), [7, 2], f64::INFINITY);
    b.set(&north("Cells Center Manning's n"), [1, 0], f64::NAN);
    b.remove(&north("Cells Surface Area"));
    let names = |last: &str| {
        vec![
            ("River", texts(&["White"; 2])),
            ("Reach", texts(&["Upper"; 2])),
            ("RS", texts(&[last, "900"])),
        ]
    };
    a.put(SECTIONS, &[2], Values::Columns(names("1100")));
    ponds(&mut b, ["Simple Area", "Elev Vol RC", "Simple Area"]);
    [a, b]
}

/// What the whole comparison says is what its places say one by one, in the order of their names: the
/// first of equal differences counts.
fn adds_up(first: &File, second: &File, sections: &[&str], what: &str) {
    let files = written(first, second);
    let [one, other] = paths(&files);
    let c = compare(one, other, None, &AtomicBool::new(false), &|_| {});
    let c = c.unwrap().unwrap();
    let mut places: Vec<_> = sections.iter().map(|name| section(name)).collect();
    places.extend(["Lake", "Pond", "Tank"].map(|name| At::Storage(name.into())));
    for area in ["North", "South"] {
        places.extend((0..3).map(|i| At::Cell(area.into(), i)));
        places.extend((0..4).map(|i| At::Face(area.into(), i)));
    }
    let mut found = Vec::new();
    for place in &places {
        let kind = match place {
            At::Cell(area, _) => cells(area),
            At::Face(area, _) => faces(area),
            At::Section(..) => Kind::CrossSections,
            At::Storage(_) => Kind::StorageAreas,
        };
        match c.place(place, c.limits) {
            Ok(beside) => found.extend(beside.columns),
            // Then nothing of its kind is compared.
            Err(why) => {
                for r in c.rows.iter().filter(|r| r.kind == kind) {
                    assert_eq!(r.places, Places::default(), "{what}: {place}: {why}");
                }
            }
        }
    }
    for whole in &c.rows {
        let what = format!("{what}: {} of {}", whole.column, whole.kind);
        let mut sum = Row {
            word: whole.word,
            left_out: whole.left_out.clone(),
            reason: whole.reason.clone(),
            places: Places::default(),
            numbers: Default::default(),
            elevation: None,
            between_rows: 0,
            rows_outside: [0; 2],
            other_row_count: 0,
            tables_missing: [0; 2],
            first_missing: [None, None],
            ..whole.clone()
        };
        let own = found.iter().map(|c| &c.row);
        let own = own.filter(|r| (&r.kind, &r.column) == (&whole.kind, &whole.column));
        for r in own {
            let own = (&r.unit, r.tolerance);
            let why = &r.reason;
            assert_eq!(own, (&whole.unit, whole.tolerance), "{what}: {why:?}");
            if whole.places == Places::default() {
                assert_eq!(why, &whole.reason, "{what}");
            }
            sum.places.identical += u64::from(r.word == Identical);
            sum.places.within += u64::from(r.word == WithinTolerance);
            sum.places.differs += u64::from(r.word == Differs);
            let counted = r.places != Places::default();
            sum.places.not_compared += u64::from(r.word == NotCompared && counted);
            sum.between_rows += r.between_rows;
            sum.other_row_count += r.other_row_count;
            let (all, n) = (&mut sum.numbers, &r.numbers);
            for (all, n) in [
                (&mut all.values, n.values),
                (&mut all.places, n.places),
                (&mut all.equal, n.equal),
                (&mut all.inside, n.inside),
                (&mut all.outside, n.outside),
                (&mut all.missing_in_both, n.missing_in_both),
            ] {
                *all += n;
            }
            for f in 0..2 {
                sum.rows_outside[f] += r.rows_outside[f];
                sum.tables_missing[f] += r.tables_missing[f];
                sum.numbers.missing[f] += r.numbers.missing[f];
                if sum.first_missing[f].is_none() {
                    sum.first_missing[f].clone_from(&r.first_missing[f]);
                }
            }
            let size = |r: &Row| r.numbers.largest.as_ref().map(|l| l.difference.abs());
            if size(r) > size(&sum) {
                sum.numbers.largest.clone_from(&r.numbers.largest);
                sum.elevation = r.elevation;
            }
        }
        (sum.numbers.mean, sum.numbers.size_99) = (whole.numbers.mean, whole.numbers.size_99);
        assert_eq!(sum, *whole, "{what}");
    }
}

/// Issue 61.
#[test]
fn the_places_one_by_one_add_up_to_the_whole() {
    let [a, b] = all_kinds();
    adds_up(&a, &b, &["900"], "a and b");
    adds_up(&b, &a, &["900"], "b and a");
    adds_up(&a, &a, &["1100", "900"], "a twice");
    adds_up(&b, &b, &["1000", "900"], "b twice");
}

/// The same table with another number of rows: the first ones, or some of zeros behind them.
fn with_rows(f: &mut File, path: &str, change: impl Fn(usize) -> usize) {
    let table = f.table(path);
    let wide: usize = table.size[1..].iter().product();
    table.size[0] = change(table.size[0]);
    let all = table.size[0] * wide;
    match &mut table.values {
        Values::F32(v) => v.resize(all, 0.0),
        Values::F64(v) => v.resize(all, 0.0),
        Values::I32(v) => v.resize(all, 0),
        _ => panic!("no numbers in {path}"),
    }
}

/// Whatever is wrong with one table of a place, the place says of each column what the list says.
#[test]
fn the_places_add_up_with_each_table_missing_or_of_another_size() {
    let (a, mut b) = (model(), model());
    for (path, at, to, ..) in changes() {
        b.set(&path, at, to);
    }
    let area = mesh("North", "");
    let paths = b.tables.keys().filter(|path| path.starts_with(&area));
    let mut paths: Vec<_> = paths.cloned().collect();
    paths.extend([XS, XS_INDEX, POND, POND_INDEX].map(String::from));
    assert!(paths.len() > 14, "{paths:?}");
    let try_one = |path: &String| {
        for (rows, what) in [(0, "missing"), (1, "less"), (2, "more"), (3, "real cells")] {
            let mut b = b.clone();
            match rows {
                0 => b.remove(path),
                1 => with_rows(&mut b, path, |n| n - 1),
                2 => with_rows(&mut b, path, |n| n + 1),
                _ => with_rows(&mut b, path, |n| n.min(3)),
            }
            let what = format!("{path}, {what}");
            adds_up(&a, &b, &["1000", "900"], &what);
            adds_up(&b, &a, &["1000", "900"], &what);
        }
    };
    std::thread::scope(|s| {
        for some in paths.chunks(paths.len().div_ceil(4)) {
            s.spawn(move || some.iter().for_each(try_one));
        }
    });
}

/// The one-place view of one file takes the same tables, and refuses for the same reasons as before.
#[test]
fn a_list_of_the_real_cells_alone_is_read_by_their_number() {
    let read = |f: &File| {
        let files = written(f, f);
        let catalog = ras_gui_core::tables::open(paths(&files)[0]).unwrap();
        catalog
            .read(At::Cell("North", 2))
            .map_err(|e| e.to_string())
    };
    let (ground, surface) = (mesh("North", GROUND), mesh("North", SURFACE));
    let mut f = model();
    f.set(&ground, [2, 0], 7.5);
    let about = vec![
        ("Name", Values::Text(texts(&["North", "South"]))),
        ("Cell Count", Values::I32(vec![3, 3])),
    ];
    f.put(
        "Geometry/2D Flow Areas/Attributes",
        &[2],
        Values::Record(about),
    );
    with_rows(&mut f, &ground, |_| 3);
    let table = read(&f).unwrap();
    assert_eq!(table.singles[0].column.name, "Lowest ground");
    assert_eq!(table.singles[0].value.value(), 7.5);
    with_rows(&mut f, &surface, |_| 4);
    let why = "The place count is 5 but Cells Surface Area has 4 rows";
    assert_eq!(read(&f).unwrap_err(), why);
    // Beside another file the others stay, and nobody says that it isn't in the file.
    let place = beside(&model(), &f, &At::Cell("North".into(), 2));
    let table = place.tables[1].as_ref().unwrap();
    assert!(table.curve.is_ok() && table.not_recorded.is_empty());
    assert_eq!(
        (table.singles.len(), &*table.unreadable),
        (2, &[why.to_owned()][..])
    );
    // What is wrong with the curve comes first.
    f.set(&mesh("North", CELLS_INDEX), [2, 0], -1.0);
    assert_eq!(
        read(&f).unwrap_err(),
        "The table has a negative Starting Index"
    );
    f.remove(&mesh("North", CELLS_INDEX));
    assert!(read(&f).unwrap_err().contains("fast-preprocess"));
}

/// Another place that only one file has is no news about this one.
#[test]
fn one_place_says_nothing_of_the_others() {
    let mut b = model();
    let columns = vec![
        ("River", texts(&["White"; 2])),
        ("Reach", texts(&["Upper"; 2])),
        ("RS", texts(&["800", "900"])),
    ];
    b.put(SECTIONS, &[2], Values::Columns(columns));
    let place = beside(&model(), &b, &section("900"));
    assert_eq!(place.columns.len(), 11);
    for c in place.columns {
        assert_eq!(c.row.word, Identical, "{}", c.row.column);
        assert_eq!(c.row.left_out, [[], []]);
    }
}

/// Another tolerance changes its words at once: it takes no file.
#[test]
fn one_place_is_counted_again_without_its_files() {
    let mut b = model();
    b.set(&mesh("South", CELLS), [4, 1], 201.0);
    let files = written(&model(), &b);
    let [first, second] = paths(&files);
    let c = compare(first, second, None, &AtomicBool::new(false), &|_| {});
    let c = c.unwrap().unwrap();
    let place = At::Cell("South".into(), 1);
    let found = c.place(&place, c.limits).unwrap();
    drop(files);
    assert!(c.place(&place, c.limits).is_err());
    let again = |limits| c.count(&place, &found.tables, limits).unwrap();
    assert_eq!(again(c.limits), found.columns);
    let cell_volume = Tolerance::Fixed(1.0);
    for (now, before) in again(Limits {
        cell_volume,
        ..c.limits
    })
    .iter()
    .zip(&found.columns)
    {
        let words = [&before.row, &now.row].map(|r| r.word);
        let volume = now.row.column == "Volume";
        assert_eq!(
            words,
            if volume {
                [Differs, WithinTolerance]
            } else {
                [Identical; 2]
            }
        );
        assert_eq!(now.row.numbers.mean, before.row.numbers.mean);
    }
}

#[test]
fn one_place_that_cannot_be_shown_says_why() {
    let mut b = model();
    b.set(&mesh("North", CELLS_INDEX), [3, 1], 3.0);
    let files = written(&b, &b);
    let [a, second] = paths(&files);
    let c = compare(a, second, None, &AtomicBool::new(false), &|_| {});
    let c = c.unwrap().unwrap();
    for place in [
        At::Cell("North".into(), 3),
        At::Cell("Nowhere".into(), 0),
        section("7.7"),
    ] {
        let why = c.place(&place, c.limits).unwrap_err().to_string();
        assert!(why.contains("has this place"), "{why}");
    }
    assert!(c.place(&At::Cell("North".into(), 2), c.limits).is_ok());
    b.set(&mesh("North", CELLS), [0, 1], 5.0);
    std::fs::write(second, b.bytes()).unwrap();
    let why = c.place(&At::Cell("North".into(), 2), c.limits).unwrap_err();
    assert!(matches!(&why, Refusal::File(why, _) if why.contains("Out of date")));
}

/// Files that h5py wrote for other tests. Their faces name cells that aren't there, which is no mesh.
#[test]
fn the_small_files_of_other_tests() {
    let file = |name: &str| Path::new("tests/data").join(format!("{name}.hdf"));
    let go = AtomicBool::new(false);
    let pair = |a, b| compare(&file(a), &file(b), None, &go, &|_| {});
    let c = pair("places", "places").unwrap().unwrap();
    let (areas, others): (Vec<_>, Vec<_>) = c
        .rows
        .iter()
        .partition(|r| matches!(r.kind, Kind::Cells(_) | Kind::Faces(_)));
    assert_eq!((areas.len(), others.len()), (24, 9));
    for r in areas {
        assert!(r.word == NotCompared && reason(r).contains("names cell -1"));
    }
    for r in others {
        assert_eq!(r.word, Identical, "{} {:?}", r.column, r.reason);
    }
    assert!(pair("places", "places-metric").is_err());
}

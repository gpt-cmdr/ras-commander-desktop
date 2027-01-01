//! What `docs/rules.md` says about comparing two results (2.1 to 2.8a and 2.13), on made-up files.

use ras_gui_core::validate::{
    Cells, Comparison, Differences, Flooded, Kind, Numbers, Place, Quantity, Row, Settings, Volume,
    Why, Word, compare,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[path = "data/hdf.rs"]
mod hdf;
use hdf::{File, Values, texts};

#[path = "data/origins.rs"]
mod origins;

use Quantity::{
    Flow, HighestFlow, HighestFlowTime, HighestVelocity, HighestWaterSurface, Velocity,
    VolumeError, WaterSurface,
};
use Word::{Differs, Identical, NotCompared, WithinTolerance};

const VOLUME: &str = "Results/Unsteady/Summary/Volume Accounting";
const PLAN: &str = "Plan Data/Plan Information";
const LEVEL: &str = "Water Surface";
const HIGHEST_LEVEL: &str = "Maximum Water Surface";
const SPEED: &str = "Face Velocity";
const HIGHEST_SPEED: &str = "Maximum Face Velocity";
const STAMPS: &str = "Time Date Stamp (ms)";
const ONE_ONLY: &str = "wet in one result only (dry, or without a water surface, in the other)";

/// A path below the values that are written over time.
fn time(rest: &str) -> String {
    format!("Results/Unsteady/Output/Output Blocks/Base Output/Unsteady Time Series/{rest}")
}

/// A path below the highest values.
fn high(rest: &str) -> String {
    format!("Results/Unsteady/Output/Output Blocks/Base Output/Summary Output/{rest}")
}

fn area(name: &str, rest: &str) -> String {
    format!("2D Flow Areas/{name}/{rest}")
}

fn mesh(name: &str, rest: &str) -> String {
    format!("Geometry/2D Flow Areas/{name}/{rest}")
}

fn cells(area: &str) -> Kind {
    Kind::Cells(area.into())
}

fn faces(area: &str) -> Kind {
    Kind::Faces(area.into())
}

fn named(parts: &[&str]) -> Place {
    Place::Name(texts(parts))
}

const TIMES: [&str; 4] = [
    "01JAN2024 22:00:00:000",
    "01JAN2024 23:00:00:000",
    "01JAN2024 24:00:00:000",
    "02JAN2024 01:00:00:000",
];

fn empty(unit: &str, times: &[&str], start: &str, end: &str) -> File {
    let mut f = File::default();
    f.say(
        "Results/Unsteady",
        "Program Version",
        &[],
        Values::Text(texts(&["HEC-RAS 7.0.2 October 2026"])),
    );
    f.say("", "Units System", &[], Values::Text(texts(&[unit])));
    let mut plan = |name: &str, text: &str| f.say(PLAN, name, &[], Values::Text(texts(&[text])));
    plan("Simulation Start Time", start);
    plan("Simulation End Time", end);
    f.put(&time(STAMPS), &[times.len()], Values::Text(texts(times)));
    volume(&mut f, "", [-2.5, 0.125]);
    f
}

fn volume(f: &mut File, of: &str, [error, percent]: [f32; 2]) {
    let path = format!("{VOLUME}{of}");
    f.say(&path, "Error", &[], Values::F32(vec![error]));
    f.say(&path, "Error Percent", &[], Values::F32(vec![percent]));
    let unit = Values::Text(texts(&["Acre Feet"]));
    f.say(&path, "Vol Accounting in", &[], unit);
}

/// Three cells in a row, `ground` high and with these depths and surface areas, a ghost cell at each
/// end, and the four faces across the row. The water rises by a quarter each time.
fn add_area(f: &mut File, name: &str, ground: f32, depths: [f32; 3], sizes: [f32; 3]) {
    let times = f.table(&time(STAMPS)).size[0];
    let nan = f32::NAN;
    let [a, b, c] = sizes;
    let table = Values::I32(vec![0, 4, 4, 4, 8, 4, 12, 1, 13, 1]);
    f.put(
        &mesh(name, "Cells Face and Orientation Info"),
        &[5, 2],
        table,
    );
    let lowest = Values::F32(vec![ground, ground, ground, nan, nan]);
    f.put(&mesh(name, "Cells Minimum Elevation"), &[5], lowest);
    let sizes = Values::F32(vec![a, b, c, 0.0, 0.0]);
    f.put(&mesh(name, "Cells Surface Area"), &[5], sizes);
    let beside = Values::I32(vec![3, 0, 0, 1, 1, 2, 2, 4]);
    f.put(&mesh(name, "Faces Cell Indexes"), &[4, 2], beside);
    let ends = Values::I32(vec![0, 4, 1, 5, 2, 6, 3, 7]);
    f.put(&mesh(name, "Faces FacePoint Indexes"), &[4, 2], ends);
    let lowest = Values::F32(vec![ground; 4]);
    f.put(&mesh(name, "Faces Minimum Elevation"), &[4], lowest);
    let corners = (0..8).flat_map(|i| [f64::from(i % 4) * 10.0, f64::from(i / 4) * 10.0]);
    let corners = Values::F64(corners.collect());
    f.put(&mesh(name, "FacePoints Coordinate"), &[8, 2], corners);
    let normals = Values::F32([1.0, 0.0, 10.0].repeat(4));
    let normal = "Faces NormalUnitVector and Length";
    f.put(&mesh(name, normal), &[4, 3], normals);

    let level = |t: usize| depths.map(|d| ground + d + 0.25 * t as f32);
    let row = |v: [f32; 3]| [v[0], v[1], v[2], 0.0, 0.0];
    let levels = (0..times).flat_map(|t| row(level(t))).collect();
    let path = time(&area(name, LEVEL));
    f.put(&path, &[times, 5], Values::F32(levels));
    let speed = |t: usize| [1.0, 1.5, -2.0, 0.5].map(|v: f32| v + 0.125 * t as f32);
    let speeds = (0..times).flat_map(speed).collect();
    let path = time(&area(name, SPEED));
    f.put(&path, &[times, 4], Values::F32(speeds));
    let last = times - 1;
    let when = [last as f32 / 24.0; 5];
    let levels = [row(level(last)), when].concat();
    let path = high(&area(name, HIGHEST_LEVEL));
    f.put(&path, &[2, 5], Values::F32(levels));
    let speeds = [speed(last), [last as f32 / 24.0; 4]].concat();
    let path = high(&area(name, HIGHEST_SPEED));
    f.put(&path, &[2, 4], Values::F32(speeds));
    volume(f, &format!("/Volume Accounting 2D/{name}"), [0.5, 0.25]);
}

/// Two sections of a river, with a wave that passes the second one an hour later.
fn add_sections(f: &mut File, stations: &[&str; 2]) {
    let times = f.table(&time(STAMPS)).size[0];
    let columns = vec![
        ("River", texts(&["White"; 2])),
        ("Reach", texts(&["Upper"; 2])),
        ("RS", texts(stations)),
    ];
    let path = "Geometry/Cross Sections/Attributes";
    f.put(path, &[2], Values::Columns(columns));
    let mut over_time = |name: &str, first: f32, second: f32| {
        let all = (0..times).flat_map(|t| [first + t as f32, second + t as f32]);
        let path = time(&format!("Cross Sections/{name}"));
        f.put(&path, &[times, 2], Values::F32(all.collect()));
    };
    over_time(LEVEL, 50.0, 40.0);
    over_time("Velocity Channel", 3.0, 4.0);
    over_time("Flow", 1000.0, 2000.0);
    let mut highest = |name: &str, first: f32, second: f32, more: usize| {
        let mut all = vec![first, second];
        all.extend(vec![7.0; 2 * more]);
        all.extend([2.0 / 24.0, 3.0 / 24.0]);
        let path = high(&format!("Cross Sections/{name}"));
        f.put(&path, &[2 + more, 2], Values::F32(all));
    };
    highest(HIGHEST_LEVEL, 53.5, 43.5, 1);
    highest("Maximum Channel Velocity", 6.5, 7.5, 2);
    highest("Maximum Flow", 1010.0, 2010.0, 1);
}

fn add_ponds(f: &mut File) {
    let times = f.table(&time(STAMPS)).size[0];
    let names = vec![("Name", texts(&["Pond", "Lake"]))];
    f.put(
        "Geometry/Storage Areas/Attributes",
        &[2],
        Values::Columns(names),
    );
    let levels = (0..times).flat_map(|t| [30.0 + t as f32, 35.0]).collect();
    let path = time("Storage Areas/Water Surface");
    f.put(&path, &[times, 2], Values::F32(levels));
    let highest = Values::F32(vec![33.5, 35.5, 0.125, 0.0]);
    f.put(
        &high("Storage Areas/Maximum Water Surface"),
        &[2, 2],
        highest,
    );
}

/// A reference line in each of the areas, and a boundary line of the same name in each.
fn add_lines(f: &mut File, areas: [&str; 2]) {
    let times = f.table(&time(STAMPS)).size[0];
    let columns = vec![
        ("Name", texts(&["Bridge", "Weir"])),
        ("SA-2D", texts(&areas)),
    ];
    let path = "Geometry/Reference Lines/Attributes";
    f.put(path, &[2], Values::Columns(columns));
    let names = [format!("Bridge|{}", areas[0]), format!("Weir|{}", areas[1])];
    let path = time("Reference Lines/Name");
    f.put(&path, &[2], Values::Text(names.to_vec()));
    // The highest is furthest from zero, whatever its sign.
    let wave = [100.0, 300.0, 200.0, 100.0];
    let flows = |sign: f32| (0..times).map(move |t| sign * wave[t % 4]);
    let both = flows(1.0).zip(flows(-2.0)).flat_map(|(a, b)| [a, b]);
    let path = time("Reference Lines/Flow");
    f.put(&path, &[times, 2], Values::F32(both.collect()));
    let columns = vec![("Name", texts(&["Inflow"; 2])), ("SA-2D", texts(&areas))];
    let path = "Geometry/Boundary Condition Lines/Attributes";
    f.put(path, &[2], Values::Columns(columns));
    for (sign, name) in [(4.0, areas[0]), (-8.0, areas[1])] {
        let path = time(&area(name, "Boundary Conditions/Inflow"));
        let table = flows(sign).flat_map(|flow| [11.0, flow]).collect();
        f.put(&path, &[times, 2], Values::F32(table));
        let columns = Values::Text(texts(&["Stage", "Flow"]));
        f.say(&path, "Columns", &[2], columns);
        // HEC-RAS keeps these beside it.
        let path = format!("{path} - Flow per Face");
        f.put(&path, &[times, 1], Values::F32(vec![1.0; times]));
    }
}

/// Everything a row of the table can be about, in feet.
fn mixed() -> File {
    let mut f = empty(
        "US Customary",
        &TIMES,
        "01Jan2024 22:00:00",
        "02Jan2024 01:00:00",
    );
    add_area(
        &mut f,
        "North",
        10.0,
        [1.0, 2.0, 3.0],
        [100.0, 200.0, 300.0],
    );
    add_area(&mut f, "South", 20.0, [1.0, 2.0, 3.0], [50.0, 60.0, 70.0]);
    add_sections(&mut f, &["1000", "900"]);
    add_ponds(&mut f);
    add_lines(&mut f, ["North", "South"]);
    f
}

/// One 2D area and nothing else.
fn pure(depths: [f32; 3]) -> File {
    let mut f = empty(
        "US Customary",
        &TIMES,
        "01Jan2024 22:00:00",
        "02Jan2024 01:00:00",
    );
    add_area(&mut f, "Area", 10.0, depths, [100.0, 200.0, 300.0]);
    f
}

/// Two cross sections and nothing else, their flows over time as given.
fn river(times: &[&str], end: &str, flows: &[[f64; 2]]) -> File {
    let mut f = empty("US Customary", times, "01Jan2024 22:00:00", end);
    add_sections(&mut f, &["1000", "900"]);
    let flat = flows.iter().flatten().copied().collect();
    f.put(
        &time("Cross Sections/Flow"),
        &[times.len(), 2],
        Values::F64(flat),
    );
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
        let path = dir.join(format!("validate-{}-{count}.hdf", std::process::id()));
        std::fs::write(&path, f.bytes()).unwrap();
        path
    }))
}

fn tried(first: &File, second: &File, settings: Option<Settings>) -> Result<Comparison, String> {
    let files = written(first, second);
    let go = AtomicBool::new(false);
    let found = compare(&files.0[0], &files.0[1], settings, &go, &|_| {});
    let found = found.map_err(|refused| refused.reason);
    found.map(|c| c.expect("nobody stopped it"))
}

fn both(first: &File, second: &File) -> Comparison {
    tried(first, second, None).unwrap()
}

fn row<'a>(c: &'a Comparison, quantity: Quantity, kind: &Kind) -> &'a Row {
    let found = c.rows.iter();
    let mut found = found.filter(|r| r.quantity == quantity && r.kind == *kind);
    let row = found.next();
    assert!(
        found.next().is_none(),
        "{quantity} of {kind} is there twice"
    );
    row.unwrap_or_else(|| panic!("no row {quantity} of {kind}"))
}

fn differences(row: &Row) -> &Differences {
    match &row.numbers {
        Some(Numbers::Differences(d)) => d,
        other => panic!(
            "{} of {}: {other:?}, {:?}, {:?}",
            row.quantity, row.kind, row.reason, row.detail
        ),
    }
}

fn flooded(c: &Comparison, area: &str) -> Flooded {
    match &row(c, Quantity::FloodedCells, &cells(area)).numbers {
        Some(Numbers::Flooded(f)) => f.clone(),
        other => panic!("{other:?}"),
    }
}

fn word(c: &Comparison, quantity: Quantity, kind: &Kind) -> Option<Word> {
    row(c, quantity, kind).word
}

/// Place, time and the values of a row's largest difference.
fn largest(row: &Row) -> (Place, Option<String>, [f64; 2]) {
    let l = differences(row).largest.as_ref().unwrap();
    // Of the highest velocities only the sizes are compared.
    let by_size = row.quantity == HighestVelocity;
    let [a, b] = l.values.map(|v| if by_size { v.abs() } else { v });
    assert_eq!(l.difference, b - a, "second minus first");
    (l.place.clone(), l.times[1].map(|t| t.to_string()), l.values)
}

fn reason(row: &Row) -> &str {
    row.reason.as_deref().unwrap_or("")
}

/// Rows whose word isn't *Identical*. Volume errors have none, so they aren't among them.
fn not_identical(c: &Comparison) -> Vec<(Quantity, Kind)> {
    let rows = c.rows.iter();
    let rows = rows.filter(|r| r.word.is_some_and(|w| w != Identical));
    rows.map(|r| (r.quantity, r.kind.clone())).collect()
}

// 2.1: rows

#[test]
fn each_row_finds_exactly_its_own_change_in_the_order_of_the_table() {
    let (a, mut b) = (mixed(), mixed());
    let end = Some("2024-01-02 01:00:00".to_owned());
    let at = |t: usize| {
        Some(
            [
                "2024-01-01 22:00:00",
                "2024-01-01 23:00:00",
                "2024-01-02 00:00:00",
            ][t]
                .to_owned(),
        )
    };
    // Cell 0 of North and cell 1 of South end at 0.05 ft, so they are wet in the first only.
    for (name, cell, to) in [("North", 0, 10.046875), ("South", 1, 20.046875)] {
        b.set(&high(&area(name, HIGHEST_LEVEL)), [0, cell], to);
    }
    b.set(&time(&area("North", LEVEL)), [1, 2], 13.75);
    b.set(&time(&area("South", LEVEL)), [2, 0], 21.0);
    b.set(&high(&area("North", HIGHEST_SPEED)), [0, 2], 2.0);
    b.set(&high(&area("South", HIGHEST_SPEED)), [0, 3], 1.5);
    b.set(&time(&area("North", SPEED)), [2, 1], -1.75);
    b.set(&time(&area("South", SPEED)), [0, 0], 1.5);
    b.set(&high("Cross Sections/Maximum Water Surface"), [0, 1], 44.0);
    b.set(&time("Cross Sections/Water Surface"), [1, 0], 50.5);
    b.set(
        &high("Cross Sections/Maximum Channel Velocity"),
        [0, 0],
        7.0,
    );
    b.set(&time("Cross Sections/Velocity Channel"), [2, 1], 5.0);
    b.set(&high("Cross Sections/Maximum Flow"), [0, 1], 2110.0);
    b.set(&high("Cross Sections/Maximum Flow"), [2, 0], 0.0);
    b.set(&time("Cross Sections/Flow"), [0, 0], 900.0);
    b.set(&high("Storage Areas/Maximum Water Surface"), [0, 0], 33.0);
    b.set(&time("Storage Areas/Water Surface"), [2, 1], 36.0);
    b.set(&time("Reference Lines/Flow"), [1, 0], 400.0);
    b.set(&time("Reference Lines/Flow"), [2, 1], -500.0);
    b.set(
        &time(&area("South", "Boundary Conditions/Inflow")),
        [2, 1],
        -3000.0,
    );
    volume(&mut b, "", [-3.5, 0.25]);
    volume(&mut b, "/Volume Accounting 2D/South", [0.75, 0.5]);

    let c = both(&a, &b);
    let (xs, sa, rl, bl) = (
        Kind::CrossSections,
        Kind::StorageAreas,
        Kind::ReferenceLines,
        Kind::BoundaryLines,
    );
    let upper = named(&["White", "Upper", "1000"]);
    let lower = named(&["White", "Upper", "900"]);
    let n = Place::Number;
    let (pond, lake) = (named(&["Pond"]), named(&["Lake"]));
    let bridge = named(&["North", "Bridge"]);
    let inflow = named(&["South", "Inflow"]);
    type Expected = (Quantity, Kind, u64, (Place, Option<String>, [f64; 2]));
    let expected: Vec<Expected> = vec![
        (
            HighestWaterSurface,
            cells("North"),
            1,
            (n(0), end.clone(), [11.75, 10.046875]),
        ),
        (
            HighestWaterSurface,
            cells("South"),
            1,
            (n(1), end.clone(), [22.75, 20.046875]),
        ),
        (
            HighestWaterSurface,
            xs.clone(),
            1,
            (lower.clone(), end.clone(), [43.5, 44.0]),
        ),
        (
            HighestWaterSurface,
            sa.clone(),
            1,
            (pond, end.clone(), [33.5, 33.0]),
        ),
        (
            WaterSurface,
            cells("North"),
            1,
            (n(2), at(1), [13.25, 13.75]),
        ),
        (WaterSurface, cells("South"), 1, (n(0), at(2), [21.5, 21.0])),
        (
            WaterSurface,
            xs.clone(),
            1,
            (upper.clone(), at(1), [51.0, 50.5]),
        ),
        (WaterSurface, sa, 1, (lake, at(2), [35.0, 36.0])),
        (
            HighestVelocity,
            faces("North"),
            1,
            (n(2), end.clone(), [-1.625, 2.0]),
        ),
        (
            HighestVelocity,
            faces("South"),
            1,
            (n(3), end.clone(), [0.875, 1.5]),
        ),
        (
            HighestVelocity,
            xs.clone(),
            1,
            (upper.clone(), at(2), [6.5, 7.0]),
        ),
        (Velocity, faces("North"), 1, (n(1), at(2), [1.75, -1.75])),
        (Velocity, faces("South"), 1, (n(0), at(0), [1.0, 1.5])),
        (Velocity, xs.clone(), 1, (lower.clone(), at(2), [6.0, 5.0])),
        (
            Quantity::FloodedCells,
            cells("North"),
            1,
            (n(0), None, [0.0; 2]),
        ),
        (
            Quantity::FloodedCells,
            cells("South"),
            1,
            (n(0), None, [0.0; 2]),
        ),
        (HighestFlow, xs.clone(), 1, (lower, end, [2010.0, 2110.0])),
        (
            HighestFlow,
            rl.clone(),
            1,
            (bridge.clone(), at(1), [300.0, 400.0]),
        ),
        (
            HighestFlow,
            bl.clone(),
            1,
            (inflow.clone(), at(2), [-2400.0, -3000.0]),
        ),
        (
            HighestFlowTime,
            xs.clone(),
            1,
            (upper.clone(), at(0), [7200.0, 0.0]),
        ),
        // Inside: only one mapping output interval later. The first test of 2.6 has one outside.
        (HighestFlowTime, rl.clone(), 0, (n(0), None, [0.0; 2])),
        (
            HighestFlowTime,
            bl.clone(),
            0,
            (inflow.clone(), at(2), [3600.0, 7200.0]),
        ),
        (Flow, xs, 1, (upper, at(0), [1000.0, 900.0])),
        (Flow, rl, 2, (bridge, at(1), [300.0, 400.0])),
        (Flow, bl, 1, (inflow, at(2), [-1600.0, -3000.0])),
        (VolumeError, Kind::WholeModel, 0, (n(0), None, [0.0; 2])),
        (
            VolumeError,
            Kind::Area("North".into()),
            0,
            (n(0), None, [0.0; 2]),
        ),
        (
            VolumeError,
            Kind::Area("South".into()),
            0,
            (n(0), None, [0.0; 2]),
        ),
    ];
    let order: Vec<_> = c
        .rows
        .iter()
        .map(|r| (r.quantity, r.kind.clone()))
        .collect();
    let wanted: Vec<_> = expected.iter().map(|e| (e.0, e.1.clone())).collect();
    assert_eq!(order, wanted, "the order of the table");
    for (quantity, kind, outside, most) in expected {
        let row = row(&c, quantity, &kind);
        let what = format!("{quantity} of {kind}");
        match &row.numbers {
            Some(Numbers::Differences(d)) => {
                assert_eq!(d.outside, outside, "{what}");
                if (quantity, &kind) != (HighestFlowTime, &Kind::ReferenceLines) {
                    assert_eq!(d.values, d.equal + outside.max(1), "{what}");
                    assert_eq!(largest(row), most, "{what}");
                } else {
                    // Weir now has its highest an hour later too: -600 at 23:00 is still the most.
                    assert_eq!(
                        (d.values, d.equal, row.word),
                        (2, 2, Some(Identical)),
                        "{what}"
                    );
                }
            }
            Some(Numbers::Flooded(f)) => {
                let (only, more) = match kind {
                    Kind::Cells(name) if name == "North" => (100.0, 500.0),
                    _ => (60.0, 120.0),
                };
                let of = |number, area| Cells { number, area };
                assert_eq!(
                    (f.in_both, f.in_one[0]),
                    (of(2, more), of(1, only)),
                    "{what}"
                );
                assert_eq!((f.in_one[1], f.within), (of(0, 0.0), 0), "{what}");
            }
            Some(Numbers::Volume(v)) => {
                let says = |error, percent| Volume {
                    error: Some(error),
                    unit: "Acre Feet".into(),
                    percent: Some(percent),
                };
                let of = match kind {
                    Kind::WholeModel => [says(-2.5, 0.125), says(-3.5, 0.25)],
                    Kind::Area(name) if name == "South" => [says(0.5, 0.25), says(0.75, 0.5)],
                    _ => [says(0.5, 0.25), says(0.5, 0.25)],
                };
                assert_eq!((v, row.word), (&of, None), "{what}");
            }
            None => panic!("{what}: {:?}", row.reason),
        }
    }
}

#[test]
fn a_series_missing_in_one_file_is_named_and_every_other_row_stays() {
    let same = both(&mixed(), &mixed());
    assert!(
        not_identical(&same).is_empty(),
        "{:?}",
        not_identical(&same)
    );
    let xs = |name: &str| format!("Cross Sections/{name}");
    let (n, s) = (cells("North"), faces("North"));
    let fall = |rows: &[(Quantity, &Kind)]| -> Vec<_> {
        rows.iter().map(|(q, k)| (*q, (*k).clone())).collect()
    };
    let (sections, ponds) = (Kind::CrossSections, Kind::StorageAreas);
    let (lines, bounds) = (Kind::ReferenceLines, Kind::BoundaryLines);
    let cases = [
        // What a cell's depth decides goes with its water surface.
        (
            high(&area("North", HIGHEST_LEVEL)),
            fall(&[
                (HighestWaterSurface, &n),
                (HighestVelocity, &s),
                (Quantity::FloodedCells, &n),
            ]),
        ),
        (
            time(&area("North", LEVEL)),
            fall(&[(WaterSurface, &n), (Velocity, &s)]),
        ),
        (
            high(&area("North", HIGHEST_SPEED)),
            fall(&[(HighestVelocity, &s)]),
        ),
        (time(&area("North", SPEED)), fall(&[(Velocity, &s)])),
        (
            high(&xs(HIGHEST_LEVEL)),
            fall(&[(HighestWaterSurface, &sections)]),
        ),
        (time(&xs(LEVEL)), fall(&[(WaterSurface, &sections)])),
        (
            high(&xs("Maximum Channel Velocity")),
            fall(&[(HighestVelocity, &sections)]),
        ),
        (
            time(&xs("Velocity Channel")),
            fall(&[(Velocity, &sections)]),
        ),
        (
            high(&xs("Maximum Flow")),
            fall(&[(HighestFlow, &sections), (HighestFlowTime, &sections)]),
        ),
        (time(&xs("Flow")), fall(&[(Flow, &sections)])),
        (
            high("Storage Areas/Maximum Water Surface"),
            fall(&[(HighestWaterSurface, &ponds)]),
        ),
        (
            time("Storage Areas/Water Surface"),
            fall(&[(WaterSurface, &ponds)]),
        ),
        (
            time("Reference Lines/Flow"),
            fall(&[
                (HighestFlow, &lines),
                (HighestFlowTime, &lines),
                (Flow, &lines),
            ]),
        ),
    ];
    for (path, rows) in cases {
        let mut less = mixed();
        less.remove(&path);
        let series = path.rsplit('/').next().unwrap();
        for (file, which) in ["first result", "second result"].into_iter().enumerate() {
            let c = match file {
                0 => both(&less, &mixed()),
                _ => both(&mixed(), &less),
            };
            assert_eq!(not_identical(&c), rows, "{path}");
            for (now, before) in c.rows.iter().zip(&same.rows) {
                if !rows.contains(&(now.quantity, now.kind.clone())) {
                    assert_eq!(now, before, "without {path}");
                    continue;
                }
                assert_eq!((now.word, &now.numbers), (Some(NotCompared), &None));
                let lack = &now.lacks[0];
                assert_eq!((lack.file, lack.what.as_str()), (file, series));
                assert_eq!(lack.why, Why::Unknown);
                let why = reason(now);
                assert!(why.contains(which) && why.contains(series), "{why}");
                assert!(why.contains("unknown"), "{why}");
            }
        }
    }
    // Both boundary lines, and the volume errors.
    let mut less = mixed();
    for name in ["North", "South"] {
        let path = time(&area(name, "Boundary Conditions/Inflow"));
        less.remove(&path);
    }
    let c = both(&mixed(), &less);
    let gone = [HighestFlow, HighestFlowTime, Flow].map(|q| (q, bounds.clone()));
    assert_eq!(not_identical(&c), gone);
    assert!(reason(row(&c, Flow, &bounds)).contains("second result"));
    let mut less = mixed();
    less.attributes
        .retain(|k, _| !k.0.ends_with("Volume Accounting"));
    let c = both(&less, &mixed());
    let whole = row(&c, VolumeError, &Kind::WholeModel);
    assert_eq!((&whole.numbers, whole.word), (&None, None));
    assert!(reason(whole).contains("first result"), "{whole:?}");
    let part = row(&c, VolumeError, &Kind::Area("North".into()));
    assert!(part.numbers.is_some());
}

#[test]
fn a_series_that_neither_file_has_is_named_for_both() {
    let mut less = mixed();
    less.remove(&time("Cross Sections/Velocity Channel"));
    let c = both(&less, &less);
    let row = row(&c, Velocity, &Kind::CrossSections);
    let files: Vec<_> = row.lacks.iter().map(|l| l.file).collect();
    assert_eq!((row.word, files), (Some(NotCompared), vec![0, 1]));
}

#[test]
fn a_damaged_series_is_not_an_absent_one() {
    let mut bad = mixed();
    let path = time("Cross Sections/Flow");
    bad.put(&path, &[4, 2], Values::Text(texts(&["x"; 8])));
    let c = both(&mixed(), &bad);
    let flow = row(&c, Flow, &Kind::CrossSections);
    assert_eq!((flow.word, flow.lacks.len()), (Some(NotCompared), 0));
    assert!(reason(flow).contains("second result"), "{}", reason(flow));
    // Three columns for two sections: nobody can say which is which.
    bad.put(&path, &[4, 3], Values::F32(vec![1.0; 12]));
    let c = both(&mixed(), &bad);
    let flow = row(&c, Flow, &Kind::CrossSections);
    assert!(
        reason(flow).contains('3') && reason(flow).contains('2'),
        "{}",
        reason(flow)
    );
    // Three times for four stamps.
    bad.put(&path, &[3, 2], Values::F32(vec![1.0; 6]));
    let c = both(&mixed(), &bad);
    assert_eq!(word(&c, Flow, &Kind::CrossSections), Some(NotCompared));
}

#[test]
fn a_damaged_list_of_places_is_not_an_empty_one() {
    let mut bad = mixed();
    let path = "Geometry/Storage Areas/Attributes";
    bad.put(path, &[2], Values::F32(vec![1.0; 2]));
    let c = both(&mixed(), &bad);
    assert!(c.not_in_model.is_empty());
    let row = row(&c, WaterSurface, &Kind::StorageAreas);
    assert_eq!((row.word, row.lacks.len()), (Some(NotCompared), 0));
    assert!(reason(row).contains("second result"), "{}", reason(row));
}

#[test]
fn a_difference_at_the_cross_sections_is_not_hidden_by_equal_cells() {
    let (a, mut b) = (mixed(), mixed());
    b.set(&high("Cross Sections/Maximum Water Surface"), [0, 0], 54.5);
    b.set(&time("Cross Sections/Water Surface"), [3, 0], 54.0);
    let c = both(&a, &b);
    let xs = Kind::CrossSections;
    let changed = [(HighestWaterSurface, xs.clone()), (WaterSurface, xs)];
    assert_eq!(not_identical(&c), changed);
}

#[test]
fn a_model_without_cross_sections_says_so_once() {
    let c = both(&pure([1.0; 3]), &pure([1.0; 3]));
    let absent = [
        "cross sections",
        "storage areas",
        "reference lines",
        "boundary lines",
    ];
    assert_eq!(c.not_in_model, absent);
    assert!(
        c.rows
            .iter()
            .all(|r| r.lacks.is_empty() && r.kind != Kind::CrossSections)
    );
    // HEC-RAS 5 writes results for two cross sections that a 2D model doesn't have.
    let mut old = pure([1.0; 3]);
    let path = high("Cross Sections/Maximum Water Surface");
    old.put(&path, &[2, 2], Values::F32(vec![1.5, 1.25, 0.0, 0.0]));
    let version = |text: &str| Values::Text(texts(&[text]));
    old.say("", "File Version", &[], version("HEC-RAS 5.0.7 March 2019"));
    assert_eq!(both(&old, &pure([1.0; 3])).not_in_model, absent);
    // Another version doesn't, so there they are some that the geometry doesn't name.
    old.say(
        "",
        "File Version",
        &[],
        version("HEC-RAS 6.5 February 2024"),
    );
    let c = both(&old, &pure([1.0; 3]));
    assert_eq!(c.not_in_model, absent[1..]);
    let row = row(&c, HighestWaterSurface, &Kind::CrossSections);
    assert!(reason(row).contains("doesn't name them"), "{}", reason(row));
    let c = both(&river(&TIMES, "02Jan2024 01:00:00", &[[1.0; 2]; 4]), &{
        river(&TIMES, "02Jan2024 01:00:00", &[[1.0; 2]; 4])
    });
    assert_eq!(c.not_in_model[0], "2D areas");
}

#[test]
fn what_cannot_be_compared_yet_is_listed() {
    let mut f = mixed();
    assert!(both(&f, &f).not_built.is_empty());
    let one = || Values::F32(vec![0.0; 4]);
    f.put(
        &time("Lateral Structures/White Upper 950/Flow"),
        &[4, 1],
        one(),
    );
    f.put(&time("SA 2D Area Conn/Dam/Flow"), &[4, 1], one());
    f.put(
        &time(&area("South", "Cell Velocity - Velocity X")),
        &[4, 1],
        one(),
    );
    let c = both(&mixed(), &f);
    let expected = [
        "flow over lateral structures",
        "flow through connections of 2D areas",
        "velocities in cells",
    ];
    assert_eq!(c.not_built, expected);
}

// 2.2: place by place

#[test]
fn a_difference_is_found_at_the_cell_it_moved_to() {
    let a = mixed();
    for cell in 0..3 {
        let mut b = mixed();
        let path = time(&area("South", LEVEL));
        b.set(&path, [2, cell], 24.5);
        let c = both(&a, &b);
        let row = row(&c, WaterSurface, &cells("South"));
        assert_eq!(largest(row).0, Place::Number(cell));
        assert_eq!(not_identical(&c), [(WaterSurface, cells("South"))]);
    }
}

#[test]
fn exchanged_places_are_found_though_the_sorted_values_are_equal() {
    let (a, mut b) = (mixed(), mixed());
    let path = high(&area("North", HIGHEST_LEVEL));
    b.set(&path, [0, 0], 12.75);
    b.set(&path, [0, 1], 11.75);
    let path = high("Cross Sections/Maximum Flow");
    b.set(&path, [0, 0], 2010.0);
    b.set(&path, [0, 1], 1010.0);
    let names = Values::Text(texts(&["Weir|South", "Bridge|North"]));
    b.put(&time("Reference Lines/Name"), &[2], names);
    let c = both(&a, &b);
    for (quantity, kind) in [
        (HighestWaterSurface, cells("North")),
        (HighestFlow, Kind::CrossSections),
        (HighestFlow, Kind::ReferenceLines),
        (Flow, Kind::ReferenceLines),
    ] {
        let row = row(&c, quantity, &kind);
        assert_eq!(row.word, Some(Differs), "{quantity} of {kind}");
        assert_eq!(differences(row).equal, u64::from(kind == cells("North")));
    }
}

#[test]
fn the_same_places_in_another_order_are_identical() {
    let mut b = mixed();
    add_sections(&mut b, &["900", "1000"]);
    let paths: Vec<_> = b.tables.keys().cloned().collect();
    for path in paths {
        if path.contains("Output/Cross Sections/")
            || path.contains("Series/Cross Sections/")
            || path.ends_with("Reference Lines/Flow")
        {
            let Values::F32(v) = &mut b.table(&path).values else {
                panic!("{path}")
            };
            v.as_chunks_mut::<2>()
                .0
                .iter_mut()
                .for_each(|pair| pair.swap(0, 1));
        }
    }
    let names = Values::Text(texts(&["Weir|South", "Bridge|North"]));
    b.put(&time("Reference Lines/Name"), &[2], names);
    // The two columns of a boundary line are known by their names.
    let path = time(&area("North", "Boundary Conditions/Inflow"));
    b.say(
        &path,
        "Columns",
        &[2],
        Values::Text(texts(&["Flow", "Stage"])),
    );
    let Values::F32(v) = &mut b.table(&path).values else {
        panic!()
    };
    v.as_chunks_mut::<2>()
        .0
        .iter_mut()
        .for_each(|pair| pair.swap(0, 1));
    let c = both(&mixed(), &b);
    assert!(not_identical(&c).is_empty(), "{:?}", not_identical(&c));
}

fn on(times: &[&str; 4], start: &str, end: &str) -> File {
    let mut f = mixed();
    f.put(&time(STAMPS), &[4], Values::Text(texts(times)));
    let mut plan = |name: &str, text: &str| f.say(PLAN, name, &[], Values::Text(texts(&[text])));
    plan("Simulation Start Time", start);
    plan("Simulation End Time", end);
    f
}

#[test]
fn runs_of_the_same_length_on_other_dates_share_no_time() {
    let later = on(
        &[
            "05JAN2024 22:00:00:000",
            "05JAN2024 23:00:00:000",
            "05JAN2024 24:00:00:000",
            "06JAN2024 01:00:00:000",
        ],
        "05Jan2024 22:00:00",
        "06Jan2024 01:00:00",
    );
    let c = both(&mixed(), &later);
    for r in c.rows.iter().filter(|r| r.quantity != VolumeError) {
        assert_eq!(r.word, Some(NotCompared), "{} of {}", r.quantity, r.kind);
        assert!(r.reason.is_some());
    }
    let flow = row(&c, Flow, &Kind::CrossSections);
    assert_eq!(flow.left_out.times, [4, 4]);
    assert!(reason(flow).contains("no time"), "{}", reason(flow));
    let volume = row(&c, VolumeError, &Kind::WholeModel);
    assert_eq!(volume.numbers, None);
    let shown = c.windows.map(|w| w.unwrap().start.to_string());
    assert_eq!(shown, ["2024-01-01 22:00:00", "2024-01-05 22:00:00"]);
    let why = reason(volume);
    assert!(shown.iter().all(|w| why.contains(w)), "{why}");
}

#[test]
fn a_time_that_is_a_millisecond_off_is_another_time() {
    let mut times = TIMES;
    times[1] = "01JAN2024 23:00:00:001";
    let b = on(&times, "01Jan2024 22:00:00", "02Jan2024 01:00:00");
    let c = both(&mixed(), &b);
    let flow = row(&c, Flow, &Kind::CrossSections);
    assert_eq!(flow.left_out.times, [1, 1]);
    assert_eq!(
        (differences(flow).values, flow.word),
        (6, Some(WithinTolerance))
    );
    let only = c.times_left_out.map(|t| t[0].to_string());
    assert_eq!(only, ["2024-01-01 23:00:00", "2024-01-01 23:00:00.001"]);
}

#[test]
fn midnight_is_the_same_at_24_and_at_0() {
    let mut times = TIMES;
    times[2] = "02JAN2024 00:00:00:000";
    let b = on(&times, "01Jan2024 22:00:00", "02Jan2024 01:00:00");
    assert!(not_identical(&both(&mixed(), &b)).is_empty());
    let a = on(&TIMES, "31Dec2023 24:00:00", "02Jan2024 01:00:00");
    let b = on(&TIMES, "01Jan2024 00:00:00", "02Jan2024 01:00:00");
    assert!(not_identical(&both(&a, &b)).is_empty());
}

/// The same run, of which one file holds only every second time.
fn thinned() -> [File; 2] {
    let end = "02Jan2024 01:00:00";
    let flows = [[1000.0, 5.0], [9000.0, 5.0], [3000.0, 5.0], [4000.0, 5.0]];
    let all = river(&TIMES, end, &flows);
    let mut half = river(&[TIMES[0], TIMES[2]], end, &[flows[0], flows[2]]);
    for name in [LEVEL, "Velocity Channel"] {
        let path = time(&format!("Cross Sections/{name}"));
        let mut full = all.clone();
        let Values::F32(v) = &full.table(&path).values else {
            panic!()
        };
        let less = [&v[0..2], &v[4..6]].concat();
        half.put(&path, &[2, 2], Values::F32(less));
    }
    [all, half]
}

#[test]
fn a_file_with_every_second_time_is_compared_at_those() {
    let [all, half] = thinned();
    let c = both(&all, &half);
    for quantity in [WaterSurface, Velocity, Flow] {
        let row = row(&c, quantity, &Kind::CrossSections);
        let d = differences(row);
        assert_eq!((d.values, d.equal, d.places), (4, 4, 2), "{quantity}");
        assert_eq!(row.left_out.times, [2, 0]);
        // Everything compared is equal, but not everything was compared.
        assert_eq!(row.word, Some(WithinTolerance));
    }
    // The run didn't end early: its next time would be after the planned end.
    assert_eq!(c.windows[0], c.windows[1]);
    let highest = row(&c, HighestFlow, &Kind::CrossSections);
    assert_eq!(highest.word, Some(Identical));
}

#[test]
fn cells_and_lines_of_two_areas_are_not_mixed_up() {
    let (a, mut b) = (mixed(), mixed());
    b.set(&time(&area("South", LEVEL)), [0, 1], 22.5);
    let path = time(&area("North", "Boundary Conditions/Inflow"));
    b.set(&path, [0, 1], 500.0);
    let c = both(&a, &b);
    let bounds = Kind::BoundaryLines;
    assert_eq!(
        not_identical(&c),
        [(WaterSurface, cells("South")), (Flow, bounds.clone())]
    );
    let flow = largest(row(&c, Flow, &bounds));
    assert_eq!(
        (flow.0, flow.2),
        (named(&["North", "Inflow"]), [400.0, 500.0])
    );
}

#[test]
fn highest_values_of_two_windows_are_not_compared() {
    let a = mixed();
    let mut ended = mixed();
    // It was to end an hour after its last time.
    let end = Values::Text(texts(&["02Jan2024 02:00:00"]));
    ended.say(PLAN, "Simulation End Time", &[], end);
    let mut longer = mixed();
    longer.say(
        PLAN,
        "Simulation End Time",
        &[],
        Values::Text(texts(&["02Jan2024 01:30:00"])),
    );
    let earlier = on(&TIMES, "01Jan2024 21:00:00", "02Jan2024 01:00:00");
    for (b, end, early) in [
        (&longer, "2024-01-02 01:30:00", false),
        (&earlier, "2024-01-02 01:00:00", false),
    ] {
        for c in [both(&a, b), both(b, &a)] {
            for r in &c.rows {
                let over_time = [WaterSurface, Velocity, Flow].contains(&r.quantity);
                if over_time {
                    assert_eq!(r.word, Some(Identical), "{} of {}", r.quantity, r.kind);
                    continue;
                }
                assert_eq!(r.numbers, None, "{} of {}", r.quantity, r.kind);
                let why = reason(r);
                assert!(
                    why.contains(end) && why.contains("2024-01-01 22:00:00"),
                    "{why}"
                );
            }
        }
        let w = both(&a, b).windows[1].unwrap();
        assert_eq!((w.end.to_string().as_str(), w.ended_early), (end, early));
    }
    // A run that ended early covers only what it wrote, here as long as the other one.
    let c = both(&a, &ended);
    let w = c.windows[1].unwrap();
    assert_eq!((w.end, w.ended_early), (c.windows[0].unwrap().end, true));
    assert_eq!(word(&c, HighestFlow, &Kind::CrossSections), Some(Identical));
    // Half an hour before the planned end nothing is missing yet, unless the file says it failed.
    for (says, early) in [
        ("Unsteady Finished Successfully", false),
        ("Unsteady Went Unstable", true),
    ] {
        let says = Values::Text(texts(&[says]));
        longer.say("Results/Unsteady/Summary", "Solution", &[], says);
        assert_eq!(both(&a, &longer).windows[1].unwrap().ended_early, early);
    }
}

#[test]
fn a_run_that_ended_early_is_compared_up_to_there() {
    let end = "02Jan2024 01:00:00";
    let whole = river(&TIMES, end, &[[1000.0, 5.0]; 4]);
    let short = river(&TIMES[..2], end, &[[1000.0, 5.0]; 2]);
    let c = both(&whole, &short);
    let ended = c.windows[1].unwrap();
    assert_eq!(
        (ended.end.to_string().as_str(), ended.ended_early),
        ("2024-01-01 23:00:00", true)
    );
    let xs = Kind::CrossSections;
    for quantity in [
        HighestWaterSurface,
        HighestVelocity,
        HighestFlow,
        HighestFlowTime,
    ] {
        assert_eq!(word(&c, quantity, &xs), Some(NotCompared), "{quantity}");
        assert!(reason(row(&c, quantity, &xs)).contains("2024-01-01 23:00:00"));
    }
    let flow = row(&c, Flow, &xs);
    assert_eq!(
        (flow.word, flow.left_out.times),
        (Some(WithinTolerance), [2, 0])
    );
    // The same, but HEC-RAS made room for all times and says how many it wrote.
    let mut room = river(&TIMES, end, &[[1000.0, 5.0]; 4]);
    room.put(&time("Time"), &[4], Values::F64(vec![0.0; 4]));
    room.say(
        &time("Time"),
        "Number of actual Time Steps",
        &[1],
        Values::I32(vec![2]),
    );
    let c = both(&whole, &room);
    assert_eq!(c.windows[1], Some(ended));
    assert_eq!(row(&c, Flow, &xs).left_out.times, [2, 0]);
    // A result that ends after its first time isn't Identical.
    let one = river(&TIMES[..1], end, &[[1000.0, 5.0]]);
    let c = both(&whole, &one);
    assert!(c.windows[1].unwrap().ended_early);
    let flow = row(&c, Flow, &xs);
    assert_eq!(
        (differences(flow).equal, flow.word),
        (2, Some(WithinTolerance))
    );
    assert!(c.rows.iter().all(|r| r.word != Some(Identical)));
}

#[test]
fn places_that_only_one_file_has_are_counted_and_shown() {
    let a = mixed();
    let mut b = mixed();
    add_sections(&mut b, &["1000", "850"]);
    let c = both(&a, &b);
    let xs = Kind::CrossSections;
    let flow = row(&c, Flow, &xs);
    let d = differences(flow);
    assert_eq!((d.values, d.places, d.equal), (4, 1, 4));
    let gone = named(&["White", "Upper", "900"]);
    let new = named(&["White", "Upper", "850"]);
    assert_eq!(flow.left_out.places, [vec![gone], vec![new]]);
    assert_eq!(flow.word, Some(WithinTolerance));

    let mut b = empty(
        "US Customary",
        &TIMES,
        "01Jan2024 22:00:00",
        "02Jan2024 01:00:00",
    );
    add_area(&mut b, "South", 20.0, [1.0, 2.0, 3.0], [50.0, 60.0, 70.0]);
    add_area(&mut b, "West", 20.0, [1.0, 2.0, 3.0], [50.0, 60.0, 70.0]);
    let c = both(&a, &b);
    assert_eq!(word(&c, WaterSurface, &cells("South")), Some(Identical));
    for (name, file, other) in [("North", 0, 1), ("West", 1, 0)] {
        for kind in [cells(name), faces(name), Kind::Area(name.into())] {
            let rows: Vec<_> = c.rows.iter().filter(|r| r.kind == kind).collect();
            assert!(!rows.is_empty());
            for r in rows {
                assert_eq!(r.numbers, None);
                assert_eq!(r.left_out.places[file], [named(&[name])]);
                assert_eq!((r.lacks[0].file, r.lacks[0].why), (other, Why::NotInModel));
                assert!(reason(r).contains(name), "{}", reason(r));
            }
        }
    }
    let xs = row(&c, Flow, &Kind::CrossSections);
    assert_eq!(
        (xs.word, xs.left_out.places[0].len()),
        (Some(NotCompared), 2)
    );
    assert!(reason(xs).contains("not in this model"), "{}", reason(xs));
}

#[test]
fn a_boundary_line_that_only_one_model_has_is_left_out() {
    let mut b = mixed();
    let columns = vec![("Name", texts(&["Inflow"])), ("SA-2D", texts(&["North"]))];
    let path = "Geometry/Boundary Condition Lines/Attributes";
    b.put(path, &[1], Values::Columns(columns));
    let path = time(&area("South", "Boundary Conditions/Inflow"));
    b.remove(&path);
    b.remove(&format!("{path} - Flow per Face"));
    let c = both(&mixed(), &b);
    for quantity in [HighestFlow, HighestFlowTime, Flow] {
        let row = row(&c, quantity, &Kind::BoundaryLines);
        assert_eq!(
            row.left_out.places,
            [vec![named(&["South", "Inflow"])], vec![]]
        );
        assert_eq!(
            (differences(row).places, row.word),
            (1, Some(WithinTolerance))
        );
        assert!(row.lacks.is_empty());
    }
}

#[test]
fn a_line_without_numbers_in_one_result_only_differs() {
    let mut no_table = mixed();
    let path = time(&area("South", "Boundary Conditions/Inflow"));
    no_table.remove(&path);
    // The second result names only one of the two reference lines of its model.
    let mut no_name = mixed();
    let names = Values::Text(texts(&["Bridge|North"]));
    no_name.put(&time("Reference Lines/Name"), &[1], names);
    let flows = Values::F32(vec![100.0, 300.0, 200.0, 100.0]);
    no_name.put(&time("Reference Lines/Flow"), &[4, 1], flows);
    for (less, kind, line) in [
        (no_table, Kind::BoundaryLines, "South Inflow"),
        (no_name, Kind::ReferenceLines, "South Weir"),
    ] {
        for file in [0, 1] {
            let c = match file {
                0 => both(&less, &mixed()),
                _ => both(&mixed(), &less),
            };
            for (quantity, values) in [(HighestFlow, 1), (HighestFlowTime, 1), (Flow, 4)] {
                let row = row(&c, quantity, &kind);
                let d = differences(row);
                let mut missing = [0; 2];
                missing[file] = values;
                assert_eq!((d.values, d.places, d.missing), (values, 1, missing));
                assert_eq!(row.word, Some(Differs), "{quantity}");
                assert_eq!(row.left_out.places, [vec![], vec![]]);
                let lacks: Vec<_> = row.lacks.iter().map(|l| (l.file, l.why)).collect();
                assert_eq!(lacks, [(file, Why::Unknown)]);
                assert!(row.lacks[0].what.contains(line), "{}", row.lacks[0].what);
                assert!(reason(row).contains(line), "{}", reason(row));
            }
        }
    }
    // Everything else stays: a section without a number in one file differs as well.
    let mut b = mixed();
    (0..4).for_each(|t| b.set(&time("Cross Sections/Flow"), [t, 1], f64::NAN));
    let c = both(&mixed(), &b);
    let flow = row(&c, Flow, &Kind::CrossSections);
    assert_eq!(
        (differences(flow).missing, flow.word),
        ([0, 4], Some(Differs))
    );
    assert!(
        reason(flow).contains("White, Upper, 900"),
        "{}",
        reason(flow)
    );
}

/// So is a place that has a column in the table, and nothing was ever written there.
#[test]
fn a_place_whose_column_was_never_written_is_named() {
    let (pond, section) = ("Lake", "White, Upper, 900");
    for (path, quantity, kind, name) in [
        (
            time("Storage Areas/Water Surface"),
            WaterSurface,
            Kind::StorageAreas,
            pond,
        ),
        (
            high("Storage Areas/Maximum Water Surface"),
            HighestWaterSurface,
            Kind::StorageAreas,
            pond,
        ),
        (
            time("Cross Sections/Flow"),
            Flow,
            Kind::CrossSections,
            section,
        ),
        (
            high("Cross Sections/Maximum Flow"),
            HighestFlow,
            Kind::CrossSections,
            section,
        ),
    ] {
        let mut less = mixed();
        let rows = less.table(&path).size[0];
        less.cut(&path, &[rows, 1], &[1]);
        for file in [0, 1] {
            let c = match file {
                0 => both(&less, &mixed()),
                _ => both(&mixed(), &less),
            };
            let row = row(&c, quantity, &kind);
            assert_eq!(row.word, Some(Differs), "{path}");
            let lacks: Vec<_> = row.lacks.iter().map(|l| (l.file, l.why)).collect();
            assert_eq!(lacks, [(file, Why::Unknown)], "{path}");
            assert!(row.lacks[0].what.ends_with(name), "{}", row.lacks[0].what);
            assert!(reason(row).contains(name), "{}", reason(row));
            assert_eq!(row.left_out.places, [vec![], vec![]]);
        }
        // In neither file: counted, and none lacks what the other has.
        let c = both(&less, &less);
        let row = row(&c, quantity, &kind);
        assert!(differences(row).missing_in_both > 0 && row.lacks.is_empty());
    }
    // Or only at some of the times.
    let mut less = mixed();
    less.set(&time("Storage Areas/Water Surface"), [2, 1], f64::NAN);
    let c = both(&mixed(), &less);
    let lake = row(&c, WaterSurface, &Kind::StorageAreas);
    assert_eq!((differences(lake).missing, lake.lacks.len()), ([0, 1], 1));
    let what = "Water surface over time: Lake, at some of the times";
    assert_eq!((lake.lacks[0].file, lake.lacks[0].what.as_str()), (1, what));
    // Cells are only counted, with the first of them.
    let mut less = mixed();
    less.cut(&time(&area("North", LEVEL)), &[4, 1], &[1, 2]);
    let c = both(&mixed(), &less);
    let row = row(&c, WaterSurface, &cells("North"));
    assert_eq!(
        (differences(row).missing, row.word),
        ([0, 8], Some(Differs))
    );
    let what = "Water surface over time: 2 of the cells of 2D area North, the first one 1";
    assert_eq!((row.lacks.len(), row.lacks[0].what.as_str()), (1, what));
    // Which cells are flooded isn't known either.
    let mut less = mixed();
    let path = high(&area("North", HIGHEST_LEVEL));
    let rows = less.table(&path).size[0];
    less.cut(&path, &[rows, 1], &[2]);
    let c = both(&less, &mixed());
    let what = "Highest water surface: 1 of the cells of 2D area North, the first one 2";
    for quantity in [HighestWaterSurface, Quantity::FloodedCells] {
        let row = self::row(&c, quantity, &cells("North"));
        assert_eq!((row.lacks.len(), row.lacks[0].what.as_str()), (1, what));
        assert_eq!((row.lacks[0].file, row.word), (0, Some(Differs)));
    }
}

/// So it is in version 5.0.7.
#[test]
fn many_lines_without_numbers_are_counted_in_one_sentence_and_each_named_beside_it() {
    let lines = ["Bridge", "Dam", "Ford", "Lock", "Weir"];
    let with = |count: usize| {
        let mut f = with_reference_lines("02Jan2024 01:00:00");
        let columns = vec![("Name", texts(&lines)), ("SA-2D", texts(&["North"; 5]))];
        let path = "Geometry/Reference Lines/Attributes";
        f.put(path, &[5], Values::Columns(columns));
        let names = lines[..count].iter().map(|line| format!("{line}|North"));
        let path = time("Reference Lines/Name");
        f.put(&path, &[count], Values::Text(names.collect()));
        let flows = Values::F32(vec![1.0; 4 * count]);
        f.put(&time("Reference Lines/Flow"), &[4, count], flows);
        f
    };
    for (count, sentences) in [(2, 3), (1, 1)] {
        let c = both(&with(5), &with(count));
        let flow = row(&c, Flow, &Kind::ReferenceLines);
        let named: Vec<_> = flow.lacks.iter().map(|l| l.what.as_str()).collect();
        assert_eq!(named.len(), 5 - count);
        for (what, line) in named.iter().zip(&lines[count..]) {
            assert!(what.ends_with(&format!("North {line}")), "{what}");
        }
        let said = reason(flow);
        assert_eq!(said.matches("unknown why").count(), sentences, "{said}");
        let four = said.contains("for 4 of the reference lines");
        assert_eq!(four, count == 1, "{said}");
    }
}

#[test]
fn boundary_lines_that_no_file_has_flows_for_are_left_out_in_both() {
    let mut less = mixed();
    let path = |name| time(&area(name, "Boundary Conditions/Inflow"));
    less.remove(&path("South"));
    let south = vec![named(&["South", "Inflow"])];
    let c = both(&less, &less);
    let flow = row(&c, Flow, &Kind::BoundaryLines);
    assert_eq!(flow.left_out.places, [south.clone(), south]);
    assert_eq!(
        (differences(flow).places, flow.word),
        (1, Some(WithinTolerance))
    );
    assert!(reason(flow).contains("South Inflow"), "{}", reason(flow));
    let lacks: Vec<_> = flow.lacks.iter().map(|l| (l.file, l.why)).collect();
    assert_eq!(lacks, [(0, Why::Unknown), (1, Why::Unknown)]);
    less.remove(&path("North"));
    let c = both(&less, &less);
    let flow = row(&c, Flow, &Kind::BoundaryLines);
    assert_eq!((&flow.numbers, flow.word), (&None, Some(NotCompared)));
    let of = |file| flow.lacks.iter().filter(move |l| l.file == file).count();
    assert_eq!((flow.lacks.len(), of(0), of(1)), (4, 2, 2));
    let both = ["North", "South"].map(|area| named(&[area, "Inflow"]));
    assert_eq!(flow.left_out.places, [both.to_vec(), both.to_vec()]);
}

/// Whatever is wrong with the list, what the results hold can't be passed over.
#[test]
fn flows_of_a_boundary_line_that_the_geometry_does_not_name_are_said() {
    let with = |flow: f32| {
        let mut f = mixed();
        for (table, columns) in [
            ("Side", ["Stage", "Flow"]),
            ("Side - Flow per Face", ["1", "2"]),
        ] {
            let path = time(&area("North", &format!("Boundary Conditions/{table}")));
            f.put(&path, &[4, 2], Values::F32([1.0, flow].repeat(4)));
            f.say(&path, "Columns", &[2], Values::Text(texts(&columns)));
        }
        f
    };
    for c in [both(&with(5.0), &with(105.0)), both(&mixed(), &with(5.0))] {
        for quantity in [HighestFlow, HighestFlowTime, Flow] {
            let row = row(&c, quantity, &Kind::BoundaryLines);
            assert_eq!((&row.numbers, row.word), (&None, Some(NotCompared)));
            assert!(reason(row).contains("North Side"), "{}", reason(row));
        }
    }
    // A slash in the name of a line makes a path of it.
    let with = |flow: f32| {
        let mut f = mixed();
        let columns = vec![
            ("Name", texts(&["Gate/Left"])),
            ("SA-2D", texts(&["North"])),
        ];
        let path = "Geometry/Boundary Condition Lines/Attributes";
        f.tables
            .retain(|path, _| !path.contains("Boundary Conditions"));
        f.attributes
            .retain(|(path, _), _| !path.contains("Boundary Conditions"));
        f.put(path, &[1], Values::Columns(columns));
        let path = time(&area("North", "Boundary Conditions/Gate/Left"));
        f.put(&path, &[4, 2], Values::F32([1.0, flow].repeat(4)));
        f.say(
            &path,
            "Columns",
            &[2],
            Values::Text(texts(&["Stage", "Flow"])),
        );
        f
    };
    let c = both(&with(5.0), &with(105.0));
    assert_eq!(differences(row(&c, Flow, &Kind::BoundaryLines)).outside, 4);
    // What HEC-RAS keeps beside the table of a line it names is no line.
    let c = both(&mixed(), &mixed());
    assert_eq!(word(&c, Flow, &Kind::BoundaryLines), Some(Identical));
}

/// Hundreds of names were compared with each other here, and nobody asked whether to stop.
#[test]
fn thousands_of_lines_without_flows_are_gone_through_once() {
    let mut f = mixed();
    let many: Vec<_> = (0..11_000).map(|i| format!("Line {i:05}")).collect();
    let areas = vec!["North".to_owned(); many.len()];
    let columns = vec![("Name", many), ("SA-2D", areas)];
    let path = "Geometry/Boundary Condition Lines/Attributes";
    f.put(path, &[11_000], Values::Columns(columns));
    f.tables
        .retain(|path, _| !path.contains("Boundary Conditions"));
    f.attributes
        .retain(|(path, _), _| !path.contains("Boundary Conditions"));
    let begun = std::time::Instant::now();
    let c = both(&f, &f);
    let flow = row(&c, Flow, &Kind::BoundaryLines);
    assert_eq!((flow.word, flow.lacks.len()), (Some(NotCompared), 22_000));
    // It is well below a second, and was minutes in a program built for tests.
    assert!(begun.elapsed().as_secs() < 20, "{:?}", begun.elapsed());
}

#[test]
fn reference_lines_without_results_are_not_taken_for_absent_ones() {
    let mut less = mixed();
    less.tables
        .retain(|path, _| !path.contains("Series/Reference Lines/"));
    let c = both(&mixed(), &less);
    assert!(c.not_in_model.is_empty());
    let flow = row(&c, Flow, &Kind::ReferenceLines);
    assert_eq!((flow.lacks[0].file, flow.lacks[0].why), (1, Why::Unknown));
}

#[test]
fn two_places_of_one_name_are_not_compared() {
    let mut twice = mixed();
    let names = Values::Columns(vec![("Name", texts(&["Pond"; 2]))]);
    twice.put("Geometry/Storage Areas/Attributes", &[2], names);
    let c = both(&mixed(), &twice);
    for quantity in [HighestWaterSurface, WaterSurface] {
        let row = row(&c, quantity, &Kind::StorageAreas);
        assert_eq!((&row.numbers, row.word), (&None, Some(NotCompared)));
        assert!(
            reason(row).contains("second result has two"),
            "{}",
            reason(row)
        );
    }
}

#[test]
fn a_list_that_names_a_place_twice_or_not_at_all_is_said() {
    let areas = |names: [&str; 2]| {
        let mut f = mixed();
        let names = Values::Columns(vec![("Name", texts(&names))]);
        f.put("Geometry/2D Flow Areas/Attributes", &[2], names);
        f
    };
    let right = areas(["South", "North"]);
    assert!(not_identical(&both(&right, &right)).is_empty());
    for (names, why) in [
        (["North"; 2], "has two 2D areas of the same name"),
        (["North", "  "], "has 2D areas without a name"),
    ] {
        let f = areas(names);
        for c in [both(&f, &f), both(&right, &f), both(&f, &right)] {
            for name in ["North", "South"] {
                for (quantity, kind) in [
                    (WaterSurface, cells(name)),
                    (Velocity, faces(name)),
                    (VolumeError, Kind::Area(name.into())),
                ] {
                    let row = row(&c, quantity, &kind);
                    assert_eq!(row.numbers, None, "{quantity} of {kind}");
                    assert!(reason(row).contains(why), "{}", reason(row));
                }
            }
            assert_eq!(word(&c, Flow, &Kind::CrossSections), Some(Identical));
        }
    }
    // The results name each reference line once, and the geometry one of them twice.
    for (names, why) in [
        (
            ["Bridge", "Bridge", "Weir"],
            "two reference lines of the same",
        ),
        (["Bridge", "", "Weir"], "reference lines without a name"),
    ] {
        let mut f = mixed();
        let columns = vec![
            ("Name", texts(&names)),
            ("SA-2D", texts(&["North", "North", "South"])),
        ];
        let path = "Geometry/Reference Lines/Attributes";
        f.put(path, &[3], Values::Columns(columns));
        for c in [both(&f, &f), both(&mixed(), &f)] {
            let flow = row(&c, Flow, &Kind::ReferenceLines);
            assert_eq!((&flow.numbers, flow.word), (&None, Some(NotCompared)));
            assert!(reason(flow).contains(why), "{}", reason(flow));
        }
    }
}

/// Version 6.3.1 names the unit only for the whole model.
#[test]
fn the_volume_error_of_an_area_has_a_unit() {
    let mut old = mixed();
    let path = format!("{VOLUME}/Volume Accounting 2D/North");
    let about = old.attributes.len();
    old.attributes
        .retain(|k, _| k.0 != path || k.1 != "Vol Accounting in");
    assert_eq!(old.attributes.len(), about - 1);
    let c = both(&old, &mixed());
    let row = row(&c, VolumeError, &Kind::Area("North".into()));
    let Some(Numbers::Volume([a, b])) = &row.numbers else {
        panic!("{row:?}");
    };
    assert_eq!((a, a.unit.as_str()), (b, "Acre Feet"));
}

#[test]
fn ghost_cells_never_count() {
    let mut b = mixed();
    for ghost in [3, 4] {
        b.set(&high(&area("North", HIGHEST_LEVEL)), [0, ghost], 999.0);
        b.set(&time(&area("North", LEVEL)), [1, ghost], f64::NAN);
        b.set(&mesh("North", "Cells Surface Area"), [ghost, 0], 1e9);
    }
    let c = both(&mixed(), &b);
    assert_eq!(c.rows, both(&mixed(), &mixed()).rows);
}

// 2.2a: the same mesh

#[test]
fn an_area_with_another_mesh_is_not_compared() {
    let change = |path: &str, at: [usize; 2], to: f64| {
        let mut b = mixed();
        b.set(&mesh("North", path), at, to);
        b
    };
    let mut more = mixed();
    let table = Values::I32(vec![0, 4, 4, 4, 8, 4, 12, 3, 15, 1]);
    more.put(
        &mesh("North", "Cells Face and Orientation Info"),
        &[5, 2],
        table,
    );
    let cases = [
        (more, "3 cells in the first result and 4 in the second"),
        (change("FacePoints Coordinate", [2, 1], 0.5), "corner point"),
        (
            change("Faces Cell Indexes", [1, 1], 2.0),
            "between other cells",
        ),
        (
            change("Faces FacePoint Indexes", [1, 0], 2.0),
            "between other corner points",
        ),
        (
            change("Cells Minimum Elevation", [1, 0], 9.0),
            "lowest ground",
        ),
        (change("Cells Surface Area", [2, 0], 301.0), "surface area"),
    ];
    for (b, why) in cases {
        let c = both(&mixed(), &b);
        for r in &c.rows {
            let what = format!("{} of {}, {why}", r.quantity, r.kind);
            let lines = [Kind::ReferenceLines, Kind::BoundaryLines].contains(&r.kind);
            if [cells("North"), faces("North"), Kind::Area("North".into())].contains(&r.kind) {
                assert_eq!(r.numbers, None, "{what}");
                assert!(reason(r).contains(why), "{what}: {}", reason(r));
            } else if lines {
                // Nothing of the area is compared, its lines neither.
                assert_eq!(
                    (differences(r).places, r.word),
                    (1, Some(WithinTolerance)),
                    "{what}"
                );
                assert_eq!(r.left_out.places[0], r.left_out.places[1]);
                assert_eq!(r.left_out.places[0].len(), 1);
                assert!(reason(r).contains(why), "{what}: {}", reason(r));
            } else if r.word.is_some() {
                assert_eq!(r.word, Some(Identical), "{what}");
            }
        }
    }
}

#[test]
fn rounded_lengths_of_faces_are_the_same_mesh() {
    let mut b = mixed();
    let path = mesh("North", "Faces NormalUnitVector and Length");
    b.set(&path, [1, 2], 10.000_001);
    b.put(
        &mesh("North", "Something New"),
        &[1],
        Values::F32(vec![1.0]),
    );
    assert!(not_identical(&both(&mixed(), &b)).is_empty());
}

/// Zero can be written with a minus sign.
#[test]
fn a_point_at_minus_zero_is_the_same_place() {
    let of = |zero: f64| {
        let mut f = pure([1.0; 3]);
        // At zero, and with no surface.
        f.set(&mesh("Area", "FacePoints Coordinate"), [0, 0], zero);
        f.set(&mesh("Area", "Cells Minimum Elevation"), [0, 0], zero);
        f.set(&mesh("Area", "Cells Surface Area"), [1, 0], zero);
        f.set(&mesh("Area", "Faces Minimum Elevation"), [1, 0], zero);
        f
    };
    let c = both(&of(0.0), &of(-0.0));
    assert!(not_identical(&c).is_empty(), "{:?}", not_identical(&c));
}

#[test]
fn a_corner_without_a_place_is_said_and_makes_no_other_mesh() {
    for nothing in [f64::NAN, f64::INFINITY] {
        let mut bad = pure([1.0; 3]);
        bad.set(&mesh("Area", "FacePoints Coordinate"), [2, 1], nothing);
        for (a, b, file) in [(&bad, &bad, 0), (&pure([1.0; 3]), &bad, 1)] {
            let c = both(a, b);
            for r in c.rows.iter().filter(|r| r.word.is_some()) {
                assert_eq!((&r.numbers, r.word), (&None, Some(NotCompared)));
                assert_eq!((r.lacks[0].file, r.lacks[0].why), (file, Why::Unknown));
                let what = "FacePoints Coordinate\" for corner point 2";
                assert!(reason(r).contains(what), "{}", reason(r));
            }
        }
    }
}

#[test]
fn a_cell_without_ground_or_size_is_said() {
    let cells_of = cells("Area");
    let changed = |name: &str, cell: usize, to: f64| {
        let mut f = pure([1.0; 3]);
        f.set(&mesh("Area", name), [cell, 0], to);
        f
    };
    for nothing in [f64::NAN, f64::INFINITY] {
        // Nobody can say how deep the water is there, or whether it is there at all.
        let bad = changed("Cells Minimum Elevation", 1, nothing);
        let good = pure([1.0; 3]);
        for (a, b, files) in [
            (&bad, &bad, vec![0, 1]),
            (&bad, &good, vec![0]),
            (&good, &bad, vec![1]),
        ] {
            let c = both(a, b);
            for r in c.rows.iter().filter(|r| r.word.is_some()) {
                assert_eq!((&r.numbers, r.word), (&None, Some(NotCompared)));
                let lacks: Vec<_> = r.lacks.iter().map(|l| l.file).collect();
                assert_eq!(lacks, files, "{} of {}", r.quantity, r.kind);
                assert!(reason(r).contains("Cells Minimum Elevation"));
                assert!(reason(r).contains("cell 1"), "{}", reason(r));
            }
            assert!(row(&c, VolumeError, &Kind::WholeModel).numbers.is_some());
        }
        // The size is only needed for the flooded cells.
        let bad = changed("Cells Surface Area", 2, nothing);
        let c = both(&bad, &bad);
        assert_eq!(
            not_identical(&c),
            [(Quantity::FloodedCells, cells_of.clone())]
        );
        let row = row(&c, Quantity::FloodedCells, &cells_of);
        assert_eq!((&row.numbers, row.lacks.len()), (&None, 2));
        assert!(reason(row).contains("cell 2"), "{}", reason(row));
    }
}

#[test]
fn a_mesh_table_of_another_length_is_refused() {
    let good = pure([1.0; 3]);
    let every = [
        HighestWaterSurface,
        WaterSurface,
        HighestVelocity,
        Velocity,
        Quantity::FloodedCells,
    ];
    let speeds = [HighestVelocity, Velocity];
    let flooded = [Quantity::FloodedCells];
    // The area has three real cells, five with the empty ones, and four faces.
    for (name, lengths, gone) in [
        ("Cells Minimum Elevation", [2, 4], &every[..]),
        ("Cells Surface Area", [2, 4], &flooded),
        ("Faces Minimum Elevation", [3, 5], &speeds),
        ("Faces FacePoint Indexes", [3, 5], &every),
    ] {
        for length in lengths {
            let mut bad = pure([1.0; 3]);
            if name == "Faces FacePoint Indexes" {
                let ends = (0..2 * length as i32).map(|i| i / 2 + i % 2 * 4 - i / 8);
                bad.put(
                    &mesh("Area", name),
                    &[length, 2],
                    Values::I32(ends.collect()),
                );
            } else {
                let values = Values::F32(vec![10.0; length]);
                bad.put(&mesh("Area", name), &[length], values);
            }
            for (a, b) in [(&good, &bad), (&bad, &good), (&bad, &bad)] {
                let c = both(a, b);
                let found: Vec<_> = not_identical(&c).iter().map(|r| r.0).collect();
                assert_eq!(found, gone, "{name} with {length}");
                for quantity in found {
                    let mut all = c.rows.iter();
                    let row = all.find(|r| r.quantity == quantity).unwrap();
                    assert_eq!(row.word, Some(NotCompared));
                    let said = reason(row).to_owned() + row.detail.as_deref().unwrap_or("");
                    assert!(said.contains(&length.to_string()), "{name}: {said}");
                }
            }
        }
    }
}

/// Real cells come first and have several faces, the empty ones after them have one.
#[test]
fn a_damaged_cell_list_hides_no_difference() {
    let with = |list: Vec<i32>| {
        let mut f = pure([1.0; 3]);
        let path = mesh("Area", "Cells Face and Orientation Info");
        f.put(&path, &[5, 2], Values::I32(list));
        let path = mesh("Area", "Cells Face and Orientation Values");
        f.put(&path, &[14, 2], Values::I32(vec![0; 28]));
        f
    };
    let whole = with(vec![0, 4, 4, 4, 8, 4, 12, 1, 13, 1]);
    assert!(not_identical(&both(&whole, &whole)).is_empty());
    for list in [
        // The second cell seems to have one face, so the third would be out of sight.
        vec![0, 4, 4, 1, 8, 4, 12, 1, 13, 1],
        vec![0, 4, 4, 1, 5, 4, 9, 4, 13, 1],
        // A cell without faces, or with fewer than none.
        vec![0, 4, 4, 4, 8, 4, 12, 0, 12, 2],
        vec![0, 4, 4, 4, 8, -4, 4, 9, 13, 1],
        vec![0, 4, 4, 4, 8, 4, 12, 2, 14, 0],
        vec![0, 4, 4, 4, 8, 4, 12, 3, 15, -1],
        // The faces of a cell don't begin where those of the one before end.
        vec![0, 4, 4, 4, 9, 4, 12, 1, 13, 1],
        vec![1, 4, 4, 4, 8, 4, 12, 1, 13, 1],
        // The list of faces goes on after the last cell.
        vec![0, 4, 4, 4, 8, 2, 10, 1, 11, 1],
    ] {
        let a = with(list.clone());
        let mut b = a.clone();
        b.set(&time(&area("Area", LEVEL)), [1, 2], 100.0);
        for (a, b) in [(&a, &b), (&whole, &a), (&a, &whole)] {
            let c = both(a, b);
            for r in c.rows.iter().filter(|r| r.kind != Kind::WholeModel) {
                assert_eq!(r.numbers, None, "{} with {list:?}", r.quantity);
                assert!(reason(r).contains("doesn't agree with itself"));
            }
        }
    }
}

/// The list of cells agrees with itself, and not with the faces.
#[test]
fn a_real_cell_that_is_listed_as_an_empty_one_hides_no_difference() {
    let mut a = pure([1.0; 3]);
    let list = Values::I32(vec![0, 4, 4, 4, 8, 1, 9, 1, 10, 1]);
    let path = mesh("Area", "Cells Face and Orientation Info");
    a.put(&path, &[5, 2], list);
    let mut b = a.clone();
    b.set(&time(&area("Area", LEVEL)), [1, 2], 111.5);
    b.set(&high(&area("Area", HIGHEST_LEVEL)), [0, 2], 111.5);
    let good = pure([1.0; 3]);
    for (a, b) in [(&a, &b), (&a, &a), (&good, &b), (&b, &good)] {
        let c = both(a, b);
        for r in c.rows.iter().filter(|r| r.kind != Kind::WholeModel) {
            assert_eq!(r.numbers, None, "{}", r.quantity);
            let why = "doesn't agree with itself: cell 2 has 1 faces, and 2 join it";
            assert!(reason(r).contains(why), "{}", reason(r));
        }
    }
}

#[test]
fn a_cell_smaller_than_nothing_floods_nothing() {
    let mut f = pure([1.0; 3]);
    f.set(&mesh("Area", "Cells Surface Area"), [1, 0], -10.0);
    let c = both(&f, &f);
    let gone = [(Quantity::FloodedCells, cells("Area"))];
    assert_eq!(not_identical(&c), gone);
    let row = row(&c, Quantity::FloodedCells, &cells("Area"));
    assert_eq!((&row.numbers, row.word), (&None, Some(NotCompared)));
    assert!(reason(row).contains("cell 1"), "{}", reason(row));
    // Of an empty cell it doesn't matter.
    let mut f = pure([1.0; 3]);
    f.set(&mesh("Area", "Cells Surface Area"), [3, 0], -10.0);
    assert!(not_identical(&both(&f, &f)).is_empty());
}

/// One of the programs may write more of the empty cells than the other, or none.
#[test]
fn another_number_of_ghost_cells_changes_nothing() {
    let more = {
        let mut f = pure([1.0; 3]);
        let nan = f32::NAN;
        let list = Values::I32(vec![0, 4, 4, 4, 8, 4, 12, 1, 13, 1, 14, 1]);
        f.put(
            &mesh("Area", "Cells Face and Orientation Info"),
            &[6, 2],
            list,
        );
        let ground = Values::F32(vec![10.0, 10.0, 10.0, nan, nan, nan]);
        f.put(&mesh("Area", "Cells Minimum Elevation"), &[6], ground);
        let sizes = Values::F32(vec![100.0, 200.0, 300.0, 0.0, 0.0, 0.0]);
        f.put(&mesh("Area", "Cells Surface Area"), &[6], sizes);
        for (path, rows) in [
            (time(&area("Area", LEVEL)), 4),
            (high(&area("Area", HIGHEST_LEVEL)), 2),
        ] {
            let Values::F32(v) = &f.table(&path).values else {
                panic!()
            };
            let wider = v.chunks(5).flat_map(|r| [r, &[7.0]].concat()).collect();
            f.put(&path, &[rows, 6], Values::F32(wider));
        }
        f
    };
    let usual = pure([1.0; 3]);
    for (a, b) in [(&usual, &more), (&more, &usual)] {
        let c = both(a, b);
        assert!(not_identical(&c).is_empty(), "{:?}", not_identical(&c));
        assert_eq!(c.rows, both(&usual, &usual).rows);
    }
}

/// How deep the water is at a face depends on it, so the two can't be told apart by one file alone.
#[test]
fn faces_of_another_height_are_said() {
    let mut b = pure([1.0; 3]);
    b.set(&mesh("Area", "Faces Minimum Elevation"), [2, 0], 10.5);
    let c = both(&pure([1.0; 3]), &b);
    let speeds = [HighestVelocity, Velocity].map(|q| (q, faces("Area")));
    assert_eq!(not_identical(&c), speeds);
    let row = row(&c, Velocity, &faces("Area"));
    assert_eq!(row.numbers, None);
    assert!(
        reason(row).contains("lowest point of face 2"),
        "{}",
        reason(row)
    );
}

/// The area has five cells with the empty ones, and eight corner points.
#[test]
fn a_face_that_names_a_cell_or_a_corner_that_is_not_there_is_refused() {
    for (name, nowhere) in [
        ("Faces Cell Indexes", [-1.0, 5.0]),
        ("Faces FacePoint Indexes", [-1.0, 8.0]),
    ] {
        for nowhere in nowhere {
            let mut f = pure([1.0; 3]);
            f.set(&mesh("Area", name), [3, 1], nowhere);
            let c = both(&f, &f);
            for r in c.rows.iter().filter(|r| r.kind != Kind::WholeModel) {
                assert_eq!(r.numbers, None, "{} with {name} {nowhere}", r.quantity);
                assert!(reason(r).contains("face 3"), "{}", reason(r));
            }
        }
    }
    // Or the list of cells of one file ends before it.
    let mut b = pure([1.0; 3]);
    let list = Values::I32(vec![0, 4, 4, 4, 8, 4]);
    b.put(
        &mesh("Area", "Cells Face and Orientation Info"),
        &[3, 2],
        list,
    );
    for c in [both(&pure([1.0; 3]), &b), both(&b, &pure([1.0; 3]))] {
        let row = row(&c, WaterSurface, &cells("Area"));
        assert_eq!(row.numbers, None);
        assert!(reason(row).contains("cell 3"), "{}", reason(row));
    }
}

// 2.3: dry cells

#[test]
fn a_dry_area_is_no_agreement() {
    let mut a = pure([0.0; 3]);
    let path = time(&area("Area", LEVEL));
    let dry = Values::F32([10.0, 10.0, 10.0, 0.0, 0.0].repeat(4));
    a.put(&path, &[4, 5], dry);
    let path = high(&area("Area", HIGHEST_LEVEL));
    let dry = Values::F32(vec![10.0, 10.0, 10.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    a.put(&path, &[2, 5], dry);
    add_sections(&mut a, &["1000", "900"]);
    let mut b = a.clone();
    b.set(&high("Cross Sections/Maximum Water Surface"), [0, 0], 60.0);
    let c = both(&a, &b);
    assert_eq!(
        word(&c, HighestWaterSurface, &Kind::CrossSections),
        Some(Differs)
    );
    for (quantity, dry) in [(HighestWaterSurface, 3), (WaterSurface, 12)] {
        let row = row(&c, quantity, &cells("Area"));
        let d = differences(row);
        assert_eq!(
            (d.values, d.places, d.dry_in_both),
            (0, 0, dry),
            "{quantity}"
        );
        assert_eq!(
            (row.word, &d.largest, d.mean, d.size_99),
            (Some(NotCompared), &None, None, None)
        );
        assert!(reason(row).contains("dry in both"), "{}", reason(row));
    }
    for quantity in [HighestVelocity, Velocity] {
        let row = row(&c, quantity, &faces("Area"));
        assert!(reason(row).contains("a cell beside it"));
        let faces = if quantity == Velocity { 16 } else { 4 };
        assert_eq!(
            (differences(row).too_shallow, row.word),
            (faces, Some(NotCompared))
        );
    }
    assert_eq!(
        word(&c, Quantity::FloodedCells, &cells("Area")),
        Some(Identical)
    );
    assert_eq!(flooded(&c, "Area").in_neither, 3);
}

#[test]
fn a_cell_dry_in_one_result_counts_with_its_ground() {
    for dry_level in [10.0, 7.0] {
        let (mut a, mut b) = (pure([1.0; 3]), pure([1.0; 3]));
        a.set(&time(&area("Area", LEVEL)), [0, 1], dry_level);
        // Dry in both at another time, however far below the ground.
        a.set(&time(&area("Area", LEVEL)), [2, 0], dry_level);
        b.set(&time(&area("Area", LEVEL)), [2, 0], 5.0);
        let c = both(&a, &b);
        let row = row(&c, WaterSurface, &cells("Area"));
        let d = differences(row);
        assert_eq!((d.values, d.outside, d.dry_in_both), (11, 1, 1));
        assert_eq!(largest(row).2, [10.0, 11.0]);
        assert_eq!(d.mean, Some(1.0 / 11.0));
    }
}

#[test]
fn a_missing_number_is_never_a_dry_cell() {
    let path = high(&area("Area", HIGHEST_LEVEL));
    for no_number in [f64::NAN, f64::INFINITY, -f64::INFINITY] {
        let (mut a, mut b) = (pure([1.0; 3]), pure([1.0; 3]));
        a.set(&path, [0, 1], 10.0);
        b.set(&path, [0, 1], no_number);
        let c = both(&a, &b);
        let row = row(&c, HighestWaterSurface, &cells("Area"));
        let d = differences(row);
        let found = (d.values, d.missing, d.dry_in_both);
        assert_eq!(found, (2, [0, 1], 0), "{no_number}");
        assert_eq!(row.word, Some(Differs));
    }
}

// 2.3a: velocities where there is water

/// Cell 0 is 1 ft deep, the others as deep as given, at every time.
fn shallow(depth: f64) -> File {
    let mut f = pure([1.0; 3]);
    for cell in [1, 2] {
        for t in 0..4 {
            f.set(&time(&area("Area", LEVEL)), [t, cell], 10.0 + depth);
        }
        f.set(&high(&area("Area", HIGHEST_LEVEL)), [0, cell], 10.0 + depth);
    }
    f
}

#[test]
fn nonsense_at_dry_faces_changes_nothing() {
    let (a, mut b) = (shallow(0.0), shallow(0.0));
    let before = both(&a, &b);
    // Face 0 lies between a ghost cell and the wet cell, face 1 between the wet cell and a dry one.
    for face in [2, 3] {
        b.set(&high(&area("Area", HIGHEST_SPEED)), [0, face], f64::NAN);
        b.set(&time(&area("Area", SPEED)), [1, face], 1e30);
    }
    let c = both(&a, &b);
    assert_eq!(c.rows, before.rows);
    let highest = differences(row(&c, HighestVelocity, &faces("Area")));
    assert_eq!(
        (highest.values, highest.too_shallow, highest.missing),
        (2, 2, [0; 2])
    );
    let over_time = differences(row(&c, Velocity, &faces("Area")));
    assert_eq!(
        (over_time.values, over_time.places, over_time.too_shallow),
        (8, 2, 8)
    );
    for (path, at) in [
        (high(&area("Area", HIGHEST_SPEED)), [0, 0]),
        (time(&area("Area", SPEED)), [2, 1]),
    ] {
        let mut b = shallow(0.0);
        b.set(&path, at, 9.0);
        let c = both(&a, &b);
        let changed = not_identical(&c);
        assert_eq!(changed.len(), 1, "a wet face counts: {changed:?}");
        assert_eq!(
            largest(row(&c, changed[0].0, &changed[0].1)).0,
            Place::Number(at[1])
        );
    }
}

#[test]
fn a_cell_has_to_be_deeper_than_the_wet_depth_in_both_results() {
    let of = |depth: f64| Settings {
        wet_depth: depth,
        ..Settings::of("ft")
    };
    let seen = |a: &File, b: &File, depth| {
        let c = tried(a, b, Some(of(depth))).unwrap();
        let row = row(&c, HighestVelocity, &faces("Area"));
        assert_eq!(row.wet_depth, Some(depth), "it stands beside the numbers");
        let d = differences(row);
        (d.values, d.too_shallow, d.wet_in_one)
    };
    let half = shallow(0.5);
    let found = seen(&half, &half, 0.5);
    assert_eq!(found, (2, 2, 0), "exactly as deep is dry");
    let mut ditch = half.clone();
    let lowest = Values::F32(vec![9.0; 4]);
    ditch.put(&mesh("Area", "Faces Minimum Elevation"), &[4], lowest);
    let found = seen(&ditch, &ditch, 0.5);
    assert_eq!(found, (2, 2, 0), "also beside a face that is lower");
    assert_eq!(seen(&half, &half, 0.25), (4, 0, 0));
    let low = shallow(0.125);
    assert_eq!(seen(&low, &low, 0.25), (2, 2, 0));
    assert_eq!(seen(&half, &low, 0.25), (2, 0, 2), "wet in the first only");
    assert_eq!(seen(&low, &half, 0.25), (2, 0, 2), "wet in the second only");
    // Without a number a cell isn't wet.
    for nothing in [f64::NAN, f64::INFINITY] {
        let mut none = shallow(0.5);
        none.set(&high(&area("Area", HIGHEST_LEVEL)), [0, 2], nothing);
        assert_eq!(seen(&none, &none, 0.25), (3, 1, 0));
        assert_eq!(seen(&half, &none, 0.25), (3, 0, 1));
    }
    let c = both(&half, &half);
    let velocity = row(&c, HighestVelocity, &faces("Area"));
    assert_eq!(velocity.wet_depth, Some(0.1));
    assert_eq!(row(&c, HighestWaterSurface, &cells("Area")).wet_depth, None);
}

#[test]
fn what_stands_at_a_face_that_is_dry_in_one_result_is_counted_and_not_compared() {
    // Cells 1 and 2, and so faces 2 and 3, are dry in the second, with leftovers there.
    let (a, mut b) = (shallow(0.5), shallow(0.0));
    for (face, leftover) in [(2, 1e30), (3, f64::NAN)] {
        b.set(&high(&area("Area", HIGHEST_SPEED)), [0, face], leftover);
        (0..4).for_each(|t| b.set(&time(&area("Area", SPEED)), [t, face], leftover));
    }
    let mut dry = shallow(0.0);
    dry.set(&high(&area("Area", HIGHEST_LEVEL)), [0, 0], 10.0);
    (0..4).for_each(|t| dry.set(&time(&area("Area", LEVEL)), [t, 0], 10.0));
    for (first, second) in [(&a, &b), (&b, &a), (&a, &dry), (&dry, &a)] {
        let c = both(first, second);
        for (quantity, times) in [(HighestVelocity, 1), (Velocity, 4)] {
            let row = row(&c, quantity, &faces("Area"));
            let d = differences(row);
            let left = [d.too_shallow, d.missing[0], d.missing[1], d.missing_in_both];
            assert_eq!((left, d.outside), ([0; 4], 0));
            let found = (d.values, d.equal, d.wet_in_one, row.word);
            if std::ptr::eq(first, &dry) || std::ptr::eq(second, &dry) {
                let expected = (0, 0, 4 * times, Some(NotCompared));
                assert_eq!(found, expected, "{quantity}");
                assert_eq!(reason(row), format!("Every place is {ONE_ONLY}."));
            } else {
                // All that is compared is equal, and yet the two aren't identical.
                let expected = (2 * times, 2 * times, 2 * times, Some(WithinTolerance));
                assert_eq!(found, expected, "{quantity}");
            }
        }
        // What differs there is said by the rows of the water itself.
        for quantity in [HighestWaterSurface, WaterSurface, Quantity::FloodedCells] {
            assert_eq!(word(&c, quantity, &cells("Area")), Some(Differs));
        }
    }
}

/// Like the crest of a dam between two cells.
#[test]
fn a_velocity_counts_only_where_the_face_itself_is_under_water() {
    let with = |lowest: [f32; 4]| {
        let mut f = pure([1.0; 3]);
        let lowest = Values::F32(lowest.to_vec());
        f.put(&mesh("Area", "Faces Minimum Elevation"), &[4], lowest);
        f
    };
    let counted = |c: &Comparison, quantity| {
        let d = differences(row(c, quantity, &faces("Area")));
        (d.values, d.places, d.too_shallow, d.wet_in_one)
    };
    // The water stands at 11, 11.25, 11.5 and 11.75 ft, its highest is 11.75 ft.
    let dam = with([10.0, 11.45, 11.7, 12.0]);
    let c = both(&dam, &dam);
    assert_eq!(counted(&c, HighestVelocity), (2, 2, 2, 0));
    assert_eq!(counted(&c, Velocity), (5, 2, 11, 0));
    // Exactly the wet depth above the crest isn't enough.
    let dam = with([11.65, 11.625, 10.0, 10.0]);
    let of = |depth| Settings {
        wet_depth: depth,
        ..Settings::of("ft")
    };
    let c = tried(&dam, &dam, Some(of(0.125))).unwrap();
    assert_eq!(counted(&c, HighestVelocity), (2, 2, 2, 0));
    // Over the crests on both sides of one cell, in one of the results or in both.
    let dam = with([12.0; 4]);
    let over = |cell: usize| {
        let mut f = dam.clone();
        f.set(&high(&area("Area", HIGHEST_LEVEL)), [0, cell], 13.0);
        f.set(&time(&area("Area", LEVEL)), [3, cell], 13.0);
        f
    };
    for (a, b, highest, over_time) in [
        (&over(1), &over(1), (2, 2, 2, 0), (2, 2, 14, 0)),
        (&dam, &over(1), (0, 0, 2, 2), (0, 0, 14, 2)),
        // The water is higher at the same face, but in each result on another side of it.
        (&over(0), &over(1), (1, 1, 1, 2), (1, 1, 13, 2)),
    ] {
        for c in [both(a, b), both(b, a)] {
            assert_eq!(counted(&c, HighestVelocity), highest);
            assert_eq!(counted(&c, Velocity), over_time);
        }
    }
    let c = both(&dam, &over(1));
    let highest = row(&c, HighestVelocity, &faces("Area"));
    assert_eq!(highest.word, Some(NotCompared));
    let why = format!("Every place is too shallow in both results or {ONE_ONLY}.");
    assert_eq!(reason(highest), why);
    let c = both(&dam, &dam);
    for quantity in [HighestVelocity, Velocity] {
        let row = row(&c, quantity, &faces("Area"));
        assert_eq!(row.word, Some(NotCompared));
        assert!(
            reason(row).contains("At every face the water is at most 0.1 ft deep in both"),
            "{}",
            reason(row)
        );
    }
    // A file that doesn't say how high its faces are.
    let mut without = pure([1.0; 3]);
    without
        .tables
        .remove(&mesh("Area", "Faces Minimum Elevation"))
        .unwrap();
    for (a, b, file) in [(&dam, &without, 1), (&without, &dam, 0)] {
        let c = both(a, b);
        for r in &c.rows {
            let speed = r.kind == faces("Area");
            assert_eq!(r.numbers.is_none(), speed, "{} of {}", r.quantity, r.kind);
            if speed {
                assert_eq!((r.lacks[0].file, r.lacks[0].why), (file, Why::Unknown));
                assert!(reason(r).contains("Faces Minimum Elevation"));
            }
        }
    }
}

#[test]
fn a_highest_velocity_that_points_the_other_way_is_counted_beside_its_size() {
    let (a, mut b) = (pure([1.0; 3]), pure([1.0; 3]));
    // Highest are 1.375, 1.875, -1.625 and 0.875 ft/s.
    let path = high(&area("Area", HIGHEST_SPEED));
    b.set(&path, [0, 0], -1.375);
    b.set(&path, [0, 2], 1.6875);
    let find = |c: &Comparison| {
        let row = row(c, HighestVelocity, &faces("Area"));
        let d = differences(row).clone();
        (row.word, d.values, d.equal, d.inside, d.other_way)
    };
    // As large but the other way is within the tolerance, and not the same.
    let expected = (Some(WithinTolerance), 4, 2, 4, 2);
    let c = both(&a, &b);
    assert_eq!(find(&c), expected);
    let most = largest(row(&c, HighestVelocity, &faces("Area")));
    // Both are shown as the files keep them.
    assert_eq!((most.0, most.2), (Place::Number(2), [-1.625, 1.6875]));
    assert_eq!(find(&both(&b, &a)), expected);
    b.set(&path, [0, 0], -2.0);
    let c = both(&a, &b);
    assert_eq!(find(&c), (Some(Differs), 4, 2, 3, 2));
    // Over time the direction counts, and no water at all points nowhere.
    let mut b = pure([1.0; 3]);
    b.set(&time(&area("Area", SPEED)), [0, 0], -1.0);
    b.set(&path, [0, 0], 0.0);
    let c = both(&a, &b);
    let over_time = row(&c, Velocity, &faces("Area"));
    assert_eq!(largest(over_time).2, [1.0, -1.0]);
    assert_eq!(differences(over_time).other_way, 0);
    assert_eq!(find(&c), (Some(Differs), 4, 3, 3, 0));
    b.set(&path, [0, 0], -0.0);
    assert_eq!(find(&both(&a, &b)), (Some(Differs), 4, 3, 3, 0));
}

#[test]
fn a_face_wet_at_its_highest_and_dry_at_one_time_is_left_out_then() {
    let mut a = pure([1.0; 3]);
    for cell in 0..3 {
        a.set(&time(&area("Area", LEVEL)), [2, cell], 10.0);
    }
    let mut b = a.clone();
    b.set(&time(&area("Area", SPEED)), [2, 1], 1e6);
    let c = both(&a, &b);
    let d = differences(row(&c, Velocity, &faces("Area")));
    assert_eq!((d.values, d.equal, d.places, d.too_shallow), (12, 12, 4, 4));
    assert_eq!(
        differences(row(&c, HighestVelocity, &faces("Area"))).too_shallow,
        0
    );
    // Water in one of the results isn't enough.
    let c = both(&a, &pure([1.0; 3]));
    let d = differences(row(&c, Velocity, &faces("Area")));
    assert_eq!((d.values, d.too_shallow, d.wet_in_one), (12, 0, 4));
}

/// A few times are gone through together.
#[test]
fn a_run_of_many_times_finds_its_difference_at_the_right_one() {
    let stamp = |hour: usize| format!("{:02}JAN2024 {:02}:00:00:000", 1 + hour / 24, hour % 24);
    let stamps: Vec<_> = (0..40).map(stamp).collect();
    let stamps: Vec<_> = stamps.iter().map(String::as_str).collect();
    let run = || {
        let (start, end) = ("01Jan2024 00:00:00", "02Jan2024 15:00:00");
        let mut f = empty("US Customary", &stamps, start, end);
        add_area(&mut f, "Area", 10.0, [1.0; 3], [100.0; 3]);
        // Dry once, late in the run.
        (0..3).for_each(|cell| f.set(&time(&area("Area", LEVEL)), [36, cell], 10.0));
        f
    };
    let (a, mut b) = (run(), run());
    b.set(&time(&area("Area", LEVEL)), [35, 1], 0.0);
    b.set(&time(&area("Area", SPEED)), [38, 2], 50.0);
    let c = both(&a, &b);
    for (quantity, kind, place, when, values) in [
        (
            WaterSurface,
            cells("Area"),
            1,
            "2024-01-02 11:00:00",
            [117, 3],
        ),
        (Velocity, faces("Area"), 2, "2024-01-02 14:00:00", [156, 4]),
    ] {
        let row = row(&c, quantity, &kind);
        let d = differences(row);
        // At one time none of its places has water.
        assert_eq!([d.values, d.dry_in_both + d.too_shallow], values);
        assert_eq!((d.places, d.outside), (values[1], 1), "{quantity}");
        let found = largest(row);
        assert_eq!(
            (found.0, found.1.as_deref()),
            (Place::Number(place), Some(when))
        );
    }
}

// 2.4: flooded cells

#[test]
fn flooded_cells_in_different_places_are_not_the_same_flood() {
    let dry = |cell| {
        let mut f = pure([1.0; 3]);
        f.set(&high(&area("Area", HIGHEST_LEVEL)), [0, cell], 10.0);
        f
    };
    // Two cells wet in each, of 100 and 300, and of 200 and 300 square feet.
    let c = both(&dry(1), &dry(0));
    let f = flooded(&c, "Area");
    let of = |number, area| Cells { number, area };
    assert_eq!(
        (f.in_both, f.in_one),
        (of(1, 300.0), [of(1, 100.0), of(1, 200.0)])
    );
    assert_eq!(f.within, 0);
    let row = row(&c, Quantity::FloodedCells, &cells("Area"));
    assert_eq!((row.unit, row.word), ("ft²", Some(Differs)));
    assert_eq!((row.wet_depth, row.tolerance.is_some()), (Some(0.1), true));
}

#[test]
fn a_cell_just_above_the_wet_depth_is_flooded_in_one_only_but_within() {
    for (depths, within, word) in [
        ([0.101, 0.099], 1, WithinTolerance),
        ([0.2, 0.05], 0, Differs),
    ] {
        let [mut a, mut b] = [pure([1.0; 3]), pure([1.0; 3])];
        let path = high(&area("Area", HIGHEST_LEVEL));
        a.set(&path, [0, 1], 10.0 + depths[0]);
        b.set(&path, [0, 1], 10.0 + depths[1]);
        for (first, second, one) in [(&a, &b, 0), (&b, &a, 1)] {
            let c = both(first, second);
            let f = flooded(&c, "Area");
            assert_eq!((f.in_one[one].number, f.within), (1, within));
            let row = row(&c, Quantity::FloodedCells, &cells("Area"));
            assert_eq!(row.word, Some(word));
        }
    }
}

#[test]
fn a_cell_without_a_number_is_neither_flooded_nor_dry() {
    let path = high(&area("Area", HIGHEST_LEVEL));
    let without = |cells: &[usize]| {
        let mut f = pure([1.0; 3]);
        cells.iter().for_each(|c| f.set(&path, [0, *c], f64::NAN));
        f
    };
    let c = both(&without(&[0, 1]), &without(&[1]));
    let f = flooded(&c, "Area");
    assert_eq!(
        (f.in_both.number, f.missing, f.missing_in_both),
        (1, [1, 0], 1)
    );
    assert_eq!((f.in_one[0].number, f.in_one[1].number), (0, 0));
    let kind = cells("Area");
    assert_eq!(word(&c, Quantity::FloodedCells, &kind), Some(Differs));
    // Without a number in both it isn't known to be the same flood, but nothing speaks against it.
    let c = both(&without(&[1]), &without(&[1]));
    let f = flooded(&c, "Area");
    assert_eq!((f.in_both.number, f.missing_in_both), (2, 1));
    assert_eq!(
        word(&c, Quantity::FloodedCells, &kind),
        Some(WithinTolerance)
    );
    // Nothing to say about any cell.
    let none = without(&[0, 1, 2]);
    let c = both(&none, &none);
    let row = row(&c, Quantity::FloodedCells, &kind);
    assert_eq!(row.word, Some(NotCompared));
    assert!(row.reason.is_some());
}

// 2.5: the numbers of a row

/// The row of flows over time of two results with these flows at one cross section, the other one
/// staying at zero, and with a tolerance of `least`.
fn flows(a: &[f64], b: &[f64], least: f64) -> Row {
    let times: Vec<_> = (0..a.len())
        .map(|i| {
            format!(
                "{:02}JAN2024 {:02}:{:02}:00:000",
                1 + i / 1440,
                i / 60 % 24,
                i % 60
            )
        })
        .collect();
    let times: Vec<_> = times.iter().map(String::as_str).collect();
    let of = |flows: &[f64]| {
        let pairs: Vec<_> = flows.iter().map(|f| [*f, 0.0]).collect();
        let mut f = river(&times, "02Jan2024 01:00:00", &pairs);
        let start = Values::Text(texts(&["01Jan2024 00:00:00"]));
        f.say(PLAN, "Simulation Start Time", &[], start);
        f.tables
            .retain(|path, _| !path.contains("Series/Cross Sections/V"));
        f
    };
    let settings = Settings {
        flow_share: 0.0,
        flow_least: least,
        ..Settings::of("ft")
    };
    let c = tried(&of(a), &of(b), Some(settings)).unwrap();
    row(&c, Flow, &Kind::CrossSections).clone()
}

#[test]
fn the_numbers_of_a_row_are_those_worked_out_by_hand() {
    // 200 differences beside 200 zeros of the other section: 0.5, 1, 1.5 ... 100, every third one
    // the other way. The largest is where nobody would look by accident.
    let size = |i: usize| ((i * 77) % 200 + 1) as f64 / 2.0;
    let first: Vec<_> = (0..200).map(|i| 1000.0 + i as f64).collect();
    let sign = |i: usize| if i.is_multiple_of(3) { -1.0 } else { 1.0 };
    let second: Vec<_> = (0..200).map(|i| first[i] + sign(i) * size(i)).collect();
    let row = flows(&first, &second, 10.0);
    let d = differences(&row);
    assert_eq!((d.values, d.places, d.equal), (400, 2, 200));
    // 0.5 to 10, the tolerance itself among them.
    assert_eq!((d.inside, d.outside), (220, 180));
    // The 396th of 400 in order of size, so the fifth largest.
    assert_eq!(d.size_99, Some(98.0));
    let sum: f64 = (0..200).map(|i| sign(i) * size(i)).sum();
    assert_eq!(d.mean, Some(sum / 400.0));
    let at = (0..200).find(|i| size(*i) == 100.0).unwrap();
    let (place, when, values) = largest(&row);
    assert_eq!(place, named(&["White", "Upper", "1000"]));
    let expected = format!("2024-01-01 {:02}:{:02}:00", at / 60, at % 60);
    assert_eq!(when, Some(expected));
    assert_eq!(values, [first[at], second[at]]);
}

#[test]
fn exchanged_files_change_every_sign_and_no_count() {
    let (a, mut b) = (mixed(), mixed());
    b.set(&time(&area("North", LEVEL)), [1, 2], 13.75);
    b.set(&time(&area("North", LEVEL)), [2, 0], f64::NAN);
    b.set(&time(&area("South", LEVEL)), [1, 0], 20.0);
    b.set(&high(&area("South", HIGHEST_LEVEL)), [0, 0], 20.0);
    b.set(&time(&area("South", SPEED)), [2, 3], -4.0);
    b.set(&time("Cross Sections/Flow"), [0, 0], 1100.0);
    // As large as the other, so either could be called the largest.
    b.set(&time("Cross Sections/Flow"), [0, 1], 1900.0);
    b.set(&time("Reference Lines/Flow"), [1, 0], f64::INFINITY);
    let (one, other) = (both(&a, &b), both(&b, &a));
    let swap = |[x, y]: [u64; 2]| [y, x];
    let mut seen = 0;
    for (x, y) in one.rows.iter().zip(&other.rows) {
        assert_eq!((x.quantity, &x.kind, x.word), (y.quantity, &y.kind, y.word));
        match (&x.numbers, &y.numbers) {
            (Some(Numbers::Differences(x)), Some(Numbers::Differences(y))) => {
                let turned = Differences {
                    largest: y.largest.clone().map(|mut l| {
                        l.values.reverse();
                        l.times.reverse();
                        l.difference = -l.difference;
                        l
                    }),
                    mean: y.mean.map(|m| -m),
                    missing: swap(y.missing),
                    ..y.clone()
                };
                assert_eq!(*x, turned);
                seen += u64::from(x.mean.is_some_and(|m| m != 0.0));
            }
            (Some(Numbers::Flooded(x)), Some(Numbers::Flooded(y))) => {
                assert_eq!((x.in_one[0], x.in_one[1]), (y.in_one[1], y.in_one[0]));
                assert_eq!((x.in_both, x.within), (y.in_both, y.within));
            }
            _ => {}
        }
    }
    assert!(seen >= 5, "rows that differ: {seen}");
}

#[test]
fn a_number_that_is_missing_or_infinite_is_counted_and_never_compared() {
    let (nan, inf) = (f64::NAN, f64::INFINITY);
    for (a, b, missing, in_both, word) in [
        (nan, 5.0, [1, 0], 0, Differs),
        (5.0, nan, [0, 1], 0, Differs),
        (inf, 5.0, [1, 0], 0, Differs),
        (5.0, -inf, [0, 1], 0, Differs),
        (nan, nan, [0, 0], 1, WithinTolerance),
        (inf, inf, [0, 0], 1, WithinTolerance),
        (nan, inf, [0, 0], 1, WithinTolerance),
    ] {
        let row = flows(&[1.0, a, 2.0], &[1.0, b, 2.0], 0.1);
        let d = differences(&row);
        assert_eq!((d.values, d.equal, d.inside), (5, 5, 5), "{a} and {b}");
        assert_eq!(
            (d.missing, d.missing_in_both),
            (missing, in_both),
            "{a} and {b}"
        );
        assert_eq!(row.word, Some(word), "{a} and {b}");
        assert_eq!((d.mean, d.size_99), (Some(0.0), Some(0.0)));
    }
}

#[test]
fn one_value_and_none_at_all() {
    // The other section has no number at any time in either result.
    let of = |first: &[f64]| {
        let pairs: Vec<_> = first.iter().map(|f| [*f, f64::NAN]).collect();
        river(&TIMES[..first.len()], "02Jan2024 01:00:00", &pairs)
    };
    let c = both(&of(&[4.0]), &of(&[6.0]));
    let row = row(&c, Flow, &Kind::CrossSections);
    let d = differences(row);
    assert_eq!((d.values, d.places, d.missing_in_both), (1, 1, 1));
    assert_eq!((d.mean, d.size_99), (Some(2.0), Some(2.0)));
    let c = both(&of(&[f64::NAN; 2]), &of(&[f64::NAN; 2]));
    let row = self::row(&c, Flow, &Kind::CrossSections);
    let d = differences(row);
    assert_eq!(
        (d.values, d.missing_in_both, d.largest.as_ref()),
        (0, 4, None)
    );
    assert_eq!(
        (row.word, d.mean, d.size_99),
        (Some(NotCompared), None, None)
    );
    assert!(
        reason(row).contains("without a number in both"),
        "{}",
        reason(row)
    );
}

#[test]
fn minus_zero_is_zero() {
    let row = flows(&[0.0, 1.0], &[-0.0, 1.0], 0.1);
    assert_eq!((differences(&row).equal, row.word), (4, Some(Identical)));
}

// 2.6: tolerances

/// Two results whose every number is stored in full, so that a difference can be exactly as large
/// as a tolerance: both start at zero, on ground far below.
fn exact(unit: &str, off: f64) -> [File; 2] {
    let make = |off: f64| {
        let mut f = empty(unit, &TIMES, "01Jan2024 22:00:00", "02Jan2024 01:00:00");
        add_area(&mut f, "Area", -5.0, [1.0; 3], [100.0, 200.0, 300.0]);
        add_sections(&mut f, &["1000", "900"]);
        for path in [
            time(&area("Area", LEVEL)),
            high(&area("Area", HIGHEST_LEVEL)),
            time(&area("Area", SPEED)),
            high(&area("Area", HIGHEST_SPEED)),
            time("Cross Sections/Water Surface"),
            high("Cross Sections/Maximum Water Surface"),
            time("Cross Sections/Velocity Channel"),
            high("Cross Sections/Maximum Channel Velocity"),
            time("Cross Sections/Flow"),
            high("Cross Sections/Maximum Flow"),
        ] {
            let size = f.table(&path).size.clone();
            let mut all = vec![0.0; size[0] * size[1]];
            all[0] = off;
            f.put(&path, &size, Values::F64(all));
        }
        f
    };
    [make(0.0), make(off)]
}

#[test]
fn a_difference_as_large_as_the_tolerance_is_inside() {
    let xs = Kind::CrossSections;
    let cases = [
        (
            "US Customary",
            0.01,
            vec![
                (HighestWaterSurface, cells("Area")),
                (WaterSurface, cells("Area")),
                (HighestWaterSurface, xs.clone()),
                (WaterSurface, xs.clone()),
            ],
        ),
        (
            "SI Units",
            0.003,
            vec![
                (HighestWaterSurface, cells("Area")),
                (WaterSurface, xs.clone()),
            ],
        ),
        (
            "US Customary",
            0.1,
            vec![
                (HighestVelocity, faces("Area")),
                (Velocity, faces("Area")),
                (HighestVelocity, xs.clone()),
                (Velocity, xs.clone()),
                (HighestFlow, xs.clone()),
                (Flow, xs.clone()),
            ],
        ),
        (
            "SI Units",
            0.03,
            vec![(HighestVelocity, faces("Area")), (Velocity, xs.clone())],
        ),
        (
            "SI Units",
            0.003,
            vec![(HighestFlow, xs.clone()), (Flow, xs.clone())],
        ),
    ];
    for (unit, tolerance, rows) in cases {
        for (off, expected) in [
            (tolerance * 0.999, WithinTolerance),
            (tolerance, WithinTolerance),
            (-tolerance, WithinTolerance),
            (tolerance * 1.001, Differs),
            (-tolerance * 1.001, Differs),
        ] {
            let [a, b] = exact(unit, off);
            let c = both(&a, &b);
            for (quantity, kind) in &rows {
                let row = row(&c, *quantity, kind);
                let what = format!("{quantity} of {kind}: {off} of {tolerance}");
                assert_eq!(row.word, Some(expected), "{what}");
                let most = differences(row).largest.as_ref().unwrap();
                // Of the highest velocities only the sizes are compared.
                let by_size = *quantity == HighestVelocity;
                let off = if by_size { off.abs() } else { off };
                assert_eq!(
                    (most.difference, most.tolerance),
                    (off, tolerance),
                    "{what}"
                );
            }
        }
    }
}

/// The file holds 0.1 as 0.100000001 and 100.01 as 100.010002, because it keeps 32 bits.
#[test]
fn a_difference_as_large_as_the_tolerance_is_inside_however_the_file_rounds_it() {
    let xs = Kind::CrossSections;
    let of = |unit: &str, name: &str, value: f64, single: bool| {
        let mut f = empty(unit, &TIMES, "01Jan2024 22:00:00", "02Jan2024 01:00:00");
        add_sections(&mut f, &["1000", "900"]);
        let all = vec![value; 8];
        let values = match single {
            true => Values::F32(all.iter().map(|v| *v as f32).collect()),
            false => Values::F64(all),
        };
        f.put(&time(&format!("Cross Sections/{name}")), &[4, 2], values);
        f
    };
    let (feet, metres) = ("US Customary", "SI Units");
    for (unit, name, quantity, a, b, expected) in [
        (
            feet,
            "Velocity Channel",
            Velocity,
            0.0,
            0.1,
            WithinTolerance,
        ),
        (feet, LEVEL, WaterSurface, 100.0, 100.01, WithinTolerance),
        (feet, LEVEL, WaterSurface, 5000.0, 5000.01, WithinTolerance),
        (feet, LEVEL, WaterSurface, 100.0, 99.99, WithinTolerance),
        (metres, LEVEL, WaterSurface, 0.0, 0.003, WithinTolerance),
        (
            metres,
            "Velocity Channel",
            Velocity,
            0.0,
            -0.03,
            WithinTolerance,
        ),
        // Two steps of a 32-bit number more than that is a difference.
        (
            feet,
            "Velocity Channel",
            Velocity,
            0.0,
            0.100_000_02,
            Differs,
        ),
        (feet, LEVEL, WaterSurface, 100.0, 100.010_02, Differs),
        (metres, LEVEL, WaterSurface, 0.0, 0.003_000_001, Differs),
    ] {
        for (first, second) in [(a, b), (b, a)] {
            let c = both(&of(unit, name, first, true), &of(unit, name, second, true));
            let row = row(&c, quantity, &xs);
            assert_eq!(row.word, Some(expected), "{first} and {second} {unit}");
        }
    }
    // A file of 64 bits rounds as well, only much later.
    for (b, expected) in [(100.01, WithinTolerance), (100.010_002, Differs)] {
        let c = both(&of(feet, LEVEL, 100.0, false), &of(feet, LEVEL, b, false));
        assert_eq!(word(&c, WaterSurface, &xs), Some(expected), "{b}");
    }
    // Water beside dry ground, and a cell flooded in one only.
    let (mut a, mut b) = (pure([1.0; 3]), pure([1.0; 3]));
    for f in [&mut a, &mut b] {
        f.set(&mesh("Area", "Cells Minimum Elevation"), [1, 0], 100.0);
        f.set(&time(&area("Area", LEVEL)), [0, 1], 100.0);
        f.set(&high(&area("Area", HIGHEST_LEVEL)), [0, 1], 100.0);
    }
    b.set(&time(&area("Area", LEVEL)), [0, 1], 100.01);
    b.set(&high(&area("Area", HIGHEST_LEVEL)), [0, 1], 100.01);
    let thin = Settings {
        wet_depth: 0.005,
        ..Settings::of("ft")
    };
    let c = tried(&a, &b, Some(thin)).unwrap();
    for quantity in [HighestWaterSurface, WaterSurface, Quantity::FloodedCells] {
        let word = word(&c, quantity, &cells("Area"));
        assert_eq!(word, Some(WithinTolerance), "{quantity}");
    }
    assert_eq!(flooded(&c, "Area").within, 1);
}

/// There is no next number after it to say how it was rounded.
#[test]
fn the_largest_number_there_is_is_not_close_to_a_small_one() {
    let path = high("Cross Sections/Maximum Water Surface");
    let of = |values: Values| {
        let mut f = river(&TIMES, "02Jan2024 01:00:00", &[[1.0; 2]; 4]);
        f.put(&path, &[2, 2], values);
        f
    };
    let small = of(Values::F32(vec![2.0, 2.0, 0.0, 0.0]));
    for largest in [
        Values::F32(vec![2.0, f32::MAX, 0.0, 0.0]),
        Values::F32(vec![2.0, f32::MIN, 0.0, 0.0]),
        Values::F64(vec![2.0, f64::MAX, 0.0, 0.0]),
        Values::F64(vec![2.0, f64::MIN, 0.0, 0.0]),
    ] {
        let large = of(largest);
        for (a, b) in [(&small, &large), (&large, &small)] {
            let c = both(a, b);
            let row = row(&c, HighestWaterSurface, &Kind::CrossSections);
            assert_eq!((differences(row).outside, row.word), (1, Some(Differs)));
        }
        let c = both(&large, &large);
        assert_eq!(
            word(&c, HighestWaterSurface, &Kind::CrossSections),
            Some(Identical)
        );
    }
}

#[test]
fn with_no_tolerance_at_all_only_equal_numbers_are_inside() {
    let [a, b] = [16.0, 16.0_f32.next_down()].map(|level| {
        let mut f = pure([1.0; 3]);
        f.set(&time(&area("Area", LEVEL)), [0, 1], level.into());
        f.set(&high(&area("Area", HIGHEST_LEVEL)), [0, 1], level.into());
        f
    });
    for (tolerance, expected) in [(0.0, Differs), (1e-9, WithinTolerance)] {
        let set = Settings {
            water_surface: tolerance,
            ..Settings::of("ft")
        };
        let c = tried(&a, &b, Some(set)).unwrap();
        for quantity in [WaterSurface, HighestWaterSurface] {
            let row = row(&c, quantity, &cells("Area"));
            let outside = u64::from(tolerance == 0.0);
            assert_eq!(differences(row).outside, outside, "{quantity}");
            assert_eq!(row.word, Some(expected), "{quantity}");
        }
        let c = tried(&a, &a, Some(set)).unwrap();
        assert!(not_identical(&c).is_empty());
    }
}

#[test]
fn five_thousandths_are_inside_in_feet_and_outside_in_metres() {
    let kind = cells("Area");
    for (unit, length, expected) in [
        ("US Customary", "ft", WithinTolerance),
        ("SI Units", "m", Differs),
    ] {
        let [a, b] = exact(unit, 0.005);
        let c = both(&a, &b);
        assert_eq!(
            (c.unit, word(&c, WaterSurface, &kind)),
            (length, Some(expected))
        );
    }
}

#[test]
fn one_percent_is_of_the_largest_flow_at_that_place() {
    let end = "02Jan2024 01:00:00";
    let tolerance = |a: f64, b: f64| {
        let of = |x: f64| {
            // The second section flows the other way and a hundred times as much.
            let rows = [[0.0, 0.0], [x, -100.0 * x], [x / 2.0, 0.0], [0.0, 0.0]];
            let mut f = river(&TIMES, end, &rows);
            let highest = Values::F64(vec![x, -100.0 * x, 7.0, 7.0, 0.0, 0.0]);
            f.put(&high("Cross Sections/Maximum Flow"), &[3, 2], highest);
            f
        };
        let c = both(&of(a), &of(b));
        [HighestFlow, Flow].map(|q| {
            let row = row(&c, q, &Kind::CrossSections);
            differences(row).largest.as_ref().unwrap().tolerance
        })
    };
    // The largest difference is at the second section, so it is counted against its own flow.
    assert_eq!(tolerance(100.0, 104.0), [104.0, 104.0]);
    assert_eq!(tolerance(104.0, 100.0), [104.0, 104.0], "in either file");
    assert_eq!(tolerance(0.0, 0.0), [0.1, 0.1]);
    assert_eq!(tolerance(0.0, 5.0), [5.0, 5.0], "zero in one");
}

/// A river with two reference lines, and no boundary line that speaks of a 2D area.
fn with_reference_lines(end: &str) -> File {
    let mut f = river(&TIMES, end, &[[0.0; 2]; 4]);
    add_lines(&mut f, ["North", "South"]);
    let other = |path: &str| !path.contains("Boundary Condition");
    f.tables.retain(|path, _| other(path));
    f.attributes.retain(|(path, _), _| other(path));
    f
}

#[test]
fn an_outflow_counts_with_its_size() {
    let end = "02Jan2024 01:00:00";
    let of = |low: f64| {
        let mut f = with_reference_lines(end);
        let flows = vec![low, 0.0, -3000.0, 0.0, -10.0, 0.0, 0.0, 0.0];
        f.put(&time("Reference Lines/Flow"), &[4, 2], Values::F64(flows));
        f
    };
    let c = both(&of(-5000.0), &of(-4951.0));
    let line = Kind::ReferenceLines;
    for quantity in [HighestFlow, Flow] {
        let row = row(&c, quantity, &line);
        let most = differences(row).largest.as_ref().unwrap();
        assert_eq!((most.values, most.tolerance), ([-5000.0, -4951.0], 50.0));
        assert_eq!((most.difference, row.word), (49.0, Some(WithinTolerance)));
    }
}

#[test]
fn the_earliest_of_several_highest_flows_counts() {
    let end = "02Jan2024 01:00:00";
    let of = |flows: [f64; 4]| {
        let mut f = with_reference_lines(end);
        let both = flows.iter().flat_map(|x| [*x, 1.0]).collect();
        f.put(&time("Reference Lines/Flow"), &[4, 2], Values::F64(both));
        f
    };
    // In the first the highest comes at 23:00 and again at 01:00, with the other sign.
    let c = both(&of([0.0, 7.0, 0.0, -7.0]), &of([f64::NAN, 0.0, 0.0, -7.0]));
    let highest = row(&c, HighestFlow, &Kind::ReferenceLines);
    let most = differences(highest).largest.as_ref().unwrap();
    assert_eq!(
        (most.values, &most.place),
        ([7.0, -7.0], &named(&["North", "Bridge"]))
    );
    let times = most.times.map(|t| t.unwrap().to_string());
    assert_eq!(times, ["2024-01-01 23:00:00", "2024-01-02 01:00:00"]);
}

/// Two runs of the same time, of which one writes twice as often and sees a wave in between.
#[test]
fn a_wave_between_two_times_of_the_other_file_is_not_overlooked() {
    let end = "02Jan2024 01:00:00";
    let more = [
        TIMES[0],
        "01JAN2024 22:30:00:000",
        TIMES[1],
        "01JAN2024 23:30:00:000",
        TIMES[2],
        "02JAN2024 00:30:00:000",
        TIMES[3],
    ];
    let of = |times: &[&str], wave: f64, late: f64| {
        let flow = |t: usize| match t {
            1 if times.len() == 7 => wave,
            _ => 100.0,
        };
        let sections: Vec<_> = (0..times.len()).map(|t| [flow(t), 5.0]).collect();
        let mut f = river(times, end, &sections);
        for area in ["North", "South"] {
            add_area(&mut f, area, 10.0, [1.0; 3], [100.0; 3]);
        }
        add_lines(&mut f, ["North", "South"]);
        let lines: Vec<_> = (0..times.len())
            .flat_map(|t| [flow(t), if t + 1 == times.len() { late } else { 0.0 }])
            .collect();
        let size = [times.len(), 2];
        f.put(
            &time("Reference Lines/Flow"),
            &size,
            Values::F64(lines.clone()),
        );
        for area_of in ["North", "South"] {
            let path = time(&area(area_of, "Boundary Conditions/Inflow"));
            f.put(&path, &size, Values::F64(lines.clone()));
            // The first column is the wave.
            let columns = Values::Text(texts(&["Flow", "Stage"]));
            f.say(&path, "Columns", &[2], columns);
        }
        f
    };
    let often = of(&more, 5000.0, 0.0);
    let mut seldom = of(&TIMES, 0.0, 0.0);
    seldom.set(&time("Cross Sections/Flow"), [1, 0], 105.0);
    for (a, b, other) in [(&often, &seldom, 0), (&seldom, &often, 1)] {
        let c = both(a, b);
        for kind in [Kind::ReferenceLines, Kind::BoundaryLines] {
            let highest = row(&c, HighestFlow, &kind);
            assert_eq!(highest.word, Some(Differs), "{kind}");
            let most = differences(highest).largest.clone().unwrap();
            let mut values = [100.0; 2];
            values[other] = 5000.0;
            assert_eq!((most.values, most.tolerance), (values, 50.0));
            let when = most.times[other].unwrap().to_string();
            assert_eq!(when, "2024-01-01 22:30:00");
            // Nothing was left out of it: each file's own times count.
            assert_eq!(highest.left_out.times, [0; 2]);
            let late = row(&c, HighestFlowTime, &kind);
            let most = differences(late).largest.clone().unwrap();
            assert_eq!((most.difference.abs(), most.tolerance), (1800.0, 3600.0));
            assert_eq!(row(&c, Flow, &kind).left_out.times[other], 3);
        }
        // Five are inside 1 % of 5,000, for the sections as for the lines.
        let flow = row(&c, Flow, &Kind::CrossSections);
        let most = differences(flow).largest.clone().unwrap();
        assert_eq!((most.difference.abs(), most.tolerance), (5.0, 50.0));
        assert_eq!(flow.word, Some(WithinTolerance));
    }
    // What a run wrote after the other one had ended isn't in the time that both cover.
    let whole = of(&TIMES, 0.0, 9000.0);
    let mut short = of(&TIMES[..2], 0.0, 0.0);
    short.set(&time("Reference Lines/Flow"), [1, 1], 3.0);
    let c = both(&whole, &short);
    assert!(c.windows[1].unwrap().ended_early);
    let line = |c: &Comparison| {
        let flow = row(c, Flow, &Kind::ReferenceLines);
        let most = differences(flow).largest.clone().unwrap();
        (most.values, most.tolerance)
    };
    assert_eq!(line(&c), ([0.0, 3.0], 0.1));
    // Its first and its last time are in it.
    for at in [0, 1] {
        let mut whole = whole.clone();
        whole.set(&time("Reference Lines/Flow"), [at, 1], 500.0);
        assert_eq!(line(&both(&whole, &short)).1, 5.0);
    }
    // A file that doesn't say which time it covers has at least its values.
    let plan = |(path, name): &(String, String)| path == PLAN && name == "Simulation End Time";
    short.attributes.retain(|key, _| !plan(key));
    let c = both(&whole, &short);
    assert_eq!(c.windows[1], None);
    assert_eq!(line(&c), ([0.0, 3.0], 0.1));
}

#[test]
fn the_time_of_the_highest_flow_may_be_one_output_interval_off() {
    let end = "02Jan2024 01:00:00";
    let xs = Kind::CrossSections;
    // Hours after the start, as 32-bit days like in HEC-RAS.
    let of = |hours: f64| {
        let mut f = river(&TIMES, end, &[[0.0; 2]; 4]);
        f.set(&high("Cross Sections/Maximum Flow"), [2, 0], hours / 24.0);
        f
    };
    for (first, second, expected) in [
        (1.0, 2.0, WithinTolerance),
        (2.75, 1.75, WithinTolerance),
        (0.5, 1.499, WithinTolerance),
        (0.5, 1.501, Differs),
    ] {
        let c = both(&of(first), &of(second));
        let row = row(&c, HighestFlowTime, &xs);
        assert_eq!(
            (row.word, row.unit),
            (Some(expected), "s"),
            "{first} and {second}"
        );
        let most = differences(row).largest.as_ref().unwrap();
        assert_eq!(most.tolerance, 3600.0);
        assert!((most.difference - 3600.0 * (second - first)).abs() < 0.01);
    }
    // The longer interval counts: here every second time in one of the files.
    let [all, half] = thinned();
    for c in [both(&all, &half), both(&half, &all)] {
        let most = differences(row(&c, HighestFlowTime, &xs)).largest.clone();
        assert_eq!(most.unwrap().tolerance, 7200.0);
    }
}

#[test]
fn a_highest_flow_without_a_number_has_no_time_either() {
    let mut b = mixed();
    b.set(&high("Cross Sections/Maximum Flow"), [0, 1], f64::NAN);
    let c = both(&mixed(), &b);
    for quantity in [HighestFlow, HighestFlowTime] {
        let row = row(&c, quantity, &Kind::CrossSections);
        let d = differences(row);
        assert_eq!((d.values, d.missing, row.word), (1, [0, 1], Some(Differs)));
    }
}

/// A date before 1970 is a negative number of milliseconds, which leaves room for nonsense.
#[test]
fn a_time_beyond_all_dates_is_no_time() {
    let of = |days: f64| {
        let times = ["02JAN1900 00:00:00:000", "02JAN1900 01:00:00:000"];
        let mut f = empty(
            "US Customary",
            &times,
            "02Jan1900 00:00:00",
            "02Jan1900 01:00:00",
        );
        add_sections(&mut f, &["1000", "900"]);
        let highest = Values::F64(vec![1010.0, 2010.0, days, 0.0]);
        f.put(&high("Cross Sections/Maximum Flow"), &[2, 2], highest);
        f
    };
    for nonsense in [1e300, -1e300, 1e12, -1e12, f64::INFINITY] {
        let c = both(&of(0.0), &of(nonsense));
        let row = row(&c, HighestFlowTime, &Kind::CrossSections);
        let d = differences(row);
        assert_eq!((d.values, d.missing), (1, [0, 1]), "{nonsense}");
        assert_eq!(d.largest.as_ref().unwrap().difference, 0.0);
    }
}

/// HEC-RAS keeps the time of a highest value as days in 32 bits, 0.02 s apart after three days.
#[test]
fn a_time_rounded_in_the_file_is_not_a_later_time() {
    let xs = Kind::CrossSections;
    let day = |d: u32, h: u32, m: u32| format!("{d:02}JAN2024 {h:02}:{m:02}:00:000");
    let times: Vec<_> = (0..6 * 288)
        .map(|i| day(1 + i / 288, i / 12 % 24, i % 12 * 5))
        .collect();
    let times: Vec<_> = times.iter().map(String::as_str).collect();
    let of = |minutes: f64| {
        let mut f = empty(
            "US Customary",
            &times,
            "01Jan2024 00:00:00",
            "06Jan2024 23:55:00",
        );
        add_sections(&mut f, &["1000", "900"]);
        f.set(
            &high("Cross Sections/Maximum Flow"),
            [2, 0],
            minutes / 1440.0,
        );
        f
    };
    for (first, second) in [(7001.0, 7006.0), (5003.0, 4998.0), (8000.0, 8005.0)] {
        let c = both(&of(first), &of(second));
        let row = row(&c, HighestFlowTime, &xs);
        assert_eq!(row.word, Some(WithinTolerance), "{first} and {second}");
        assert_eq!(largest(row).2, [first * 60.0, second * 60.0]);
    }
}

#[test]
fn another_tolerance_changes_the_counts_and_no_difference() {
    let (a, mut b) = (mixed(), mixed());
    b.set(&time(&area("North", LEVEL)), [1, 2], 13.5);
    b.set(&time(&area("North", SPEED)), [1, 2], -1.5);
    b.set(&time("Cross Sections/Flow"), [1, 0], 1101.0);
    b.set(&high("Cross Sections/Maximum Flow"), [2, 0], 0.0);
    let wide = Settings {
        water_surface: 0.25,
        velocity: 0.5,
        flow_share: 0.1,
        flow_least: 1.0,
        highest_flow_time: Some(7200.0),
        wet_depth: 0.1,
    };
    let narrow = both(&a, &b);
    let wider = tried(&a, &b, Some(wide)).unwrap();
    assert_eq!(
        (narrow.settings, wider.settings),
        (Settings::of("ft"), wide)
    );
    let mut changed = 0;
    for (x, y) in narrow.rows.iter().zip(&wider.rows) {
        let (Some(Numbers::Differences(p)), Some(Numbers::Differences(q))) =
            (&x.numbers, &y.numbers)
        else {
            continue;
        };
        assert_ne!(x.tolerance, y.tolerance, "it stands beside the numbers");
        assert_eq!(
            (p.values, p.equal, p.mean, p.size_99),
            (q.values, q.equal, q.mean, q.size_99)
        );
        let of = |d: &Differences| d.largest.as_ref().map(|l| (l.place.clone(), l.difference));
        assert_eq!(of(p), of(q));
        if p.outside > 0 {
            changed += 1;
            assert_eq!((q.outside, q.inside), (0, p.inside + p.outside));
            assert_eq!((x.word, y.word), (Some(Differs), Some(WithinTolerance)));
        }
    }
    assert_eq!(changed, 4);
}

#[test]
fn another_wet_depth_counts_again() {
    let f = shallow(0.5);
    let deep = Settings {
        wet_depth: 0.75,
        ..Settings::of("ft")
    };
    let c = tried(&f, &f, Some(deep)).unwrap();
    let d = |c: &Comparison| {
        let d = differences(row(c, Velocity, &faces("Area")));
        (d.values, d.too_shallow)
    };
    assert_eq!((d(&both(&f, &f)), d(&c)), ((16, 0), (8, 8)));
    assert_eq!(row(&c, Velocity, &faces("Area")).wet_depth, Some(0.75));
    let wet = |c: &Comparison| flooded(c, "Area").in_both.number;
    assert_eq!((wet(&both(&f, &f)), wet(&c)), (3, 1));
}

#[test]
fn feet_and_metres_are_not_compared() {
    let of = |unit: &str| {
        let mut f = mixed();
        f.say("", "Units System", &[], Values::Text(texts(&[unit])));
        f
    };
    let why = tried(&of("US Customary"), &of("SI Units"), None).unwrap_err();
    assert!(why.contains("feet") && why.contains("metres"), "{why}");
    let why = tried(&of("US Customary"), &of("Fathoms"), None).unwrap_err();
    assert!(why.contains("isn't known"), "{why}");
}

#[test]
fn a_model_in_metres_shows_metres_everywhere() {
    let mut f = mixed();
    f.say("", "Units System", &[], Values::Text(texts(&["SI Units"])));
    let c = both(&f, &f);
    assert_eq!((c.unit, c.settings.wet_depth), ("m", 0.03));
    for r in &c.rows {
        let expected = match r.quantity {
            HighestWaterSurface | WaterSurface => "m",
            HighestVelocity | Velocity => "m/s",
            Quantity::FloodedCells => "m²",
            HighestFlow | Flow => "m³/s",
            HighestFlowTime => "s",
            VolumeError => "",
        };
        assert_eq!(r.unit, expected, "{} of {}", r.quantity, r.kind);
    }
    assert_eq!(row(&c, Velocity, &faces("North")).wet_depth, Some(0.03));
}

// 2.7: words

#[test]
fn a_row_says_differs_when_all_numbers_are_missing_on_one_side() {
    let mut b = pure([1.0; 3]);
    let path = high(&area("Area", HIGHEST_LEVEL));
    (0..3).for_each(|cell| b.set(&path, [0, cell], f64::NAN));
    let c = both(&pure([1.0; 3]), &b);
    let row = row(&c, HighestWaterSurface, &cells("Area"));
    assert_eq!(
        (differences(row).values, differences(row).missing),
        (0, [0, 3])
    );
    assert_eq!(row.word, Some(Differs));
    // No cell has a number in both, so nothing can be said about a flood.
    assert_eq!(
        word(&c, Quantity::FloodedCells, &cells("Area")),
        Some(NotCompared)
    );
    assert_eq!(flooded(&c, "Area").missing, [0, 3]);
}

#[test]
fn every_row_that_is_not_compared_says_why() {
    let mut other = mixed();
    other.set(&mesh("North", "Cells Surface Area"), [0, 0], 1.0);
    other.remove(&time("Cross Sections/Flow"));
    for c in [
        both(&mixed(), &other),
        both(&pure([0.0; 3]), &pure([0.0; 3])),
    ] {
        for r in c.rows {
            if r.word == Some(NotCompared) || r.numbers.is_none() {
                assert!(!reason(&r).is_empty(), "{} of {}", r.quantity, r.kind);
            }
        }
    }
}

#[test]
fn there_is_no_word_for_the_whole_comparison() {
    let said = format!("{:?}", both(&mixed(), &mixed()));
    let words = Quantity::VolumeError.to_string() + &Identical.to_string();
    for never in ["validated", "Validated", "L1", "L2"] {
        assert!(!said.contains(never) && !words.contains(never), "{never}");
    }
    // The words are only in rows, one each, and the volume errors have none.
    let words = said.matches("word: Some(").count();
    assert_eq!((words, said.matches("word: None").count()), (25, 3));
}

// 2.13: how it runs, and what it refuses

#[test]
fn it_says_how_far_it_is_and_can_be_stopped() {
    let files = written(&mixed(), &mixed());
    let [a, b] = &files.0;
    let told = RefCell::new(Vec::new());
    let go = AtomicBool::new(false);
    let c = compare(a, b, None, &go, &|done| told.borrow_mut().push(done));
    assert!(c.unwrap().is_some());
    let told = told.into_inner();
    assert!(told.len() > 10 && told.is_sorted(), "{told:?}");
    assert!(told[0] < 0.5 && told.last() == Some(&1.0), "{told:?}");
    // Stopped at any word from it, it says nothing more.
    for at in 1..=told.len() - 1 {
        go.store(false, Ordering::Relaxed);
        let count = AtomicUsize::new(0);
        let c = compare(a, b, None, &go, &|_| {
            if count.fetch_add(1, Ordering::Relaxed) + 1 == at {
                go.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!((c, count.into_inner()), (Ok(None), at));
    }
    // Stopped before it began, it says nothing at all.
    go.store(true, Ordering::Relaxed);
    let c = compare(a, b, None, &go, &|_| panic!("it was stopped"));
    assert_eq!(c, Ok(None));
}

/// Such tables were made in the reviews, and by programs that stopped halfway.
#[test]
fn a_table_of_highest_values_needs_values_and_may_lack_their_times() {
    let xs = Kind::CrossSections;
    for (rows, all) in [(0, vec![]), (1, vec![1010.0, 2010.0])] {
        let mut b = mixed();
        b.put(
            &high("Cross Sections/Maximum Flow"),
            &[rows, 2],
            Values::F32(all),
        );
        let c = both(&mixed(), &b);
        let [flow, when] = [HighestFlow, HighestFlowTime].map(|q| row(&c, q, &xs));
        if rows == 0 {
            for row in [flow, when] {
                assert_eq!((&row.numbers, row.word), (&None, Some(NotCompared)));
                assert!(reason(row).contains("second result"), "{}", reason(row));
            }
            continue;
        }
        // The only row holds flows, which aren't days.
        assert_eq!(flow.word, Some(Identical));
        let most = differences(flow).largest.as_ref().unwrap();
        assert_eq!((most.times[0].is_some(), most.times[1]), (true, None));
        let d = differences(when);
        assert_eq!((d.values, d.missing, when.word), (0, [0, 2], Some(Differs)));
    }
    // The same for a 2D area.
    let mut b = mixed();
    for (name, all) in [
        (HIGHEST_LEVEL, vec![12.0; 5]),
        (HIGHEST_SPEED, vec![3.0; 4]),
    ] {
        let size = [1, all.len()];
        b.put(&high(&area("North", name)), &size, Values::F32(all));
    }
    let c = both(&mixed(), &b);
    for row in [
        row(&c, HighestWaterSurface, &cells("North")),
        row(&c, HighestVelocity, &faces("North")),
    ] {
        let most = differences(row).largest.as_ref().unwrap();
        assert_eq!((most.times[0].is_some(), most.times[1]), (true, None));
    }
}

#[test]
fn a_table_of_another_size_says_which_it_should_have() {
    let level = |of: fn(&str) -> String, name| of(&area("North", name));
    for (path, size, why) in [
        (
            level(high, HIGHEST_LEVEL),
            [2, 4],
            "4 columns instead of 5 or 3",
        ),
        (level(high, HIGHEST_SPEED), [2, 3], "3 columns instead of 4"),
        (level(time, LEVEL), [4, 4], "4 columns instead of 5 or 3"),
        (level(time, LEVEL), [3, 5], "3 times instead of 4"),
        (level(time, SPEED), [5, 4], "5 times instead of 4"),
        (
            high("Cross Sections/Maximum Flow"),
            [2, 3],
            "3 columns instead of 2",
        ),
        (
            time("Cross Sections/Flow"),
            [4, 1],
            "1 columns instead of 2",
        ),
        (time("Reference Lines/Flow"), [8, 2], "8 times instead of 4"),
    ] {
        let mut b = mixed();
        b.put(&path, &size, Values::F32(vec![1.0; size[0] * size[1]]));
        let c = both(&mixed(), &b);
        let mut rows = c.rows.iter().filter(|r| r.word == Some(NotCompared));
        assert!(rows.any(|r| reason(r).contains(why)), "{path}: {why}");
    }
}

#[test]
fn a_file_without_results_is_refused() {
    let mut none = mixed();
    none.tables.retain(|path, _| !path.starts_with("Results"));
    none.attributes.retain(|k, _| !k.0.starts_with("Results"));
    let why = tried(&mixed(), &none, None).unwrap_err();
    assert!(why.contains("no unsteady results"), "{why}");
    let mut bare = mixed();
    bare.tables.retain(|path, _| !path.starts_with("Geometry"));
    let why = tried(&mixed(), &bare, None).unwrap_err();
    assert!(why.contains("geometry"), "{why}");
}

#[test]
fn a_file_that_is_cut_off_is_not_compared_in_part() {
    let files = written(&mixed(), &mixed());
    let go = AtomicBool::new(false);
    let found = || compare(&files.0[0], &files.0[1], None, &go, &|_| {});
    assert!(found().is_ok());
    // It says at its beginning how long it is. That is a byte more than what is there.
    let mut bytes = std::fs::read(&files.0[1]).unwrap();
    let long = bytes.len() as u64 + 1;
    bytes[40..48].copy_from_slice(&long.to_le_bytes());
    std::fs::write(&files.0[1], bytes).unwrap();
    let why = found().unwrap_err().reason;
    assert!(why.ends_with("is cut off or still being written."), "{why}");
    assert!(why.starts_with(&files.0[1].display().to_string()), "{why}");
}

/// The newer versions of the format say so at the beginning of the file.
#[test]
fn a_file_that_a_program_has_open_is_not_compared() {
    let files = written(&mixed(), &mixed());
    let go = AtomicBool::new(false);
    let found = |first: u8, second: u8| {
        for (path, open) in files.0.iter().zip([first, second]) {
            std::fs::write(path, mixed().newer(open)).unwrap();
        }
        compare(&files.0[0], &files.0[1], None, &go, &|_| {})
    };
    let c = found(0, 0).unwrap().unwrap();
    assert!(not_identical(&c).is_empty());
    for open in [hdf::OPEN, 1, 4] {
        for (first, second) in [(open, 0), (0, open)] {
            let why = found(first, second).unwrap_err().reason;
            assert!(why.ends_with("is cut off or still being written."), "{why}");
        }
    }
}

/// The older versions of the format, which HEC-RAS writes, don't say whether it goes on writing.
#[test]
fn a_file_that_changes_while_it_is_compared_is_refused() {
    use std::io::Write;
    for file in [0, 1] {
        let files = written(&mixed(), &mixed());
        let go = AtomicBool::new(false);
        let once = AtomicBool::new(false);
        let found = compare(&files.0[0], &files.0[1], None, &go, &|_| {
            if !once.swap(true, Ordering::Relaxed) {
                let more = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&files.0[file]);
                more.unwrap().write_all(b"more").unwrap();
            }
        });
        let why = found.unwrap_err().reason;
        let name = files.0[file].display().to_string();
        assert_eq!(why, format!("{name} changed while it was compared."));
    }
}

#[test]
fn a_file_that_does_not_say_its_times_keeps_its_rows() {
    let mut b = mixed();
    b.remove(&time(STAMPS));
    let c = both(&mixed(), &b);
    assert_eq!(c.windows[1], None);
    for r in &c.rows {
        assert_eq!(r.numbers, None, "{} of {}", r.quantity, r.kind);
        assert!(reason(r).contains("second result"), "{}", reason(r));
    }
    // The same for times of which one comes twice.
    let mut times = TIMES;
    times[2] = times[1];
    let b = on(&times, "01Jan2024 22:00:00", "02Jan2024 01:00:00");
    let c = both(&b, &mixed());
    let flow = row(&c, Flow, &Kind::CrossSections);
    assert_eq!((&flow.numbers, flow.word), (&None, Some(NotCompared)));
    assert!(reason(flow).contains("first result"), "{}", reason(flow));
    // And for a run that stopped before it wrote anything.
    let mut b = mixed();
    b.put(&time("Time"), &[4], Values::F64(vec![0.0; 4]));
    b.say(
        &time("Time"),
        "Number of actual Time Steps",
        &[1],
        Values::I32(vec![0]),
    );
    let c = both(&mixed(), &b);
    let flow = row(&c, Flow, &Kind::CrossSections);
    assert_eq!((&flow.numbers, c.windows[1]), (&None, None));
    assert!(
        reason(flow).contains("no output time was written"),
        "{}",
        reason(flow)
    );
}

// Files that don't agree with themselves

#[test]
fn the_number_of_times_written_counts_whatever_its_type() {
    let times = |values: Values, size: &[usize]| {
        let mut f = mixed();
        f.put(&time("Time"), &[4], Values::F64(vec![0.0; 4]));
        f.say(&time("Time"), "Number of actual Time Steps", size, values);
        // What was never written looks like this.
        f.set(&time("Cross Sections/Flow"), [3, 0], 0.0);
        f
    };
    let xs = Kind::CrossSections;
    for wide in [1, 2, 4, 8] {
        for signed in [true, false] {
            let what = format!("{wide} bytes, with a sign: {signed}");
            let b = times(Values::Whole(wide, signed, vec![3]), &[1]);
            let c = both(&mixed(), &b);
            assert!(c.windows[1].unwrap().ended_early, "{what}");
            let flow = row(&c, Flow, &xs);
            assert_eq!(flow.left_out.times, [1, 0], "{what}");
            let d = differences(flow);
            assert_eq!((d.values, d.equal), (6, 6), "{what}");
        }
    }
    // More than there are, fewer than none, two different ones, or no whole number at all.
    let nine = Values::Whole(4, true, vec![9]);
    for (values, size) in [
        (nine, 1),
        (Values::Whole(4, false, vec![5]), 1),
        (Values::Whole(4, true, vec![-1]), 1),
        (Values::Whole(4, true, vec![3, 4]), 2),
        (Values::F64(vec![3.0]), 1),
        (Values::Text(texts(&["3"])), 1),
    ] {
        let what = format!("{values:?}");
        let c = both(&mixed(), &times(values, &[size]));
        assert_eq!(c.windows[1], None, "{what}");
        for r in &c.rows {
            assert_eq!(r.numbers, None, "{what}: {} of {}", r.quantity, r.kind);
            assert!(reason(r).contains("second result"), "{}", reason(r));
        }
        let flow = row(&c, Flow, &xs);
        assert!(reason(flow).contains("how many"), "{}", reason(flow));
    }
}

/// As many numbers as expected, but with times and columns exchanged.
#[test]
fn a_boundary_table_turned_on_its_side_is_refused() {
    let mut b = mixed();
    let path = time(&area("South", "Boundary Conditions/Inflow"));
    b.table(&path).size = vec![2, 4];
    let bounds = Kind::BoundaryLines;
    for c in [both(&mixed(), &b), both(&b, &b)] {
        for quantity in [HighestFlow, HighestFlowTime, Flow] {
            let row = row(&c, quantity, &bounds);
            assert_eq!((&row.numbers, row.word), (&None, Some(NotCompared)));
            assert!(reason(row).contains("Inflow"), "{}", reason(row));
        }
        let rest = not_identical(&c);
        assert!(rest.iter().all(|r| r.1 == bounds), "{rest:?}");
    }
    for size in [vec![8], vec![4, 1, 2]] {
        b.table(&path).size = size;
        assert_eq!(word(&both(&mixed(), &b), Flow, &bounds), Some(NotCompared));
    }
    // Three names for two columns.
    let mut b = mixed();
    let names = Values::Text(texts(&["Stage", "Flow", "Flow"]));
    b.say(&path, "Columns", &[3], names);
    assert_eq!(word(&both(&mixed(), &b), Flow, &bounds), Some(NotCompared));
}

#[test]
fn a_table_of_impossible_size_is_refused() {
    let bad = |path: &str, size: &[usize]| {
        let mut f = pure([1.0; 3]);
        f.put(path, size, Values::F32(vec![]));
        f.cut(path, &vec![1; size.len()], &[]);
        f
    };
    let good = pure([1.0; 3]);
    let level = time(&area("Area", LEVEL));
    let highest = high(&area("Area", HIGHEST_LEVEL));
    let ground = mesh("Area", "Cells Minimum Elevation");
    let corners = mesh("Area", "FacePoints Coordinate");
    for (path, size) in [
        (&level, vec![4, 1 << 62]),
        (&level, vec![1 << 62, 4]),
        (&highest, vec![2, 1 << 62]),
        (&highest, vec![1 << 40, 5]),
        (&ground, vec![1 << 62]),
        (&corners, vec![1 << 62, 2]),
        (&corners, vec![1 << 63, 2]),
        (&time(STAMPS), vec![1 << 40]),
    ] {
        let b = bad(path, &size);
        for c in [both(&good, &b), both(&b, &good), both(&b, &b)] {
            let r = c.rows.iter().find(|r| r.word == Some(NotCompared));
            let r = r.unwrap_or_else(|| panic!("{path} {size:?} was compared"));
            assert!(!reason(r).is_empty());
        }
    }
    // One that could be, and isn't read, because nothing else in the file is as large.
    let sizes = [
        ("Cells Face and Orientation Info", "more than this program"),
        ("Faces Cell Indexes", "more than this program"),
        ("FacePoints Coordinate", "4 faces have only 8 ends"),
        ("Faces FacePoint Indexes", "instead of 4"),
    ];
    for (name, why) in sizes {
        let mut b = bad(&mesh("Area", name), &[54_000_000_000_000, 2]);
        if name != "FacePoints Coordinate" {
            let path = mesh("Area", name);
            b.table(&path).values = Values::I32(vec![]);
        }
        for c in [both(&good, &b), both(&b, &good), both(&b, &b)] {
            let said = reason(row(&c, WaterSurface, &cells("Area")));
            assert!(said.contains(why), "{name}: {said}");
            assert!(said.contains("54000000000000"), "{name}: {said}");
        }
    }
    // The times have rows and columns.
    let mut b = pure([1.0; 3]);
    b.put(&time(STAMPS), &[2, 2], Values::Text(texts(&TIMES)));
    let c = both(&good, &b);
    let why = reason(row(&c, WaterSurface, &cells("Area")));
    assert!(why.contains("is no list"), "{why}");
}

/// How a table is cut up in the file is up to the program that writes it.
#[test]
fn how_the_tables_are_cut_up_changes_no_number() {
    let (a, mut b) = (mixed(), mixed());
    b.set(&time(&area("North", LEVEL)), [1, 2], 13.75);
    b.set(&time(&area("South", SPEED)), [2, 3], -4.0);
    b.set(&time("Cross Sections/Flow"), [0, 0], 1100.0);
    b.set(&high("Cross Sections/Maximum Flow"), [0, 1], 0.0);
    // As large as the other, but later and at another place.
    b.set(&time(&area("North", LEVEL)), [3, 1], 13.25);
    let plain = both(&a, &b);
    let cut = |f: &File, rows: usize, columns: usize| {
        let mut f = f.clone();
        let paths: Vec<_> = f.tables.keys().cloned().collect();
        for path in paths {
            let table = f.table(&path);
            let numbers = matches!(
                table.values,
                Values::F32(_) | Values::F64(_) | Values::I32(_)
            );
            if numbers {
                let size = table.size.clone();
                let of = |i: usize, n: usize| n.clamp(1, size[i]);
                let chunk = match size.len() {
                    1 => vec![of(0, rows)],
                    _ => vec![of(0, rows), of(1, columns)],
                };
                f.cut(&path, &chunk, &[]);
            }
        }
        f
    };
    for (rows, columns) in [(1, 99), (99, 1), (99, 99), (1, 1), (3, 2), (2, 3)] {
        for (x, y) in [
            (cut(&a, rows, columns), cut(&b, rows, columns)),
            (cut(&a, rows, columns), cut(&b, columns, rows)),
            (a.clone(), cut(&b, rows, columns)),
        ] {
            assert_eq!(both(&x, &y).rows, plain.rows, "{rows} by {columns}");
        }
    }
}

/// A run that broke off leaves room for its times, which reads as zeros.
#[test]
fn what_was_never_written_is_missing_and_not_zero() {
    let level = time(&area("Area", LEVEL));
    let good = pure([1.0; 3]);
    let with = |chunk: &[usize], unwritten: &[usize]| {
        let mut f = pure([1.0; 3]);
        f.cut(&level, chunk, unwritten);
        f
    };
    let kind = cells("Area");
    // Two of four times, then cells 1 to 3 at the times 2 and 3, then all there is.
    for (chunk, unwritten, cells_gone) in [
        ([1, 5], vec![2, 3], 6),
        ([2, 2], vec![4], 2),
        ([4, 5], vec![0], 12),
    ] {
        let half = with(&chunk, &unwritten);
        for (a, b, file) in [(&good, &half, 1), (&half, &good, 0)] {
            let c = both(a, b);
            let row = row(&c, WaterSurface, &kind);
            let d = differences(row);
            let mut missing = [0; 2];
            missing[file] = cells_gone;
            assert_eq!((d.missing, d.outside), (missing, 0), "{chunk:?}");
            assert_eq!((d.equal, d.dry_in_both), (12 - cells_gone, 0));
            assert_eq!(row.word, Some(Differs));
        }
        let c = both(&half, &half);
        let d = differences(row(&c, WaterSurface, &kind));
        assert_eq!((d.missing_in_both, d.dry_in_both), (cells_gone, 0));
        // The velocities were written, but nobody knows whether there was water.
        let speeds = differences(row(&c, Velocity, &faces("Area")));
        assert_eq!(speeds.missing, [0; 2]);
        if cells_gone == 12 {
            // Without any water surface nobody can say how deep it is.
            let why = "At every face the water is at most 0.1 ft deep in both results, or a cell beside it has no \
                       water surface.";
            assert_eq!(reason(row(&c, Velocity, &faces("Area"))), why);
        }
    }
    // The same for what a mesh is made of.
    let mut b = pure([1.0; 3]);
    b.cut(&mesh("Area", "Cells Minimum Elevation"), &[2], &[0]);
    let c = both(&good, &b);
    assert_eq!(word(&c, WaterSurface, &kind), Some(NotCompared));
    let mut b = pure([1.0; 3]);
    b.cut(&mesh("Area", "FacePoints Coordinate"), &[1, 2], &[0]);
    for c in [both(&good, &b), both(&b, &b)] {
        assert_eq!(word(&c, WaterSurface, &kind), Some(NotCompared));
    }
}

/// HEC-RAS 6.6 leaves such tables in one piece: named, with a size, and with no place in the file.
#[test]
fn a_table_in_one_piece_that_was_never_written_is_missing_and_not_zero() {
    let (n, s) = (cells("North"), faces("North"));
    let (sections, ponds) = (Kind::CrossSections, Kind::StorageAreas);
    let (lines, bounds) = (Kind::ReferenceLines, Kind::BoundaryLines);
    let inflow = time(&area("North", "Boundary Conditions/Inflow"));
    let highest = high(&area("North", HIGHEST_LEVEL));
    for (path, quantity, kind, numbers) in [
        (time(&area("North", LEVEL)), WaterSurface, &n, 12),
        (highest, HighestWaterSurface, &n, 3),
        (time(&area("North", SPEED)), Velocity, &s, 16),
        (high(&area("North", HIGHEST_SPEED)), HighestVelocity, &s, 4),
        (time("Cross Sections/Flow"), Flow, &sections, 8),
        (
            high("Cross Sections/Maximum Flow"),
            HighestFlow,
            &sections,
            2,
        ),
        (time("Storage Areas/Water Surface"), WaterSurface, &ponds, 8),
        (time("Reference Lines/Flow"), Flow, &lines, 8),
        (inflow, Flow, &bounds, 4),
    ] {
        let mut less = mixed();
        less.table(&path).unwritten = true;
        for file in [0, 1] {
            let c = match file {
                0 => both(&less, &mixed()),
                _ => both(&mixed(), &less),
            };
            let row = row(&c, quantity, kind);
            let mut missing = [0; 2];
            missing[file] = numbers;
            let d = differences(row);
            assert_eq!((d.missing, d.outside), (missing, 0), "{path}");
            assert_eq!(row.word, Some(Differs), "{path}");
            assert!(row.lacks.iter().all(|l| l.file == file), "{path}");
            assert!(!row.lacks.is_empty(), "{path}");
        }
        let c = both(&less, &less);
        let d = differences(row(&c, quantity, kind));
        assert_eq!((d.missing_in_both, d.missing), (numbers, [0; 2]), "{path}");
    }
    // What a mesh is made of, the names and the times.
    for path in [
        mesh("North", "Cells Face and Orientation Info"),
        mesh("North", "Faces Cell Indexes"),
        mesh("North", "Cells Minimum Elevation"),
        "Geometry/2D Flow Areas/Attributes".into(),
        time(STAMPS),
    ] {
        let mut less = mixed();
        let names = Values::Columns(vec![("Name", texts(&["North", "South"]))]);
        less.put("Geometry/2D Flow Areas/Attributes", &[2], names);
        less.table(&path).unwritten = true;
        for c in [both(&less, &less), both(&mixed(), &less)] {
            assert_eq!(word(&c, WaterSurface, &n), Some(NotCompared), "{path}");
        }
    }
}

#[test]
fn a_velocity_that_cannot_be_read_leaves_the_water_surface() {
    let mut b = pure([1.0; 3]);
    b.set(&time(&area("Area", LEVEL)), [1, 2], 111.5);
    b.set(&high(&area("Area", HIGHEST_LEVEL)), [0, 2], 111.5);
    let speeds = [
        (time(&area("Area", SPEED)), 4, 3),
        (high(&area("Area", HIGHEST_SPEED)), 2, 0),
    ];
    // All of them of the wrong type, or only one row out of reach.
    let mut lost = b.clone();
    for (path, rows, row) in &speeds {
        b.put(path, &[*rows, 4], Values::I32(vec![1; 4 * rows]));
        lost.lose(path, &[1, 4], *row);
    }
    for b in [b, lost] {
        let c = both(&pure([1.0; 3]), &b);
        for quantity in [HighestWaterSurface, WaterSurface] {
            let row = row(&c, quantity, &cells("Area"));
            assert_eq!(row.word, Some(Differs), "{quantity}");
            assert!(largest(row).2[1] == 111.5);
        }
        for quantity in [HighestVelocity, Velocity] {
            let row = row(&c, quantity, &faces("Area"));
            assert_eq!((&row.numbers, row.word), (&None, Some(NotCompared)));
            assert!(reason(row).contains("Velocity"), "{}", reason(row));
        }
    }
}

#[test]
fn places_that_a_file_names_only_by_half_are_not_absent() {
    let gone = |c: &Comparison, kind: &Kind| {
        assert!(c.not_in_model.is_empty(), "{:?}", c.not_in_model);
        let rows: Vec<_> = c.rows.iter().filter(|r| r.kind == *kind).collect();
        assert!(!rows.is_empty(), "no row of {kind}");
        for r in rows {
            assert_eq!((&r.numbers, r.word), (&None, Some(NotCompared)), "{kind}");
            assert!(!reason(r).contains("not in this model"), "{}", reason(r));
        }
    };
    // The names of the storage areas have another heading.
    let mut bad = mixed();
    let names = Values::Columns(vec![("Other", texts(&["Pond", "Lake"]))]);
    bad.put("Geometry/Storage Areas/Attributes", &[2], names);
    for c in [both(&bad, &bad), both(&mixed(), &bad), both(&bad, &mixed())] {
        gone(&c, &Kind::StorageAreas);
    }
    // Results over time of places that the geometry doesn't name.
    for (path, kind) in [
        ("Geometry/Storage Areas/Attributes", Kind::StorageAreas),
        ("Geometry/Cross Sections/Attributes", Kind::CrossSections),
        (
            "Geometry/Boundary Condition Lines/Attributes",
            Kind::BoundaryLines,
        ),
    ] {
        let mut bad = mixed();
        bad.remove(path);
        for c in [both(&bad, &bad), both(&mixed(), &bad)] {
            gone(&c, &kind);
        }
    }
    // Flows of reference lines, and no name for them anywhere.
    let mut bad = mixed();
    bad.remove(&time("Reference Lines/Name"));
    bad.tables
        .remove("Geometry/Reference Lines/Attributes")
        .unwrap();
    for c in [both(&bad, &bad), both(&mixed(), &bad)] {
        gone(&c, &Kind::ReferenceLines);
    }
    // A 2D area that only the results speak of, or only the list of the areas.
    let mut results = mixed();
    let other = |path: &str| !path.starts_with(&mesh("South", ""));
    results.tables.retain(|path, _| other(path));
    let mut list = mixed();
    list.tables.retain(|path, _| !path.contains("/South"));
    list.attributes
        .retain(|(path, _), _| !path.contains("/South"));
    let names = Values::Columns(vec![("Name", texts(&["North", "South"]))]);
    list.put("Geometry/2D Flow Areas/Attributes", &[2], names);
    for bad in [&results, &list] {
        for c in [both(bad, bad), both(&mixed(), bad)] {
            gone(&c, &cells("South"));
        }
    }
    // Smaller files can be without what is written over time, and keep the highest values.
    let mut highest = mixed();
    highest
        .tables
        .retain(|path, _| other(path) && !path.starts_with(&time("2D Flow Areas/South")));
    let south = time("2D Flow Areas/South");
    highest
        .attributes
        .retain(|(path, _), _| !path.starts_with(&south));
    highest.remove("Geometry/Storage Areas/Attributes");
    highest.remove(&time("Storage Areas/Water Surface"));
    for c in [both(&highest, &highest), both(&mixed(), &highest)] {
        gone(&c, &cells("South"));
        gone(&c, &Kind::StorageAreas);
    }
    let mut lateral = mixed();
    let path = high("Lateral Structures/White Upper 950/Maximum Flow");
    lateral.put(&path, &[2, 1], Values::F32(vec![1.0; 2]));
    let c = both(&mixed(), &lateral);
    assert_eq!(c.not_built, ["flow over lateral structures"]);
    // The list is damaged and there is nothing else to go by.
    let mut bad = river(&TIMES, "02Jan2024 01:00:00", &[[1.0; 2]; 4]);
    let damaged = Values::F32(vec![1.0; 2]);
    bad.put("Geometry/2D Flow Areas/Attributes", &[2], damaged);
    let why = tried(&bad, &bad, None).unwrap_err();
    assert!(why.contains("2D Flow Areas"), "{why}");
    // A 2D area without its list of cells.
    let mut bad = mixed();
    let path = mesh("South", "Cells Face and Orientation Info");
    bad.remove(&path);
    for c in [both(&bad, &bad), both(&mixed(), &bad), both(&bad, &mixed())] {
        assert!(c.not_in_model.is_empty(), "{:?}", c.not_in_model);
        for kind in [cells("South"), faces("South")] {
            gone(&c, &kind);
        }
        assert_eq!(word(&c, WaterSurface, &cells("North")), Some(Identical));
    }
}

#[test]
fn a_place_without_a_name_is_not_compared() {
    let mut f = mixed();
    let names = Values::Columns(vec![("Name", texts(&["Pond", ""]))]);
    f.put("Geometry/Storage Areas/Attributes", &[2], names);
    for (c, which) in [
        (both(&f, &f), "first result"),
        (both(&mixed(), &f), "second result"),
    ] {
        for quantity in [HighestWaterSurface, WaterSurface] {
            let row = row(&c, quantity, &Kind::StorageAreas);
            assert_eq!((&row.numbers, row.word), (&None, Some(NotCompared)));
            let why = reason(row);
            assert!(
                why.contains(which) && why.contains("without a name"),
                "{why}"
            );
        }
    }
}

/// Such a line can have any name, also that of a 2D area whose mesh is another one.
#[test]
fn a_reference_line_that_names_no_area_is_not_taken_for_one() {
    let of = |f: &mut File| {
        let columns = vec![
            ("Name", texts(&["Bridge", "North"])),
            ("SA-2D", texts(&["South", ""])),
        ];
        let path = "Geometry/Reference Lines/Attributes";
        f.put(path, &[2], Values::Columns(columns));
        let names = Values::Text(texts(&["Bridge|South", "North"]));
        f.put(&time("Reference Lines/Name"), &[2], names);
    };
    let (mut a, mut b) = (mixed(), mixed());
    of(&mut a);
    of(&mut b);
    b.set(&mesh("North", "Cells Minimum Elevation"), [1, 0], 9.0);
    let c = both(&a, &b);
    assert_eq!(word(&c, WaterSurface, &cells("North")), Some(NotCompared));
    let flow = row(&c, Flow, &Kind::ReferenceLines);
    assert_eq!((differences(flow).places, flow.word), (2, Some(Identical)));
}

#[test]
fn a_run_that_ends_before_it_starts_covers_no_time() {
    let b = on(&TIMES, "02Jan2024 01:00:00", "01Jan2024 22:00:00");
    for c in [both(&mixed(), &b), both(&b, &b)] {
        assert_eq!(c.windows[1], None);
        for r in &c.rows {
            let over_time = [WaterSurface, Velocity, Flow].contains(&r.quantity);
            assert_eq!(
                r.numbers.is_some(),
                over_time,
                "{} of {}",
                r.quantity,
                r.kind
            );
            if !over_time {
                assert!(reason(r).contains("before"), "{}", reason(r));
            }
        }
    }
}

/// The largest flow out there would decide what 1 % is.
#[test]
fn times_outside_of_the_run_are_refused() {
    let flows = |last: f64| [[1000.0, 5.0], [1010.0, 5.0], [1000.0, 5.0], [last, 5.0]];
    let of = |start: &str, end: &str, last: f64| {
        let mut f = river(&TIMES, end, &flows(last));
        f.say(
            PLAN,
            "Simulation Start Time",
            &[],
            Values::Text(texts(&[start])),
        );
        f
    };
    let (start, end) = ("01Jan2024 22:00:00", "02Jan2024 01:00:00");
    let good = of(start, end, 1e6);
    assert!(not_identical(&both(&good, &good)).is_empty());
    for (start, end) in [
        (start, "02Jan2024 00:00:00"),
        ("01Jan2024 22:30:00", end),
        ("01Jan2024 12:00:00", "01Jan2024 13:00:00"),
    ] {
        let bad = of(start, end, 1e6);
        for c in [both(&bad, &bad), both(&good, &bad), both(&bad, &good)] {
            for r in c.rows.iter() {
                assert_eq!(r.numbers, None, "{} with {start} to {end}", r.quantity);
                assert!(reason(r).contains("outside of its run"), "{}", reason(r));
            }
        }
    }
}

/// It went unstable at its last step.
#[test]
fn a_run_that_failed_at_its_planned_end_ended_early() {
    let mut b = mixed();
    let says = Values::Text(texts(&["Unsteady Went Unstable"]));
    b.say("Results/Unsteady/Summary", "Solution", &[], says);
    let c = both(&mixed(), &b);
    let [a, b] = c.windows.map(Option::unwrap);
    assert_eq!((a.ended_early, b.ended_early, a.end), (false, true, b.end));
    assert_eq!(word(&c, HighestFlow, &Kind::CrossSections), Some(Identical));
}

#[test]
fn a_volume_error_without_its_unit_or_percent_says_so() {
    for (name, missing) in [
        ("Error Percent", "Error Percent"),
        ("Vol Accounting in", "unit"),
    ] {
        let mut b = mixed();
        b.attributes
            .retain(|k, _| !k.0.contains("Volume Accounting") || k.1 != name);
        let c = both(&mixed(), &b);
        for kind in [Kind::WholeModel, Kind::Area("North".into())] {
            let row = row(&c, VolumeError, &kind);
            let Some(Numbers::Volume([a, b])) = &row.numbers else {
                panic!("{row:?}");
            };
            assert!(a.percent.is_some() && b.error.is_some());
            assert_eq!(row.lacks.len(), 1);
            assert_eq!((row.lacks[0].file, row.lacks[0].why), (1, Why::Unknown));
            assert!(reason(row).contains(missing), "{}", reason(row));
        }
    }
    // HEC-RAS writes this for an area without water.
    let mut b = mixed();
    b.say(VOLUME, "Error Percent", &[], Values::F32(vec![f32::NAN]));
    let c = both(&mixed(), &b);
    let row = row(&c, VolumeError, &Kind::WholeModel);
    let why = "\"Error Percent\" of the second result is no number.";
    assert_eq!(reason(row), why);
}

/// What the reader of the file says is for somebody who wants to know more.
#[test]
fn a_reason_speaks_to_the_engineer_and_keeps_the_technical_part_apart() {
    let mut bad = mixed();
    let path = time("Cross Sections/Flow");
    bad.put(&path, &[4, 2], Values::Text(texts(&["x"; 8])));
    bad.put(
        "Geometry/Storage Areas/Attributes",
        &[2],
        Values::F32(vec![1.0; 2]),
    );
    bad.put(&time(STAMPS), &[1], Values::F32(vec![1.0]));
    let mut other = mixed();
    other.put(&path, &[4, 2], Values::Text(texts(&["x"; 8])));
    let mut details = 0;
    for c in [both(&mixed(), &bad), both(&other, &mixed())] {
        for r in &c.rows {
            for technical in [
                "Unsupported",
                "Corrupt",
                "Invalid",
                "HDF",
                "dataset",
                "dtype",
                "Results/",
                "Geometry/",
                "compound",
                "encoding",
            ] {
                assert!(!reason(r).contains(technical), "{}", reason(r));
            }
            details += usize::from(r.detail.is_some());
        }
    }
    assert!(details > 0, "nothing technical was kept");
    // The same for a file that can't be opened at all.
    let files = written(&mixed(), &mixed());
    std::fs::write(&files.0[1], b"not a result").unwrap();
    let go = AtomicBool::new(false);
    let refused = compare(&files.0[0], &files.0[1], None, &go, &|_| {}).unwrap_err();
    assert!(refused.reason.contains("can't be read"), "{refused:?}");
    assert!(refused.detail.is_some_and(|d| !refused.reason.contains(&d)));
    let mut without = mixed();
    without
        .attributes
        .retain(|(_, name), _| name != "Units System");
    let files = written(&mixed(), &without);
    let refused = compare(&files.0[0], &files.0[1], None, &go, &|_| {}).unwrap_err();
    let reason = "Whether the second result is in feet or in metres isn't known.";
    assert_eq!(refused.reason, reason);
    assert!(refused.detail.is_some());
}

/// The comparison that the window has today reads the same made-up files.
#[test]
fn the_quick_comparison_agrees() {
    let a = river(&TIMES, "02Jan2024 01:00:00", &[[1.0; 2]; 4]);
    let mut b = a.clone();
    b.set(&high("Cross Sections/Maximum Water Surface"), [0, 1], 44.0);
    let files = written(&a, &b);
    let quick = ras_gui_core::results::compare(&files.0[0], &files.0[1]).unwrap();
    let [quick] = &quick.rows[..] else {
        panic!("{:?}", quick.rows);
    };
    let c = both(&a, &b);
    let row = row(&c, HighestWaterSurface, &Kind::CrossSections);
    let (place, _, values) = largest(row);
    assert_eq!((quick.largest, values), (0.5, [43.5, 44.0]));
    assert!(quick.at.contains("900") && place.to_string().contains("900"));
    let d = differences(row);
    assert_eq!((quick.elements, quick.identical), (2, d.equal as usize));
}

#[path = "validate/solvers.rs"]
mod solvers;

#[test]
fn peaks_outside_the_run_are_refused_even_away_from_the_largest_difference() {
    for (path, kind, quantity, last) in [
        (
            area("North", HIGHEST_LEVEL),
            cells("North"),
            HighestWaterSurface,
            1,
        ),
        (
            "Cross Sections/Maximum Flow".into(),
            Kind::CrossSections,
            HighestFlow,
            2,
        ),
        (
            "Storage Areas/Maximum Water Surface".into(),
            Kind::StorageAreas,
            HighestWaterSurface,
            1,
        ),
    ] {
        let mut bad = mixed();
        bad.set(&high(&path), [last, 1], 30.0);
        let c = both(&mixed(), &bad);
        let r = row(&c, quantity, &kind);
        assert_eq!(r.word, Some(NotCompared));
        assert!(reason(r).contains("outside") && reason(r).contains("second result"));
        if quantity == HighestFlow {
            assert_eq!(word(&c, HighestFlowTime, &kind), Some(NotCompared));
        }
    }
}

#[test]
fn only_known_boundary_companions_are_skipped() {
    let mut bad = mixed();
    let path = time(&area("North", "Boundary Conditions/Inflow"));
    bad.put(
        &format!("{path} - Stage per Face"),
        &[4, 1],
        Values::F32(vec![1.; 4]),
    );
    assert_eq!(
        word(&both(&mixed(), &bad), Flow, &Kind::BoundaryLines),
        Some(Identical)
    );
    bad.put(&format!("{path} - East"), &[4, 1], Values::F32(vec![1.; 4]));
    assert!(
        reason(row(&both(&mixed(), &bad), Flow, &Kind::BoundaryLines)).contains("Inflow - East")
    );
}

#[test]
fn lines_explain_unusable_times_like_cells() {
    let mut bad = mixed();
    bad.remove(&time(STAMPS));
    let c = both(&mixed(), &bad);
    for kind in [Kind::BoundaryLines, Kind::ReferenceLines] {
        assert_eq!(
            reason(row(&c, Flow, &kind)),
            reason(row(&c, WaterSurface, &cells("North")))
        );
    }
}

#[test]
fn unnamed_area_groups_cannot_agree() {
    let mut f = empty(
        "US Customary",
        &TIMES,
        "01Jan2024 22:00:00",
        "02Jan2024 01:00:00",
    );
    add_area(&mut f, " ", 0., [1.; 3], [1.; 3]);
    let c = both(&f, &f);
    assert!(reason(row(&c, WaterSurface, &cells(" "))).contains("without a name"));
}

#[test]
fn three_unnamed_sections_are_not_the_two_in_version_five() {
    let mut f = pure([1.; 3]);
    f.say(
        "",
        "File Version",
        &[],
        Values::Text(texts(&["HEC-RAS 5.0.7"])),
    );
    f.put(
        &high("Cross Sections/Maximum Water Surface"),
        &[2, 3],
        Values::F32(vec![1.; 6]),
    );
    assert_eq!(
        word(&both(&f, &f), HighestWaterSurface, &Kind::CrossSections),
        Some(NotCompared)
    );
}

use Word::SameAsRepeats;
use ras_gui_core::validate::{Check, compare_with_repeats};

fn repeated(a: &File, b: &File, c: &File, d: &File) -> Comparison {
    let pair = written(a, b);
    // Separate runs can have identical hydraulic values.
    let run = |f: &File, number| {
        let mut f = f.clone();
        f.say("", "Run Number", &[], Values::I32(vec![number]));
        f
    };
    let more = written(&run(c, 2), &run(d, 3));
    compare_with_repeats(
        &pair.0[0],
        &pair.0[1],
        &more.0.each_ref().map(|p| p.as_path()),
        None,
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap()
    .unwrap()
}

#[test]
fn repeats_are_local_to_the_place_and_time_and_include_the_first_run() {
    let at = |x: f64, y: f64| {
        let mut f = mixed();
        let path = time(&area("North", LEVEL));
        f.set(&path, [1, 1], x);
        f.set(&path, [2, 1], y);
        f
    };
    let (a, b, c) = (at(10., 12.), at(15., 12.), at(11., 14.));
    for (first, r, s) in [(&a, &b, &c), (&b, &c, &a), (&c, &a, &b)] {
        for (solver, expected) in [
            (at(13., 13.), SameAsRepeats),
            (at(13., 15.), Differs),
            (at(f64::NAN, 13.), Differs),
        ] {
            let found = repeated(first, &solver, r, s);
            let row = row(&found, WaterSurface, &cells("North"));
            assert_eq!(row.word, Some(expected));
            let span = row.repeats.as_ref().unwrap();
            assert_eq!(span.unit, "ft");
            assert_eq!(
                (span.distance, span.place.clone()),
                (5., Some(Place::Number(1)))
            );
            assert_eq!(span.times[0].unwrap().to_string(), "2024-01-01 23:00:00");
            assert_eq!(row.numbers, row_for_pair(first, &solver));
        }
    }
    fn row_for_pair(a: &File, b: &File) -> Option<Numbers> {
        row(&both(a, b), WaterSurface, &cells("North"))
            .numbers
            .clone()
    }
    assert_eq!(SameAsRepeats.to_string(), "Same as HEC-RAS repeats itself");
}

#[test]
fn repeats_cover_named_rows_highs_and_volume() {
    let change = |x: f64| {
        let mut f = mixed();
        for path in [
            time("Cross Sections/Flow"),
            time("Reference Lines/Flow"),
            time(&area("North", "Boundary Conditions/Inflow")),
            time("Storage Areas/Water Surface"),
            high("Cross Sections/Maximum Flow"),
        ] {
            f.set(&path, [0, 0], x);
        }
        f.set(
            &high("Cross Sections/Maximum Flow"),
            [2, 0],
            (x - 3000.) / 1000. / 24.,
        );
        volume(&mut f, "", [x as f32, 1.]);
        f
    };
    let c = repeated(
        &change(3000.),
        &change(5000.),
        &change(4000.),
        &change(6000.),
    );
    for r in &c.rows {
        assert_eq!(
            r.repeats.is_some(),
            r.quantity != Quantity::FloodedCells,
            "{:?} {}",
            r.kind,
            r.quantity
        );
        if matches!(r.numbers, Some(Numbers::Differences(ref d)) if d.outside>0) {
            assert_eq!(r.word, Some(SameAsRepeats), "{}", r.quantity);
        }
    }
    assert_eq!(
        row(&c, VolumeError, &Kind::WholeModel)
            .repeats
            .as_ref()
            .unwrap()
            .distance,
        3000.
    );
    assert_eq!(
        word(&c, HighestFlowTime, &Kind::CrossSections),
        Some(SameAsRepeats)
    );
}

#[test]
fn each_repeat_needs_water_at_the_face() {
    let a = pure([1.; 3]);
    let mut solver = a.clone();
    let mut dry = pure([-1.; 3]);
    for path in [
        time(&area("Area", SPEED)),
        high(&area("Area", HIGHEST_SPEED)),
    ] {
        solver.set(&path, [0, 0], 5.);
        dry.set(&path, [0, 0], 100.);
    }
    let c = repeated(&a, &solver, &dry, &a);
    for q in [Velocity, HighestVelocity] {
        let r = row(&c, q, &faces("Area"));
        assert_eq!(r.word, Some(Differs));
        assert_eq!(r.repeats.as_ref().unwrap().distance, 0.);
    }
    let c = repeated(&a, &solver, &dry, &solver);
    for q in [Velocity, HighestVelocity] {
        assert_eq!(word(&c, q, &faces("Area")), Some(SameAsRepeats));
    }
}

#[test]
fn each_flooded_cell_needs_both_states_among_the_runs() {
    let dry = pure([-1.; 3]);
    let one = pure([1., -1., -1.]);
    let two = pure([1., 1., -1.]);
    for (solver, expected) in [(&one, SameAsRepeats), (&two, Differs)] {
        let c = repeated(&dry, solver, &dry, &one);
        assert_eq!(
            word(&c, Quantity::FloodedCells, &cells("Area")),
            Some(expected)
        );
    }
}

#[test]
fn a_bad_repeat_is_named_and_cannot_change_the_comparison() {
    let a = pure([1.; 3]);
    let b = pure([2.; 3]);
    let mut other = b.clone();
    other.set(&mesh("Area", "FacePoints Coordinate"), [1, 1], 5.);
    let c = repeated(&a, &b, &other, &File::default());
    assert_eq!(c.rows, both(&a, &b).rows);
    assert_eq!(c.excluded.len(), 2);
    assert!(c.excluded.iter().all(|e| e.reason.contains(".hdf")));
    assert!(c.excluded.iter().any(|e| e.reason.contains("mesh")));
}

#[test]
fn a_restored_date_does_not_hide_a_changed_byte_outside_the_tables() {
    use std::io::{Seek, SeekFrom, Write};
    let pair = written(&mixed(), &mixed());
    let more = written(&mixed(), &mixed());
    let paths = [&pair.0[0], &pair.0[1], &more.0[0]];
    for (i, path) in paths.into_iter().enumerate() {
        std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .unwrap()
            .write_all(&[i as u8, b'a'])
            .unwrap();
    }
    let c = compare_with_repeats(
        paths[0],
        paths[1],
        &[paths[2]],
        None,
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap()
    .unwrap();
    assert_eq!(c.files.len(), 3);
    for (record, path) in c.files.iter().zip(paths) {
        let mut f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        let date = f.metadata().unwrap().modified().unwrap();
        for byte in *b"ba" {
            f.seek(SeekFrom::End(-1)).unwrap();
            f.write_all(&[byte]).unwrap();
            f.set_modified(date).unwrap();
            assert!(record.matches(path, Check::SizeAndDate).unwrap());
            assert_eq!(
                record
                    .matches(
                        path,
                        Check::Contents {
                            cancel: &AtomicBool::new(false),
                            say: &|_| {}
                        }
                    )
                    .unwrap(),
                byte == b'a'
            );
            assert_eq!(c.rows.len(), 28);
        }
    }
}

#[test]
fn stop_while_comparing_repeats() {
    let pair = written(&mixed(), &mixed());
    let go = AtomicBool::new(false);
    let c = compare_with_repeats(
        &pair.0[0],
        &pair.0[1],
        &[&pair.0[0]],
        None,
        &go,
        &|progress| {
            if progress > 0. {
                go.store(true, Ordering::Relaxed)
            }
        },
    );
    assert_eq!(c, Ok(None));
}

#[test]
fn issue80_a_highest_value_can_follow_the_last_output_before_the_planned_end() {
    let short = river(&TIMES[..2], "02Jan2024 01:00:00", &[[1.; 2]; 2]);
    let c = both(&short, &short);
    assert!(c.windows[0].unwrap().ended_early);
    assert_eq!(word(&c, HighestFlow, &Kind::CrossSections), Some(Identical));
}

#[test]
fn issue80_ten_milliseconds_in_a_double_are_kept() {
    let mut a = river(
        &[TIMES[0], "05JAN2024 22:00:00:000"],
        "05Jan2024 22:00:00",
        &[[1.; 2]; 2],
    );
    let mut b = a.clone();
    for (file, ms) in [(&mut a, 0.), (&mut b, 10.)] {
        let path = high("Cross Sections/Maximum Flow");
        file.put(
            &path,
            &[2, 2],
            Values::F64(vec![100., 200., (259200000. + ms) / 86400000., 0.]),
        );
    }
    let c = both(&a, &b);
    let diff = differences(row(&c, HighestFlowTime, &Kind::CrossSections));
    assert!((diff.largest.as_ref().unwrap().difference - 0.01).abs() < 1e-9);
}

#[test]
fn issue80_a_flooded_cell_is_named_even_when_the_peak_time_cannot_be_read() {
    let mut b = pure([1.; 3]);
    let path = high(&area("Area", HIGHEST_LEVEL));
    b.set(&path, [0, 1], f64::NAN);
    b.lose(&path, &[1, 5], 1);
    let c = both(&pure([1.; 3]), &b);
    let r = row(&c, Quantity::FloodedCells, &cells("Area"));
    assert_eq!(r.word, Some(Differs));
    assert!(reason(r).contains("first one 1"));
}

#[test]
fn issue80_the_dry_files_ground_decides_the_rounding() {
    let make = |dry: bool, single: bool| {
        let mut f = pure([1.; 3]);
        let ground = if single {
            Values::F32(vec![100.; 5])
        } else {
            Values::F64(vec![100.; 5])
        };
        f.put(&mesh("Area", "Cells Minimum Elevation"), &[5], ground);
        let level = if dry { 99. } else { 100.010001 };
        f.put(
            &time(&area("Area", LEVEL)),
            &[4, 5],
            Values::F64(vec![level; 20]),
        );
        f
    };
    for (single, expected) in [(true, WithinTolerance), (false, Differs)] {
        let (a, b) = (make(true, single), make(false, !single));
        for c in [both(&a, &b), both(&b, &a)] {
            assert_eq!(word(&c, WaterSurface, &cells("Area")), Some(expected));
        }
    }
}

#[test]
fn issue80_a_changed_byte_during_comparison_with_the_old_date_is_detected() {
    use std::io::{Seek, SeekFrom, Write};
    let files = written(&mixed(), &mixed());
    let [a, b] = &files.0;
    let date = b.metadata().unwrap().modified().unwrap();
    let changed = AtomicBool::new(false);
    let c = compare(a, b, None, &AtomicBool::new(false), &|progress| {
        if (0.2..1.).contains(&progress) && !changed.swap(true, Ordering::Relaxed) {
            let mut f = std::fs::OpenOptions::new().write(true).open(b).unwrap();
            f.seek(SeekFrom::Start(90)).unwrap();
            f.write_all(&[1]).unwrap();
            f.set_modified(date).unwrap();
        }
    });
    assert!(matches!(c,Err(e) if e.reason.contains("changed")));
}

#[test]
fn issue80_split_columns_of_the_cell_list_match_by_row() {
    let mut a = pure([1.; 3]);
    let path = mesh("Area", "Cells Face and Orientation Info");
    let mut list = vec![0, 4, 4, 4, 8, 4];
    for i in 0..299997 {
        list.extend([12 + i, 1]);
    }
    a.put(&path, &[300000, 2], Values::I32(list));
    a.cut(&path, &[300000, 1], &[]);
    for (name, value) in [
        ("Cells Minimum Elevation", 10.),
        ("Cells Surface Area", 100.),
    ] {
        a.put(&mesh("Area", name), &[3], Values::F32(vec![value; 3]));
    }
    let levels = time(&area("Area", LEVEL));
    a.put(&levels, &[4, 3], Values::F32(vec![11.; 12]));
    let c = both(&a, &a);
    let r = row(&c, WaterSurface, &cells("Area"));
    assert_eq!(r.word, Some(Identical), "{:?}", r.reason);
}

#[test]
fn repeats_match_the_section_and_output_time_even_when_columns_move() {
    let [first, mut half] = thinned();
    let path = time("Cross Sections/Flow");
    half.put(
        "Geometry/Cross Sections/Attributes",
        &[2],
        Values::Columns(vec![
            ("River", texts(&["White"; 2])),
            ("Reach", texts(&["Upper"; 2])),
            ("RS", texts(&["900", "1000"])),
        ]),
    );
    half.put(&path, &[2, 2], Values::F64(vec![5., 1000., 5., 6000.]));
    for (time, expected) in [(2, SameAsRepeats), (1, Differs)] {
        let mut solver = first.clone();
        solver.set(&path, [time, 0], 5000.);
        let c = repeated(&first, &solver, &first, &half);
        let flow = row(&c, Flow, &Kind::CrossSections);
        assert_eq!(flow.word, Some(expected));
        let spread = flow.repeats.as_ref().unwrap();
        assert_eq!(spread.place, Some(named(&["White", "Upper", "1000"])));
        assert_eq!(spread.distance, 3000.);
        assert_eq!(spread.times[0].unwrap().to_string(), "2024-01-02 00:00:00");
    }
}

#[test]
fn a_late_failure_removes_earlier_numbers_of_only_that_repeat() {
    let a = pure([1.; 3]);
    let b = pure([3.; 3]);
    let mut broken = b.clone();
    broken.lose(&time(&area("Area", SPEED)), &[1, 4], 3);
    let c = repeated(&a, &b, &broken, &a);
    assert_eq!(c.excluded.len(), 1);
    assert_eq!(c.files.len(), 3);
    assert!(c.excluded[0].reason.contains("Face Velocity"));
    let r = row(&c, HighestWaterSurface, &cells("Area"));
    assert_eq!(r.word, Some(Differs));
    assert_eq!(r.repeats.as_ref().unwrap().distance, 0.);
}

#[test]
fn a_number_missing_in_both_results_does_not_put_another_outside_the_repeats() {
    let change = |value| {
        let mut f = mixed();
        for path in [
            time(&area("North", LEVEL)),
            time(&area("North", SPEED)),
            time("Storage Areas/Water Surface"),
            high("Cross Sections/Maximum Flow"),
        ] {
            f.set(&path, [0, 0], value);
            f.set(&path, [0, 1], f64::NAN);
        }
        f
    };
    let c = repeated(&change(12.), &change(14.), &change(13.), &change(15.));
    for (quantity, kind) in [
        (WaterSurface, cells("North")),
        (Velocity, faces("North")),
        (WaterSurface, Kind::StorageAreas),
        (HighestFlow, Kind::CrossSections),
    ] {
        let r = row(&c, quantity, &kind);
        assert_eq!(differences(r).missing_in_both, 1);
        assert_eq!(r.word, Some(SameAsRepeats), "{kind} {quantity}");
    }
}

#[test]
fn outside_peak_invalidates_every_row_using_that_water_surface() {
    let a = mixed();
    let mut b = a.clone();
    b.set(&high(&area("North", HIGHEST_LEVEL)), [1, 1], 30.);
    for c in [both(&a, &b), repeated(&a, &b, &a, &a)] {
        for (q, k) in [
            (HighestWaterSurface, cells("North")),
            (Quantity::FloodedCells, cells("North")),
            (HighestVelocity, faces("North")),
        ] {
            let r = row(&c, q, &k);
            assert_eq!(r.word, Some(NotCompared), "{q}");
            assert!(reason(r).contains("outside"));
            assert_eq!(r.repeats, None);
        }
        assert_eq!(word(&c, Velocity, &faces("North")), Some(Identical));
    }
}

#[test]
fn outside_velocity_peak_at_a_face_is_refused() {
    let mut b = mixed();
    b.set(&high(&area("North", HIGHEST_SPEED)), [1, 2], 30.);
    let c = both(&mixed(), &b);
    let r = row(&c, HighestVelocity, &faces("North"));
    assert_eq!(r.word, Some(NotCompared));
    assert!(reason(r).contains("outside"));
    assert_eq!(
        word(&c, HighestWaterSurface, &cells("North")),
        Some(Identical)
    );
}

#[test]
fn outside_velocity_peak_at_a_section_is_refused() {
    let mut b = mixed();
    b.set(
        &high("Cross Sections/Maximum Channel Velocity"),
        [3, 0],
        30.,
    );
    let c = both(&mixed(), &b);
    let r = row(&c, HighestVelocity, &Kind::CrossSections);
    assert_eq!(r.word, Some(NotCompared));
    assert!(reason(r).contains("outside"));
}

fn shoreline(first: f64, second: f64) -> File {
    let mut f = pure([1.; 3]);
    let path = high(&area("Area", HIGHEST_LEVEL));
    f.set(&path, [0, 0], first);
    f.set(&path, [0, 1], second);
    f
}

#[test]
fn a_shoreline_cell_within_tolerance_needs_no_repeat_to_cross_the_threshold() {
    let a = shoreline(9.5, 10.095);
    let other = shoreline(11., 10.095);
    for (level, expected) in [(10.102, SameAsRepeats), (10.112, Differs)] {
        let c = repeated(&a, &shoreline(10.5, level), &other, &a);
        assert_eq!(
            word(&c, Quantity::FloodedCells, &cells("Area")),
            Some(expected)
        );
    }
}

#[test]
fn the_flooded_spread_names_a_cell_whose_wetness_changed() {
    let a = shoreline(100., 10.);
    let b = shoreline(100., 10.3);
    let c = repeated(&a, &b, &shoreline(110., 10.5), &a);
    let r = row(&c, Quantity::FloodedCells, &cells("Area"));
    assert_eq!(r.word, Some(SameAsRepeats));
    let span = r.repeats.as_ref().unwrap();
    assert_eq!(
        (span.distance, span.place.as_ref()),
        (0.5, Some(&Place::Number(1)))
    );
    assert!(span.times.iter().all(Option::is_some));
    let c = repeated(&a, &b, &shoreline(110., 10.), &a);
    assert_eq!(
        row(&c, Quantity::FloodedCells, &cells("Area")).repeats,
        None
    );
}

#[test]
fn an_excluded_mesh_names_the_repeat_instead_of_the_solver() {
    let a = mixed();
    let mut cells = a.clone();
    cells.set(
        &mesh("North", "Cells Face and Orientation Info"),
        [3, 1],
        3.,
    );
    cells.set(
        &mesh("North", "Cells Face and Orientation Info"),
        [4, 0],
        15.,
    );
    let mut faces = a.clone();
    faces.put(
        &mesh("North", "Faces Cell Indexes"),
        &[5, 2],
        Values::I32(vec![0; 10]),
    );
    let c = repeated(&a, &a, &cells, &faces);
    assert_eq!(c.excluded.len(), 2);
    for what in ["4 in the repeat.", "5 in the repeat."] {
        assert!(
            c.excluded.iter().any(|e| e.reason.ends_with(what)),
            "{:?}",
            c.excluded
        );
    }
}

#[test]
fn unknown_units_of_a_repeat_have_a_sentence_and_separate_detail() {
    let a = mixed();
    let mut other = a.clone();
    other
        .attributes
        .retain(|(_, name), _| name != "Units System");
    let c = repeated(&a, &a, &other, &a);
    assert_eq!(c.excluded.len(), 1);
    let e = &c.excluded[0];
    assert!(
        e.reason
            .ends_with("Whether the repeat is in feet or in metres isn't known."),
        "{e:?}"
    );
    assert!(e.detail.is_some());
}

#[test]
fn missing_mesh_fields_leave_repeats_for_independent_rows() {
    for (field, q, k) in [
        ("Cells Surface Area", Quantity::FloodedCells, cells("North")),
        ("Faces Minimum Elevation", HighestVelocity, faces("North")),
        ("Cells Minimum Elevation", WaterSurface, cells("North")),
    ] {
        let mut a = mixed();
        a.remove(&mesh("North", field));
        let mut other = a.clone();
        other.set(&time("Cross Sections/Flow"), [0, 0], 1500.);
        let c = repeated(&a, &a, &other, &a);
        assert!(c.excluded.is_empty(), "{:?}", c.excluded);
        assert_eq!(word(&c, q, &k), Some(NotCompared));
        assert_eq!(
            row(&c, Flow, &Kind::CrossSections)
                .repeats
                .as_ref()
                .unwrap()
                .distance,
            500.
        );
        if q != WaterSurface {
            assert!(row(&c, WaterSurface, &cells("North")).repeats.is_some());
        }
    }
}

#[test]
fn a_boundary_flow_missing_in_the_solver_still_has_a_repeat_spread() {
    let a = mixed();
    let mut b = a.clone();
    let mut other = a.clone();
    let path = time(&area("North", "Boundary Conditions/Inflow"));
    b.remove(&path);
    other.set(&path, [2, 1], 1800.);
    let c = repeated(&a, &b, &other, &a);
    for (q, distance) in [(Flow, 1000.), (HighestFlow, 600.), (HighestFlowTime, 3600.)] {
        let r = row(&c, q, &Kind::BoundaryLines);
        assert_eq!(r.word, Some(Differs));
        let s = r.repeats.as_ref().unwrap();
        assert_eq!(s.distance, distance);
        assert_eq!(s.place, Some(named(&["North", "Inflow"])));
    }
}

fn left_out(other: File, why: &str) {
    let a = mixed();
    let c = repeated(&a, &a, &other, &a);
    assert_eq!(c.excluded.len(), 1, "{:?}", c.excluded);
    assert!(c.excluded[0].reason.contains(why), "{:?}", c.excluded);
    assert_eq!(c.files.len(), 3);
}

#[test]
fn a_repeat_in_metres_is_left_out_of_a_comparison_in_feet() {
    let mut f = mixed();
    f.say("", "Units System", &[], Values::Text(texts(&["SI Units"])));
    left_out(f, "units");
}

#[test]
fn a_repeat_covering_another_window_is_left_out() {
    let mut f = mixed();
    f.say(
        PLAN,
        "Simulation End Time",
        &[],
        Values::Text(texts(&["02Jan2024 01:30:00"])),
    );
    left_out(f, "different times");
}

#[test]
fn a_repeat_with_a_peak_outside_the_run_is_left_out() {
    let mut f = mixed();
    f.set(&high(&area("North", HIGHEST_LEVEL)), [1, 1], 30.);
    left_out(f, "outside");
}

#[test]
fn a_repeat_with_another_volume_unit_is_left_out() {
    let mut f = mixed();
    f.say(
        VOLUME,
        "Vol Accounting in",
        &[],
        Values::Text(texts(&["Cubic Feet"])),
    );
    left_out(f, "different units");
}

#[test]
fn a_repeat_changed_during_comparison_is_named_and_left_out() {
    changed_repeat(false);
}

#[test]
fn issue99_copy_can_replace_a_changed_repeat() {
    changed_repeat(true);
}

fn changed_repeat(copy: bool) {
    use std::io::{Seek, SeekFrom, Write};
    let a = pure([1.; 3]);
    let b = pure([2.; 3]);
    let pair = written(&a, &b);
    let extra = written(&pure([3.; 3]), &pure([3.; 3]));
    let path = &extra.0[0];
    let date = path.metadata().unwrap().modified().unwrap();
    let changed = AtomicBool::new(false);
    let progress = RefCell::new(Vec::new());
    let c = compare_with_repeats(
        &pair.0[0],
        &pair.0[1],
        &extra.0.each_ref().map(|p| p.as_path())[..if copy { 2 } else { 1 }],
        None,
        &AtomicBool::new(false),
        &|done| {
            progress.borrow_mut().push(done);
            if (0.2..1.).contains(&done) && !changed.swap(true, Ordering::Relaxed) {
                let mut f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
                f.seek(SeekFrom::Start(90)).unwrap();
                f.write_all(&[1]).unwrap();
                f.set_modified(date).unwrap();
            }
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(c.excluded.len(), 1);
    assert!(c.excluded[0].reason.contains("changed"));
    assert!(c.excluded[0].reason.contains(&path.display().to_string()));
    if copy {
        assert_eq!(c.files[2].path, extra.0[1]);
        assert_eq!(word(&c, WaterSurface, &cells("Area")), Some(SameAsRepeats));
    } else {
        assert_eq!(c.rows, both(&a, &b).rows);
    }
    let progress = progress.into_inner();
    // The second pass starts at the end of the first, with at least a tenth left.
    assert!(
        progress.is_sorted()
            && progress
                .windows(2)
                .any(|w| w[0] == w[1] && (0.8..=0.9 + f64::EPSILON).contains(&w[0]))
            && progress.iter().filter(|&&x| x > 0.91 && x < 1.).count() >= 3,
        "{progress:?}"
    );
}

#[test]
fn a_repeat_below_ground_counts_at_ground() {
    let a = pure([1.; 3]);
    let c = repeated(&a, &a, &pure([-512.; 3]), &a);
    for q in [WaterSurface, HighestWaterSurface, Quantity::FloodedCells] {
        assert_eq!(
            row(&c, q, &cells("Area"))
                .repeats
                .as_ref()
                .unwrap()
                .distance,
            1.75
        );
    }
}

#[test]
fn an_excluded_repeat_keeps_the_model_name() {
    let name = "the second pond";
    let mut a = mixed();
    add_area(&mut a, name, 1., [1.; 3], [1.; 3]);
    let mut other = a.clone();
    other.set(&mesh(name, "FacePoints Coordinate"), [2, 1], 4.);
    let c = repeated(&a, &a, &other, &a);
    assert!(
        c.excluded[0].reason.contains("2D area the second pond"),
        "{:?}",
        c.excluded
    );
}

#[test]
fn the_same_contents_are_never_another_run() {
    let a = pure([1.; 3]);
    let b = pure([3.; 3]);
    let r = pure([2.; 3]);
    let pair = written(&a, &b);
    let copies = written(&a, &b);
    let extra = written(&r, &r);
    let [first, second] = &pair.0;
    let more = [
        first.as_path(),
        second,
        &copies.0[0],
        &copies.0[1],
        &extra.0[0],
        &extra.0[1],
    ];
    let c = compare_with_repeats(first, second, &more, None, &AtomicBool::new(false), &|_| {})
        .unwrap()
        .unwrap();
    assert_eq!(c.excluded.len(), 5);
    assert_eq!(
        c.excluded
            .iter()
            .filter(|e| e.reason.contains("same contents"))
            .count(),
        3
    );
    assert_eq!(
        c.excluded
            .iter()
            .filter(|e| e.reason.contains("already"))
            .count(),
        2
    );
    assert_eq!(c.files.len(), 3);
    assert_eq!(c.files[2].path, extra.0[0]);
    let level = row(&c, WaterSurface, &cells("Area"));
    assert_eq!(level.word, Some(Differs));
    assert_eq!(level.repeats.as_ref().unwrap().distance, 1.);
}

#[test]
fn one_cell_without_ground_leaves_the_other_area_its_repeats() {
    let make = |level| {
        let mut f = mixed();
        f.set(&mesh("North", "Cells Minimum Elevation"), [1, 0], f64::NAN);
        f.set(&time(&area("South", LEVEL)), [2, 1], level);
        f
    };
    let c = repeated(&make(25.), &make(28.), &make(30.), &make(26.));
    assert!(c.excluded.is_empty());
    assert_eq!(word(&c, WaterSurface, &cells("North")), Some(NotCompared));
    assert_eq!(word(&c, WaterSurface, &cells("South")), Some(SameAsRepeats));
}

#[test]
fn issue91_hashes_report_progress_on_both_reads() {
    let files = written(&mixed(), &mixed());
    for path in &files.0 {
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(4 << 20)
            .unwrap();
    }
    let [a, b] = &files.0;
    let go = AtomicBool::new(false);
    let told = RefCell::new(Vec::new());
    compare(a, b, None, &go, &|x| told.borrow_mut().push(x))
        .unwrap()
        .unwrap();
    let progress = told.into_inner();
    assert!(progress.is_sorted());
    assert!(
        progress.iter().filter(|&&x| x > 0. && x < 0.2).count() >= 4,
        "{progress:?}"
    );
    assert!(
        progress.iter().filter(|&&x| x > 0.80 && x < 1.).count() >= 4,
        "{progress:?}"
    );
}

#[test]
fn issue91_contents_can_stop_before_the_last_block() {
    let files = written(&mixed(), &mixed());
    let path = &files.0[0];
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_len(4 << 20)
        .unwrap();
    let go = AtomicBool::new(false);
    let one = ras_gui_core::validate::inspect(path, &go).unwrap().unwrap();
    let result = one.matches(
        path,
        Check::Contents {
            cancel: &go,
            say: &|x| {
                assert!(x > 0. && x < 1.);
                go.store(true, Ordering::Relaxed);
            },
        },
    );
    assert!(result.is_err_and(|e| e.kind() == std::io::ErrorKind::Interrupted));
}

#[test]
fn issue99_damage_in_the_first_mesh_only_costs_that_area() {
    let good = mixed();
    let mut bad = good.clone();
    bad.set(
        &mesh("North", "Cells Face and Orientation Info"),
        [1, 0],
        99.,
    );
    let c = repeated(&bad, &good, &good, &good);
    assert!(c.excluded.is_empty(), "{:?}", c.excluded);
    let north = row(&c, WaterSurface, &cells("North"));
    assert!(reason(north).contains("first result"));
    assert_eq!(north.word, Some(NotCompared));
    for kind in [cells("South"), Kind::CrossSections, Kind::StorageAreas] {
        assert!(row(&c, WaterSurface, &kind).repeats.is_some());
    }
}

#[test]
fn issue99_equal_flooded_spreads_use_first_cell_before_time() {
    let mut a = shoreline(10., 10.);
    let path = high(&area("Area", HIGHEST_LEVEL));
    a.set(&path, [1, 1], 0.);
    let mut other = shoreline(11., 11.);
    other.set(&path, [1, 1], 0.);
    let c = repeated(&a, &other, &other, &a);
    let s = row(&c, Quantity::FloodedCells, &cells("Area"))
        .repeats
        .as_ref()
        .unwrap();
    assert_eq!(s.place, Some(Place::Number(0)));
}

#[test]
fn issue99_flooded_spread_can_lack_a_time() {
    let mut a = shoreline(10., 10.);
    a.lose(&high(&area("Area", HIGHEST_LEVEL)), &[1, 5], 1);
    let b = shoreline(11., 10.);
    let c = repeated(&a, &b, &b, &b);
    let flooded = row(&c, Quantity::FloodedCells, &cells("Area"));
    let s = flooded.repeats.as_ref().unwrap();
    assert_eq!((s.distance, s.times[0]), (1., None));
    assert!(s.times[1].is_some());
    assert_eq!(flooded.word, Some(SameAsRepeats));
}

#[test]
fn issue99_flooded_agreement_needs_known_levels_in_every_run() {
    let a = shoreline(10., 11.);
    let b = shoreline(10., 12.);
    let c = repeated(&a, &b, &b, &a);
    assert!(flooded(&c, "Area").same_wetness);
    let missing = repeated(&shoreline(f64::NAN, 11.), &b, &a, &b);
    assert!(!flooded(&missing, "Area").same_wetness);
    assert!(!flooded(&both(&a, &b), "Area").same_wetness);
    for v in [11., f64::NAN] {
        let c = repeated(&a, &b, &shoreline(v, 11.), &a);
        assert!(!flooded(&c, "Area").same_wetness);
    }
}

#[test]
fn issue99_boundary_flow_between_two_repeats_when_first_has_none() {
    let a = mixed();
    let mut first = a.clone();
    let mut other = a.clone();
    let path = time(&area("North", "Boundary Conditions/Inflow"));
    first.remove(&path);
    other.set(&path, [2, 1], 1800.);
    let c = repeated(&first, &a, &other, &a);
    let r = row(&c, Flow, &Kind::BoundaryLines);
    assert_eq!(r.repeats.as_ref().unwrap().distance, 1000.);
    assert_eq!(r.word, Some(Differs));
}

fn check_other_ground(field: &str, count: usize) {
    let good = mixed();
    let mut first = good.clone();
    first.lose(&mesh("North", field), &[count], 0);
    let mut solver = good.clone();
    let level = time(&area("North", LEVEL));
    solver.set(&level, [1, 0], 14.);
    let mut other = good.clone();
    other.set(&level, [1, 0], 16.75);
    other.set(&mesh("North", "Cells Minimum Elevation"), [0, 0], 6.);
    let pair = written(&first, &solver);
    let more = written(&other, &good);
    let c = compare_with_repeats(
        &pair.0[0],
        &pair.0[1],
        &more.0.each_ref().map(|p| p.as_path()),
        None,
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap()
    .unwrap();
    assert_eq!(c.excluded.len(), 1, "{:?}", c.excluded);
    let why = &c.excluded[0].reason;
    assert!(
        why.contains(&more.0[0].display().to_string()) && why.contains("lowest ground"),
        "{why}"
    );
    assert_eq!(c.files[2].path, more.0[1]);
    let water = row(&c, WaterSurface, &cells("North"));
    assert_eq!(water.word, Some(Differs));
    assert_eq!(water.repeats.as_ref().unwrap().distance, 0.);
}

#[test]
fn unreadable_faces_do_not_excuse_other_ground() {
    check_other_ground("Faces Minimum Elevation", 4);
}

#[test]
fn unreadable_surface_does_not_excuse_other_ground() {
    check_other_ground("Cells Surface Area", 5);
}

#[test]
fn a_sound_repeat_keeps_its_peak_time_after_another_fails() {
    let a = shoreline(11., 10.);
    let good = shoreline(10., 10.);
    let mut bad = shoreline(12., 10.);
    bad.lose(&high(&area("Area", HIGHEST_SPEED)), &[1, 4], 0);
    let c = repeated(&a, &a, &bad, &good);
    assert_eq!(c.excluded.len(), 1, "{:?}", c.excluded);
    let flooded = row(&c, Quantity::FloodedCells, &cells("Area"));
    let spread = flooded.repeats.as_ref().unwrap();
    assert_eq!(spread.distance, 1.);
    assert!(spread.times.iter().all(Option::is_some));
}

#[test]
fn progress_moves_after_sections_and_again_after_ponds() {
    let mut a = river(&TIMES, "02Jan2024 01:00:00", &[[1., 2.]; 4]);
    add_ponds(&mut a);
    let pair = written(&a, &a);
    let said = RefCell::new(Vec::new());
    compare(
        &pair.0[0],
        &pair.0[1],
        None,
        &AtomicBool::new(false),
        &|x| said.borrow_mut().push(x),
    )
    .unwrap()
    .unwrap();
    let progress = said.into_inner();
    let mut rows = progress.iter().copied().filter(|&p| p > 0.2 && p < 0.8);
    assert!(
        matches!((rows.next(), rows.next()), (Some(a), Some(b)) if a < b),
        "{progress:?}"
    );
}

#[path = "validate/map.rs"]
mod map;

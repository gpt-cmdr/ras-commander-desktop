//! What `docs/rules.md` says about comparing two results (2.1 to 2.7 and 2.13), on made-up files.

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
            "{} of {}: {other:?}, {:?}",
            row.quantity, row.kind, row.reason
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
    assert_eq!(
        l.difference,
        l.values[1] - l.values[0],
        "second minus first"
    );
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
        less.tables.remove(&path).unwrap();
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
        less.tables.remove(&path).unwrap();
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
    less.tables.remove(&time("Cross Sections/Velocity Channel"));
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
    assert_eq!(both(&old, &pure([1.0; 3])).not_in_model, absent);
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
fn a_boundary_line_that_only_one_file_has_is_left_out() {
    let mut b = mixed();
    let path = time(&area("South", "Boundary Conditions/Inflow"));
    b.tables.remove(&path).unwrap();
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
    }
}

/// So it is in version 5.0.7.
#[test]
fn boundary_lines_that_no_file_has_flows_for_are_left_out_in_both() {
    let mut less = mixed();
    let path = |name| time(&area(name, "Boundary Conditions/Inflow"));
    less.tables.remove(&path("South")).unwrap();
    let south = vec![named(&["South", "Inflow"])];
    let c = both(&less, &less);
    let flow = row(&c, Flow, &Kind::BoundaryLines);
    assert_eq!(flow.left_out.places, [south.clone(), south]);
    assert_eq!(
        (differences(flow).places, flow.word),
        (1, Some(WithinTolerance))
    );
    assert!(reason(flow).contains("South Inflow"), "{}", reason(flow));
    less.tables.remove(&path("North")).unwrap();
    let c = both(&less, &less);
    let flow = row(&c, Flow, &Kind::BoundaryLines);
    assert_eq!((&flow.numbers, flow.word), (&None, Some(NotCompared)));
    let lacks: Vec<_> = flow.lacks.iter().map(|l| (l.file, l.why)).collect();
    assert_eq!(lacks, [(0, Why::Unknown), (1, Why::Unknown)]);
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
    let table = Values::I32(vec![0, 4, 4, 4, 8, 4, 12, 3, 13, 1]);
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
    let (mut a, mut b) = (pure([1.0; 3]), pure([1.0; 3]));
    let path = high(&area("Area", HIGHEST_LEVEL));
    a.set(&path, [0, 1], 10.0);
    b.set(&path, [0, 1], f64::NAN);
    let c = both(&a, &b);
    let row = row(&c, HighestWaterSurface, &cells("Area"));
    let d = differences(row);
    assert_eq!((d.values, d.missing, d.dry_in_both), (2, [0, 1], 0));
    assert_eq!(row.word, Some(Differs));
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
        (d.values, d.too_shallow)
    };
    let half = shallow(0.5);
    assert_eq!(seen(&half, &half, 0.5), (2, 2), "exactly as deep is dry");
    assert_eq!(seen(&half, &half, 0.25), (4, 0));
    assert_eq!(
        seen(&half, &shallow(0.125), 0.25),
        (2, 2),
        "wet in one only"
    );
    // Without a number a cell isn't wet.
    for nothing in [f64::NAN, f64::INFINITY] {
        let mut none = shallow(0.5);
        none.set(&high(&area("Area", HIGHEST_LEVEL)), [0, 2], nothing);
        assert_eq!(seen(&half, &none, 0.25), (3, 1));
    }
    let c = both(&half, &half);
    let velocity = row(&c, HighestVelocity, &faces("Area"));
    assert_eq!(velocity.wet_depth, Some(0.1));
    assert_eq!(row(&c, HighestWaterSurface, &cells("Area")).wet_depth, None);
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
    // Then the water has to be there in both results.
    let c = both(&a, &pure([1.0; 3]));
    let d = differences(row(&c, Velocity, &faces("Area")));
    assert_eq!((d.values, d.too_shallow), (12, 4));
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
        river(&TIMES[..first.len()], "01Jan2024 22:00:00", &pairs)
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
                assert_eq!(
                    (most.difference, most.tolerance),
                    (off, tolerance),
                    "{what}"
                );
            }
        }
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

#[test]
fn an_outflow_counts_with_its_size() {
    let end = "02Jan2024 01:00:00";
    let of = |low: f64| {
        let mut f = river(&TIMES, end, &[[0.0; 2]; 4]);
        add_lines(&mut f, ["North", "South"]);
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
        let mut f = river(&TIMES, end, &[[0.0; 2]; 4]);
        add_lines(&mut f, ["North", "South"]);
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
    assert!(why.contains("doesn't say"), "{why}");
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
    other.tables.remove(&time("Cross Sections/Flow"));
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
    assert!(told.len() > 4 && told.is_sorted(), "{told:?}");
    assert!(told[0] < 0.5 && told.last() == Some(&1.0), "{told:?}");
    // Stopped at the first word from it, it says nothing more.
    let count = AtomicUsize::new(0);
    let c = compare(a, b, None, &go, &|_| {
        count.fetch_add(1, Ordering::Relaxed);
        go.store(true, Ordering::Relaxed);
    });
    assert_eq!((c, count.into_inner()), (Ok(None), 1));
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
fn a_file_that_does_not_say_its_times_keeps_its_rows() {
    let mut b = mixed();
    b.tables.remove(&time(STAMPS));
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
        reason(flow).contains("none was written"),
        "{}",
        reason(flow)
    );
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

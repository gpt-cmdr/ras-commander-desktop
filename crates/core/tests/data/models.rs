//! Made-up results of several kinds of models. Every test can change them in its own words.
use super::hdf::{File, Values, texts};

pub const VOLUME: &str = "Results/Unsteady/Summary/Volume Accounting";
pub const PLAN: &str = "Plan Data/Plan Information";
pub const LEVEL: &str = "Water Surface";
pub const HIGHEST_LEVEL: &str = "Maximum Water Surface";
pub const SPEED: &str = "Face Velocity";
pub const HIGHEST_SPEED: &str = "Maximum Face Velocity";
pub const STAMPS: &str = "Time Date Stamp (ms)";

/// A path below the values that are written over time.
pub fn time(rest: &str) -> String {
    format!("Results/Unsteady/Output/Output Blocks/Base Output/Unsteady Time Series/{rest}")
}

/// A path below the highest values.
pub fn high(rest: &str) -> String {
    format!("Results/Unsteady/Output/Output Blocks/Base Output/Summary Output/{rest}")
}

pub fn area(name: &str, rest: &str) -> String {
    format!("2D Flow Areas/{name}/{rest}")
}

pub fn mesh(name: &str, rest: &str) -> String {
    format!("Geometry/2D Flow Areas/{name}/{rest}")
}

pub const TIMES: [&str; 4] = [
    "01JAN2024 22:00:00:000",
    "01JAN2024 23:00:00:000",
    "01JAN2024 24:00:00:000",
    "02JAN2024 01:00:00:000",
];

pub fn empty(unit: &str, times: &[&str], start: &str, end: &str) -> File {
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

pub fn volume(f: &mut File, of: &str, [error, percent]: [f32; 2]) {
    let path = format!("{VOLUME}{of}");
    f.say(&path, "Error", &[], Values::F32(vec![error]));
    f.say(&path, "Error Percent", &[], Values::F32(vec![percent]));
    let unit = Values::Text(texts(&["Acre Feet"]));
    f.say(&path, "Vol Accounting in", &[], unit);
}

/// Three cells in a row, `ground` high and with these depths and surface areas, a ghost cell at each
/// end, and the four faces across the row. The water rises by a quarter each time.
pub fn add_area(f: &mut File, name: &str, ground: f32, depths: [f32; 3], sizes: [f32; 3]) {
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
pub fn add_sections(f: &mut File, stations: &[&str; 2]) {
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

pub fn add_ponds(f: &mut File) {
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
pub fn add_lines(f: &mut File, areas: [&str; 2]) {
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
pub fn mixed() -> File {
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
pub fn pure(depths: [f32; 3]) -> File {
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
pub fn river(times: &[&str], end: &str, flows: &[[f64; 2]]) -> File {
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

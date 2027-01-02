//! The tables of a place that is clicked on the map or typed, in the real window without a screen.

use super::map::{Click, MARK, Map};
use super::small_window_tests::{map_in_view, sized};
use super::tables_panel::{Ask, answer, outline};
use super::tests::*;
use super::*;
use crate::validate_tests::{
    hdf::{
        File as Model,
        Values::{F32, I32, Text},
        texts,
    },
    models,
};
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use ras_gui_core::tables::{Place, Refusal};
use ras_gui_core::turns;
use rustgis_engine::geom::{Coord, Extent};
use std::time::Instant;

const NOTHING: &str = "Nothing with a table is drawn here. Click a drawn feature or use Find.";

fn data(name: &str) -> PathBuf {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/data");
    data.join(format!("{name}.hdf"))
}

/// Where a place of the sketch in `tables.py` is in the coordinates of one of its files.
fn model(name: &str, x: f64, y: f64) -> [f64; 2] {
    let (turned, x0, y0, size) = match name {
        "places-metric" => (-50_f64, 635000.0, 4450000.0, 1.0),
        "places-degrees" => (0.0, -85.4, 40.2, 1e-5),
        _ => (30.0, 406000.0, 1800000.0, 1.0),
    };
    let (sin, cos) = turned.to_radians().sin_cos();
    [
        x0 + size * (cos * x - sin * y),
        y0 + size * (sin * x + cos * y),
    ]
}

/// The window on a plan with only a geometry, which is one of the made-up files.
fn opened(name: &str, test: &str, size: [f32; 2], pixels: f32) -> (Harness<'static, App>, PathBuf) {
    let (prj, _) = small_project(test);
    let dir = prj.parent().unwrap().to_owned();
    std::fs::copy(data(name), dir.join("M.g02.hdf")).unwrap();
    let mut app = App::new(Settings::default());
    app.engine = None;
    app.map.streets = false;
    if name == "places-degrees" {
        app.crs = "EPSG:4326".into();
    }
    app.hold_maps = true;
    open(&mut app, &prj);
    app.hold_maps = false;
    let mut h = sized(app, size, pixels);
    let ctx = h.ctx.clone();
    if name == "places-degrees" {
        h.state_mut().crs = "EPSG:4326".into();
    }
    h.state_mut().select(3, &ctx);
    wait_for_map(&mut h);
    (h, dir)
}

fn click(h: &mut Harness<'static, App>, at: egui::Pos2) {
    // Not the second click of a double-click.
    h.run_steps(4);
    h.hover_at(at);
    h.step();
    h.drag_at(at);
    h.step();
    h.drop_at(at);
    h.step();
}

fn double_click(h: &mut Harness<'static, App>, at: egui::Pos2) {
    h.run_steps(4);
    h.hover_at(at);
    h.step();
    // The harness takes a quarter of a second for a frame, too slow for a double-click.
    let now = h.ctx.input(|i| i.time);
    for i in 0..4 {
        h.input_mut().time = Some(now + 0.05 * f64::from(i + 1));
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.input_mut().events.push(button(i % 2 == 0));
        h.step();
    }
    h.input_mut().time = None;
    settle(h);
}

fn answered(h: &mut Harness<'static, App>) -> Vec<String> {
    wait(h, "tables", |a| {
        a.tables.as_ref().is_none_or(|t| !t.reads())
    });
    h.state().tables.as_ref().map_or(Vec::new(), |t| t.found())
}

fn says(h: &Harness<'static, App>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

/// Steps until the panel says something.
fn wait_until_said(h: &mut Harness<'static, App>, text: &str) {
    let start = Instant::now();
    while !says(h, text) {
        assert!(start.elapsed() < Duration::from_secs(60), "no {text:?}");
        std::thread::sleep(Duration::from_millis(50));
        h.step();
    }
}

/// Types a place into the open panel and presses Enter.
fn enter(h: &mut Harness<'static, App>, text: &str) {
    h.get_by_role_and_label(Role::TextInput, "Find").focus();
    h.run_steps(2);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

fn find(h: &mut Harness<'static, App>, text: &str) -> Vec<String> {
    enter(h, text);
    answered(h)
}

/// Another file in place of one. A copy would have the time of the made-up file, which can be the
/// same for both.
fn replace(file: &Path, name: &str) {
    std::fs::write(file, std::fs::read(data(name)).unwrap()).unwrap();
}

/// Makes the selected plan run from another file than the geometry that is on the map.
fn prepared(h: &mut Harness<'static, App>, dir: &Path, name: &str) {
    let path = dir.join("M.p04.tmp.hdf");
    replace(&path, name);
    let project = Arc::make_mut(h.state_mut().project.as_mut().unwrap());
    project.plans[3].input = Input::Ready {
        path,
        kind: InputKind::PreSolve,
        newer_sources: Vec::new(),
        passed_over: None,
        companions: Default::default(),
    };
}

/// Clicks a place of the sketch and returns what the panel says.
fn click_at(h: &mut Harness<'static, App>, name: &str, x: f64, y: f64) -> Vec<String> {
    let at = h.state().map.seen_at(model(name, x, y));
    click(h, at);
    answered(h)
}

#[test]
fn a_click_finds_the_place_and_leaves_the_map_where_it_is() {
    let _window = one_window();
    for name in ["places", "places-metric", "places-degrees"] {
        let (mut h, dir) = opened(name, "tables-click", SIZE, 1.0);
        let before = h.state().map.camera();
        for (x, y, places) in [
            // The face between the two cells bends into the second one.
            (112.0, 150.0, &["Cell 0 in West"][..]),
            (120.0, 150.0, &["Face 1 in West"]),
            (130.0, 150.0, &["Cell 2 in West"]),
            (110.0, 116.0, &["Face 1 in West"]),
            // From outside, at the outer edge.
            (-3.0, 160.0, &["Face 3 in West"]),
            // The same numbers in the other area.
            (325.0, 125.0, &["Cell 0 in East"]),
            (375.0, 125.0, &["Cell 1 in East"]),
            (350.0, 125.0, &["Face 7 in East"]),
            (425.0, 125.0, &["Storage area Basin", "Cell 2 in East"]),
            (50.0, 235.0, &["Cross section White / Upper / 900"]),
            (-40.0, 251.0, &["Cross section White / Upper / 1000"]),
            (50.0, -50.0, &["Storage area Lake"]),
            (275.0, 60.0, &[NOTHING]),
        ] {
            assert_eq!(click_at(&mut h, name, x, y), places, "{name} {x} {y}");
            // It is the same in the file, or it would not be marked.
            let marked = !h.state().map.mark.is_empty();
            assert_eq!(
                marked,
                places.len() == 1 && places != [NOTHING],
                "{places:?}"
            );
        }
        // Two faces meet here, and the cell is there too.
        let mut corner = click_at(&mut h, name, 199.0, 198.0);
        corner.sort();
        assert_eq!(
            corner,
            ["Cell 2 in West", "Face 6 in West", "Face 7 in West"]
        );
        picture(&mut h, &format!("tables, several, {name}"));
        press(&mut h, "Face 6 in West");
        assert_eq!(answered(&mut h), ["Face 6 in West"]);
        assert_eq!(h.state().map.camera(), before, "{name}: the map moved");
        assert!(!h.state().map.popup_is_seen());
        // In a view that is turned and tilted, the same.
        for (bearing, pitch) in [(70.0, 0.0), (-20.0, 50.0)] {
            h.state_mut().map.turn_view(bearing, pitch);
            settle(&mut h);
            for (x, y, place) in [
                (112.0, 150.0, "Cell 0 in West"),
                (120.0, 150.0, "Face 1 in West"),
                (375.0, 125.0, "Cell 1 in East"),
                (50.0, -50.0, "Storage area Lake"),
            ] {
                let found = click_at(&mut h, name, x, y);
                assert_eq!(found, [place], "{name} {bearing} {pitch}");
            }
        }
        picture(&mut h, &format!("tables, tilted, {name}"));
        drop(h);
        remove(&dir);
    }
}

#[test]
fn a_double_click_and_dragging_do_what_they_did() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-double", SIZE, 1.0);
    let before = h.state().map.camera();
    let nothing = h.state().map.seen_at(model("places", 275.0, 60.0));
    click(&mut h, nothing);
    assert!(h.state().tables.is_none());
    let at = h.state().map.seen_at(model("places", 150.0, 150.0));
    double_click(&mut h, at);
    let zoomed = h.state().map.camera();
    assert!(zoomed.res < 0.7 * before.res, "{before:?} {zoomed:?}");
    // It asks for no table.
    assert!(h.state().tables.is_none());
    h.drag_at(at);
    h.step();
    h.hover_at(at + egui::vec2(60.0, 20.0));
    h.step();
    h.drop_at(at + egui::vec2(60.0, 20.0));
    settle(&mut h);
    assert_ne!(h.state().map.camera(), zoomed);
    assert!(h.state().tables.is_none());
    drop(h);
    remove(&dir);
}

#[test]
fn a_double_click_keeps_the_table_that_was_open() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-double-open", SIZE, 1.0);
    let other = model("places", 180.0, 150.0);
    assert_eq!(click_at(&mut h, "places", 80.0, 180.0), ["Cell 0 in West"]);
    let mark = h.state().map.mark.clone();
    let zoom = h.state().map.camera().res;
    let at = h.state().map.seen_at(other);
    double_click(&mut h, at);
    assert_eq!(answered(&mut h), ["Cell 0 in West"]);
    assert_eq!(h.state().map.mark, mark);
    assert!(h.state().map.camera().res < 0.7 * zoom);
    h.get_by_label("Cell 0 in West");
    // Nothing older comes back when the first click fell into the reading of the map.
    let ctx = h.ctx.clone();
    click_at(&mut h, "places", 80.0, 180.0);
    find(&mut h, "cell 1 east");
    h.state_mut().click_map(Click::Double, &ctx);
    assert_eq!(answered(&mut h), ["Cell 1 in East"]);
    // A list to choose from stays too, and one click still takes the next place.
    h.state_mut().map.zoom_out(2.0);
    settle(&mut h);
    assert_eq!(click_at(&mut h, "places", 199.0, 198.0).len(), 3);
    let at = h.state().map.seen_at(other);
    double_click(&mut h, at);
    assert_eq!(answered(&mut h).len(), 3);
    h.get_by_label("Face 6 in West");
    assert_eq!(click_at(&mut h, "places", 180.0, 150.0), ["Cell 2 in West"]);
    drop(h);
    remove(&dir);
}

#[test]
fn a_feature_without_a_table_still_says_what_it_is() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-feature", SIZE, 1.0);
    // A breakline.
    let line = h.state().map.seen_at(model("places", 275.0, 150.0));
    click(&mut h, line);
    assert!(h.state().map.popup_is_seen());
    assert!(h.state().tables.is_none());
    h.run_steps(3);
    picture(&mut h, "tables, a feature without a table");
    // Where there is a table, the panel answers alone.
    assert_eq!(click_at(&mut h, "places", 80.0, 180.0), ["Cell 0 in West"]);
    assert!(!h.state().map.popup_is_seen());
    let line = h.state().map.seen_at(model("places", 275.0, 150.0));
    click(&mut h, line);
    assert_eq!(answered(&mut h), [NOTHING]);
    assert!(h.state().map.popup_is_seen());
    drop(h);
    remove(&dir);
}

#[test]
fn the_map_stays_where_it_is_when_the_panel_comes_and_goes() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-still", SIZE, 1.0);
    h.state_mut().plan_panel = false;
    h.state_mut().layer_panel = false;
    settle(&mut h);
    let place = model("places", 150.0, 150.0);
    for pitch in [0.0, 50.0] {
        h.state_mut().map.turn_view(20.0, pitch);
        settle(&mut h);
        let wide = h.state().map.drawn_at().unwrap().0;
        let before = h.state().map.seen_at(place);
        click_at(&mut h, "places", 150.0, 150.0);
        assert!(h.state().map.drawn_at().unwrap().0.width() < wide.width() - 200.0);
        assert!(h.state().map.seen_at(place).distance(before) < 0.5);
        press(&mut h, "Close");
        h.run_steps(3);
        assert_eq!(h.state().map.drawn_at().unwrap().0, wide);
        assert!(h.state().map.seen_at(place).distance(before) < 0.5);
        // The place under the pointer stays there, though the panel is there between the clicks.
        double_click(&mut h, before);
        assert!(h.state().tables.is_none());
        assert!(h.state().map.seen_at(place).distance(before) < 0.5);
    }
    drop(h);
    remove(&dir);
}

#[test]
fn cells_too_small_to_be_drawn_say_how_much_closer() {
    let _window = one_window();
    let name = "places";
    let (mut h, dir) = opened(name, "tables-far", SIZE, 1.0);
    let zoom = |h: &mut Harness<'static, App>, by| {
        h.state_mut().map.zoom_out(by);
        settle(h);
    };
    zoom(&mut h, 20.0);
    let said = click_at(&mut h, name, 375.0, 125.0);
    let [said] = said.as_slice() else {
        panic!("not one answer: {said:?}");
    };
    let closer = said
        .strip_prefix("The cells are too small to tell apart here. Zoom in, about ")
        .and_then(|s| s.strip_suffix(" times closer."));
    let closer: f64 = closer.and_then(|n| n.parse().ok()).expect(said);
    h.get_by_label(said);
    for other in ["Copy", "There are several places here:"] {
        assert!(h.query_by_label(other).is_none(), "{other}");
    }
    assert!(h.state().map.mark.is_empty() && !h.state().map.popup_is_seen());
    picture(&mut h, "tables, cells too small");
    assert_eq!(click_at(&mut h, name, 50.0, -90.0), ["Storage area Lake"]);
    zoom(&mut h, 1.0 / closer);
    let found = click_at(&mut h, name, 375.0, 125.0);
    assert!(
        found.contains(&"Cell 1 in East".into()),
        "{closer} {found:?}"
    );
    drop(h);
    remove(&dir);
}

#[test]
fn the_keyboard_alone_finds_a_place_and_closes_the_panel() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-keys", SIZE, 1.0);
    let before = h.state().map.camera();
    let open = |h: &mut Harness<'static, App>| {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num5);
        h.run_steps(3);
        answered(h)
    };
    assert_eq!(open(&mut h), [""; 0]);
    h.get_by_label_contains("Click a cell, a face");
    picture(&mut h, "tables, nothing chosen");
    // Enter takes no place while several fit, and the typing goes on.
    let write = |h: &mut Harness<'static, App>, text: &str| {
        h.event(egui::Event::Text(text.into()));
        h.run_steps(3);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        answered(h)
    };
    assert_eq!(write(&mut h, "cell 2"), [""; 0]);
    h.get_by_label("Several places fit. Choose one, or type more of its name.");
    for place in ["Cell 2 in East", "Cell 2 in West"] {
        h.get_by_label(place);
    }
    picture(&mut h, "tables, several fit");
    assert_eq!(write(&mut h, " west"), ["Cell 2 in West"]);
    assert_eq!(h.state().map.mark.len(), 5);
    // A ghost cell is found by its number only, and says why it has no table.
    assert_eq!(find(&mut h, "cell 4 west"), ["Cell 4 in West"]);
    h.get_by_label("No table: A ghost cell has no table.");
    picture(&mut h, "tables, ghost cell");
    assert_eq!(h.state().map.camera(), before);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().tables.is_none() && h.state().map.mark.is_empty());
    // The first press leaves the field, as in the other panels.
    open(&mut h);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().tables.is_some());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().tables.is_none());
    drop(h);
    remove(&dir);
}

#[test]
fn the_panel_shows_the_numbers_of_the_place() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-panel", SIZE, 1.0);
    // The last row of each table has a number that is only there.
    for (x, y, place, only, copied) in [
        (
            150.0,
            150.0,
            "cell",
            "Volume (ft³): 102",
            "Water surface (ft)\tVolume (ft³)\n1\t0\n2\t102",
        ),
        (
            120.0,
            150.0,
            "face",
            "Area (ft²): 101",
            "1\t0\t0\t0.05\n2\t101\t100\t0.035",
        ),
        (
            350.0,
            125.0,
            "face in the other area",
            "Area (ft²): 207",
            "1\t0\t0\t0.05\n2\t207\t100\t0.035",
        ),
        (
            50.0,
            235.0,
            "section",
            "Conveyance (channel) (ft³/s): 0.12345679",
            "2\t302\t0.12345679",
        ),
        (
            50.0,
            -50.0,
            "storage area",
            "Volume (acre-feet): 401",
            "Volume (acre-feet)\tWater surface (ft)\n0\t1\n401\t2",
        ),
        (
            200.0,
            -50.0,
            "simple storage area",
            "Area: 5 acres",
            "Area (acres)\t5\nLowest level (ft)\t2",
        ),
    ] {
        click_at(&mut h, "places", x, y);
        // A cell with a storage area over it, a face with a section: not here.
        picture(&mut h, &format!("tables, {place}"));
        h.get_all_by_label(only).next().unwrap();
        h.get_by_label("Copy").click();
        h.step();
        let commands = &h.output().platform_output.commands;
        let text = commands.iter().find_map(|c| match c {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        });
        assert!(text.unwrap().ends_with(copied), "{place}");
        // On the screen the longest of these is rounded, and says so.
        let rounded =
            h.output().shapes.iter().any(
                |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "≈ 0.123457"),
            );
        assert_eq!(rounded, place == "section");
    }
    click_at(&mut h, "places", 120.0, 150.0);
    pick(&mut h, "Area", "Wetted Perimeter");
    picture(&mut h, "tables, face by perimeter");
    h.get_by_label("Wetted Perimeter by Water surface, 2 rows");
    // The next face keeps the column.
    click_at(&mut h, "places", -1.0, 150.0);
    h.get_by_label("Wetted Perimeter by Water surface, 2 rows");
    h.state_mut().settings.dark = true;
    h.run_steps(3);
    picture(&mut h, "tables, dark");
    drop(h);
    remove(&dir);
}

const INPUT: &str = "input, not computed, M.p04.tmp.hdf";
const GEOMETRY: &str = "Project, M.g02.hdf";

#[test]
fn the_tables_come_from_the_file_the_plan_would_run_from_or_a_chosen_one() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-files", SIZE, 1.0);
    // Its mesh is not the one on the map: a corner was moved.
    prepared(&mut h, &dir, "places-moved");
    assert_eq!(click_at(&mut h, "places", 80.0, 180.0), ["Cell 0 in West"]);
    click_at(&mut h, "places", 160.0, 150.0);
    refused(&mut h, "Cell 2 in West");
    picture(&mut h, "tables, another mesh");
    pick(&mut h, INPUT, GEOMETRY);
    assert_eq!(answered(&mut h), ["Cell 2 in West"]);
    h.get_by_label("Copy");
    drop(h);
    remove(&dir);
}

/// The panel says why there are no numbers, and shows nothing of the place but its name.
fn no_numbers(h: &mut Harness<'static, App>, why: &str) {
    answered(h);
    wait_until_said(h, why);
    for button in ["Copy", "Zoom to it"] {
        assert!(h.query_by_label(button).is_none(), "{button}, but {why}");
    }
    assert!(h.query_by_role(Role::Table).is_none() && !says(h, "Lowest ground"));
    assert!(h.state().map.mark.is_empty());
}

/// A place that is another one in its file than on the map.
fn refused(h: &mut Harness<'static, App>, place: &str) {
    no_numbers(
        h,
        &format!("{place} is not the same in this file as on the map"),
    );
    h.get_by_label_contains("Choose another file under Tables of, or reload the map");
}

/// A place whose number or name another one has now.
fn not_the_chosen(h: &mut Harness<'static, App>, place: &str) {
    no_numbers(
        h,
        &format!("{place} is not the same in this file as when it was chosen"),
    );
    h.get_by_label_contains("Choose it again on the map or with Find.");
}

/// Reads the file on the map again after another one took its place.
fn reload(h: &mut Harness<'static, App>, file: &Path, name: &str) {
    replace(file, name);
    let ctx = h.ctx.clone();
    h.state_mut().load_map(file.to_owned(), &ctx);
    wait(h, "map", |a| a.map_job.is_none());
    assert_eq!(h.state().error(), None);
    answered(h);
}

/// `places-exchanged` has every kind of place of `places-several` under another's number or name.
/// However one was chosen, and in whichever way the other is then met, only the chosen one's numbers
/// are shown.
#[test]
fn a_number_that_another_place_has_now_shows_no_numbers() {
    let _window = one_window();
    let (mut h, dir) = opened("places-several", "tables-exchanged", SIZE, 1.0);
    let file = dir.join("M.g02.hdf");
    prepared(&mut h, &dir, "places-exchanged");
    click_at(&mut h, "places", 325.0, 125.0);
    pick(&mut h, INPUT, GEOMETRY);
    answered(&mut h);
    let far = h.state().map.camera().res;
    let volume = |n: u32| format!("Volume (ft³): {n}");
    let area = |n: u32| format!("Area (ft²): {n}");
    let water = |n: u32| format!("Volume (acre-feet): {n}");
    let flow = |n: &str| format!("Conveyance (channel) (ft³/s): {n}");
    let (small, large) = (flow("0.12345679"), flow("3300000.5"));
    let section = "Cross section White / Upper / 900";
    // Where a click finds it alone and where among others, its middle, and the last number of its
    // table and of the other's.
    for (place, typed, alone, among, middle, own, other) in [
        (
            "Cell 0 in East",
            "cell 0 east",
            Some((325.0, 125.0)),
            Some((349.0, 102.0)),
            (325.0, 125.0),
            volume(200),
            volume(201),
        ),
        (
            "Face 4 in West",
            "face 4 west",
            Some((150.0, 100.0)),
            Some((199.0, 101.0)),
            (150.0, 100.0),
            area(104),
            area(105),
        ),
        (
            section,
            "upper 900",
            Some((50.0, 235.0)),
            Some((50.0, 200.0)),
            (50.0, 150.0),
            small,
            large,
        ),
        (
            "Storage area Lake",
            "lake",
            Some((50.0, -50.0)),
            None,
            (200.0, -50.0),
            water(401),
            water(403),
        ),
        (
            "Storage area Basin",
            "basin",
            None,
            Some((425.0, 125.0)),
            (425.0, 125.0),
            water(403),
            water(401),
        ),
    ] {
        let shown = |h: &mut Harness<'static, App>, number: &str| {
            assert_eq!(answered(h), [place]);
            assert!(h.query_all_by_label(number).next().is_some(), "{number}");
            h.get_by_label("Copy");
            assert!(!h.state().map.mark.is_empty(), "{place}");
        };
        // The map has the same cell with both faces, and every other place elsewhere.
        let other_file = |h: &mut Harness<'static, App>| match place {
            "Face 4 in West" => not_the_chosen(h, place),
            _ => refused(h, place),
        };
        for way in ["typed", "alone", "among"] {
            match (way, alone, among) {
                ("typed", ..) => drop(find(&mut h, typed)),
                ("alone", Some((x, y)), _) => drop(click_at(&mut h, "places", x, y)),
                ("among", _, Some((x, y))) => {
                    let several = click_at(&mut h, "places", x, y);
                    assert!(several.len() > 1, "{several:?}");
                    press(&mut h, place);
                }
                _ => continue,
            }
            shown(&mut h, &own);
            // Another file.
            pick(&mut h, GEOMETRY, INPUT);
            other_file(&mut h);
            if way == "typed" {
                let what = place.split(' ').next().unwrap();
                picture(&mut h, &format!("tables, another place now, {what}"));
            }
            pick(&mut h, INPUT, GEOMETRY);
            shown(&mut h, &own);
            // Read again.
            replace(&file, "places-exchanged");
            wait_until_said(&mut h, "Out of date");
            press(&mut h, "Read again");
            other_file(&mut h);
            // The map is of the same file again, and then of the other one.
            reload(&mut h, &file, "places-several");
            shown(&mut h, &own);
            reload(&mut h, &file, "places-exchanged");
            not_the_chosen(&mut h, place);
            // Chosen again, it is the other place.
            find(&mut h, typed);
            shown(&mut h, &other);
            reload(&mut h, &file, "places-several");
            not_the_chosen(&mut h, place);
        }
        find(&mut h, typed);
        shown(&mut h, &own);
        press(&mut h, "Zoom to it");
        h.run_steps(4);
        let map = h.state().map.drawn_at().unwrap().0;
        let (x, y) = middle;
        let there = h.state().map.seen_at(model("places", x, y));
        assert!(there.distance(map.center()) < 3.0, "{place}: {there:?}");
        // Back to the whole model.
        let near = h.state().map.camera().res;
        let whole = model("places", 200.0, 75.0);
        h.state_mut().map.look_at(whole, near / far);
        settle(&mut h);
    }
    drop(h);
    remove(&dir);
}

#[test]
fn a_reload_of_the_map_leaves_no_place_that_was_not_compared_with_the_old_one() {
    let _window = one_window();
    let (mut h, dir) = opened("places-several", "tables-not-compared", SIZE, 1.0);
    let file = dir.join("M.g02.hdf");
    // The map is read again before the answer is there.
    let meanwhile = |h: &mut Harness<'static, App>, choose: &dyn Fn(&mut Harness<'static, App>)| {
        let count = Arc::new(());
        let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
        choose(h);
        replace(&file, "places-exchanged");
        let ctx = h.ctx.clone();
        h.state_mut().load_map(file.clone(), &ctx);
        wait_for_map(h);
        assert!(h.state().tables.as_ref().unwrap().job.is_some());
        drop(held);
        answered(h)
    };
    // From the list, its line is known.
    click_at(&mut h, "places", 199.0, 101.0);
    meanwhile(&mut h, &|h| press(h, "Face 4 in West"));
    not_the_chosen(&mut h, "Face 4 in West");
    // Typed, clicked or refused, nothing is known of it.
    reload(&mut h, &file, "places-several");
    assert_eq!(meanwhile(&mut h, &|h| enter(h, "face 4 west")), [""; 0]);
    no_numbers(&mut h, "Click a cell, a face");
    reload(&mut h, &file, "places-several");
    let at = h.state().map.seen_at(model("places", 325.0, 125.0));
    assert_eq!(meanwhile(&mut h, &|h| ask(h, at)), [""; 0]);
    no_numbers(&mut h, "Click a cell, a face");
    reload(&mut h, &file, "places-several");
    prepared(&mut h, &dir, "places-moved");
    h.state_mut().close_tables();
    click_at(&mut h, "places", 160.0, 150.0);
    refused(&mut h, "Cell 2 in West");
    reload(&mut h, &file, "places-moved");
    no_numbers(&mut h, "Click a cell, a face");
    drop(h);
    remove(&dir);
}

#[test]
fn a_plan_that_has_other_files_now_empties_the_panel() {
    let _window = one_window();
    let (mut h, dir) = opened("places-several", "tables-other-files", SIZE, 1.0);
    let plan = dir.join("M.p04");
    let text = std::fs::read_to_string(&plan).unwrap();
    // The project is read again, and the plan names a geometry. The map stays, as it doesn't show the
    // plan's input.
    let names = |h: &mut Harness<'static, App>, geometry: &str| {
        std::fs::write(&plan, text.replace("=g02", geometry)).unwrap();
        read_again(h);
        h.run_steps(3);
    };
    let at = h.state().map.seen_at(model("places", 150.0, 100.0));
    let count = Arc::new(());
    for (made, reading) in [(false, false), (false, true), (true, false), (true, true)] {
        names(&mut h, "=g02");
        prepared(&mut h, &dir, "places-several");
        ask(&mut h, at);
        answered(&mut h);
        pick(&mut h, INPUT, GEOMETRY);
        assert_eq!(answered(&mut h), ["Face 4 in West"]);
        h.get_by_label("Area (ft²): 104");
        let held = reading.then(|| turns::TABLES.turn(false, &Arc::downgrade(&count)));
        if reading {
            ask(&mut h, at);
        }
        let why = if made {
            replace(&dir.join("M.g01.hdf"), "places-exchanged");
            "Click a cell, a face"
        } else {
            "This plan has no file with a geometry yet."
        };
        std::fs::remove_file(dir.join("M.p04.tmp.hdf")).unwrap();
        names(&mut h, "=g01");
        drop(held);
        no_numbers(&mut h, why);
        picture(&mut h, &format!("tables, other files, {made}"));
    }
    h.get_by_value("Project, M.g01.hdf");
    find(&mut h, "face 4 west");
    h.get_by_label("Area (ft²): 105");
    // Nothing is new in the plan.
    read_again(&mut h);
    h.run_steps(3);
    h.get_by_label("Area (ft²): 105");
    drop(h);
    remove(&dir);
}

#[test]
fn several_parts_and_a_space_after_a_name_hide_no_place_and_no_difference() {
    let _window = one_window();
    let (mut h, dir) = opened("places-several", "tables-several", SIZE, 1.0);
    let shown = |h: &Harness<'static, App>, lines: usize| {
        h.get_by_label("Copy");
        h.get_by_label("Zoom to it");
        assert_eq!(h.state().map.mark.len(), lines);
    };
    let (lake, section) = ("Storage area Lake", "Cross section White / Upper / 900");
    for (x, y, place, lines) in [
        (20.0, -50.0, lake, 3),
        // Its island, and its second basin.
        (50.0, -50.0, lake, 3),
        (350.0, -50.0, lake, 3),
        (50.0, 80.0, section, 2),
        (50.0, 235.0, section, 2),
        (80.0, 180.0, "Cell 0 in West", 4),
        (120.0, 150.0, "Face 1 in West", 1),
    ] {
        assert_eq!(click_at(&mut h, "places", x, y), [place], "{x} {y}");
        shown(&h, lines);
        if x == 350.0 {
            picture(&mut h, "tables, a storage area of several parts");
        }
    }
    for (typed, place, lines) in [
        ("lake", lake, 3),
        ("upper 900", section, 2),
        ("cell 2 west", "Cell 2 in West", 5),
        ("face 5 west", "Face 5 in West", 1),
    ] {
        assert_eq!(find(&mut h, typed), [place]);
        shown(&h, lines);
    }
    // In this file there are no such parts and spaces, and other places.
    prepared(&mut h, &dir, "places-moved");
    pick(&mut h, GEOMETRY, INPUT);
    // The new file first answers for the previous face, before the next search.
    answered(&mut h);
    h.get_by_value(INPUT);
    for (typed, place) in [
        ("lake", lake),
        ("upper 900", section),
        ("cell 2 west", "Cell 2 in West"),
        ("face 5 west", "Cell 2 in West"),
    ] {
        find(&mut h, typed);
        refused(&mut h, place);
    }
    find(&mut h, "cell 0 west");
    shown(&h, 4);
    drop(h);
    remove(&dir);
}

#[test]
fn enter_counts_also_while_the_file_is_still_being_read() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-enter", SIZE, 1.0);
    prepared(&mut h, &dir, "places");
    click_at(&mut h, "places", 80.0, 180.0);
    let count = Arc::new(());
    let (lake, cell) = ("Storage area Lake", "Cell 1 in East");
    for (from, to, clicked, place) in [
        (INPUT, GEOMETRY, false, lake),
        // What was done last counts.
        (GEOMETRY, INPUT, true, cell),
    ] {
        let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
        pick(&mut h, from, to);
        enter(&mut h, "lake");
        if clicked {
            let at = h.state().map.seen_at(model("places", 375.0, 125.0));
            click(&mut h, at);
        }
        assert!(held.is_some() && h.state().tables.as_ref().unwrap().reads());
        drop(held);
        let found = |a: &App| a.tables.as_ref().unwrap().found();
        wait(&mut h, place, |a| found(a) == [place]);
        h.run_steps(5);
        assert_eq!(answered(&mut h), [place]);
    }
    drop(h);
    remove(&dir);
}

#[test]
fn enter_does_not_count_later_than_a_person_expects() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-enter-later", SIZE, 1.0);
    prepared(&mut h, &dir, "places");
    let (cell, geometry) = ("Cell 0 in West", dir.join("M.g02.hdf"));
    assert_eq!(click_at(&mut h, "places", 80.0, 180.0), [cell]);
    // The person goes back into the field to change what is there.
    let count = Arc::new(());
    let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
    pick(&mut h, INPUT, GEOMETRY);
    enter(&mut h, "lake");
    h.get_by_role_and_label(Role::TextInput, "Find").focus();
    h.run_steps(3);
    assert!(held.is_some() && h.state().tables.as_ref().unwrap().reads());
    drop(held);
    answered(&mut h);
    h.run_steps(5);
    assert_eq!(answered(&mut h), [cell]);
    let typed =
        |h: &Harness<'static, App>| h.get_by_role_and_label(Role::TextInput, "Find").value();
    assert_eq!(typed(&h).as_deref(), Some("lake"));
    // Nothing was being read, because the file can't be read.
    cut_off(&geometry);
    wait_until_said(&mut h, "Read again");
    press(&mut h, "Read again");
    answered(&mut h);
    h.get_by_label_contains("The file isn't complete");
    enter(&mut h, " ");
    replace(&geometry, "places");
    press(&mut h, "Read again");
    answered(&mut h);
    h.run_steps(5);
    assert_eq!(answered(&mut h), [cell]);
    assert_eq!(typed(&h).as_deref().map(str::trim), Some("lake"));
    drop(h);
    remove(&dir);
}

#[test]
fn a_file_that_contradicts_itself_about_a_face_shows_no_numbers() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-damaged", SIZE, 1.0);
    let why = "No table: The file contradicts itself about the cells beside this face.";
    prepared(&mut h, &dir, "places-damaged");
    click_at(&mut h, "places", 80.0, 180.0);
    h.get_by_label("Copy");
    for typed in ["face 4 west", "face 5 west", "face 6 west", "face 1 west"] {
        find(&mut h, typed);
        no_numbers(&mut h, why);
    }
    picture(&mut h, "tables, a damaged file");
    // The same file under the map, and a click.
    reload(&mut h, &dir.join("M.g02.hdf"), "places-damaged");
    assert_eq!(click_at(&mut h, "places", 225.0, 130.0), ["Face 5 in West"]);
    no_numbers(&mut h, why);
    assert_eq!(click_at(&mut h, "places", 0.0, 150.0), ["Face 3 in West"]);
    h.get_by_label("Copy");
    drop(h);
    remove(&dir);
}

#[test]
fn a_section_without_length_is_seen_on_the_map() {
    let _window = one_window();
    let (mut h, dir) = opened("places-point", "tables-point", SIZE, 1.0);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num5);
    h.run_steps(3);
    answered(&mut h);
    let section = "Cross section White / Upper / 900";
    assert_eq!(find(&mut h, "upper 900"), [section]);
    h.get_by_label("Copy");
    let there = model("places", 50.0, 60.0);
    let dot = |h: &Harness<'static, App>| {
        let mut dots = h.output().shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Circle(dot) if dot.fill == MARK => Some(dot.center),
            _ => None,
        });
        dots.next().expect("nothing marks it")
    };
    h.run_steps(3);
    assert!(dot(&h).distance(h.state().map.seen_at(there)) < 1.0);
    picture(&mut h, "tables, a section without length");
    press(&mut h, "Zoom to it");
    h.run_steps(4);
    settle(&mut h);
    let map = h.state().map.drawn_at().unwrap().0;
    assert!(dot(&h).distance(map.center()) < 1.0);
    // Some of the ground around it is seen, and not the whole model.
    let across = h.state().map.camera().res * f64::from(map.width());
    assert!((10.0..100.0).contains(&across), "{across} metres");
    picture(&mut h, "tables, zoomed to a section without length");
    drop(h);
    remove(&dir);
}

#[test]
fn escape_closes_what_the_map_says_before_the_panel() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-escape", [900.0, 560.0], 2.0);
    let escape = |h: &mut Harness<'static, App>| {
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        (h.state().map.popup_is_seen(), h.state().tables.is_some())
    };
    let breakline = |h: &mut Harness<'static, App>| {
        let at = h.state().map.seen_at(model("places", 275.0, 150.0));
        click(h, at);
        assert!(h.state().map.popup_is_seen());
    };
    breakline(&mut h);
    picture(&mut h, "tables, a feature, smallest at 200 %");
    assert_eq!(escape(&mut h), (false, false));
    click_at(&mut h, "places", 80.0, 180.0);
    breakline(&mut h);
    answered(&mut h);
    assert_eq!(escape(&mut h), (false, true));
    picture(&mut h, "tables, a feature closed, smallest at 200 %");
    assert_eq!(escape(&mut h), (false, false));
    // Out of sight, it takes no key.
    click_at(&mut h, "places", 80.0, 180.0);
    breakline(&mut h);
    answered(&mut h);
    h.state_mut().map.look_at(model("places", 0.0, 0.0), 8.0);
    h.run_steps(3);
    assert_eq!(escape(&mut h), (false, false));
    drop(h);
    remove(&dir);
}

#[test]
fn another_mesh_shows_no_numbers_however_the_place_was_chosen() {
    let _window = one_window();
    // Chosen from the list where faces meet, and read again after the file was replaced.
    let (mut h, dir) = opened("places", "tables-mesh", SIZE, 1.0);
    let file = dir.join("M.g02.hdf");
    click_at(&mut h, "places", 199.0, 198.0);
    press(&mut h, "Cell 2 in West");
    answered(&mut h);
    h.get_by_label("Copy");
    replace(&file, "places-moved");
    wait_until_said(&mut h, "Out of date");
    press(&mut h, "Read again");
    refused(&mut h, "Cell 2 in West");
    // The map is read again too, and is of the same mesh. The cell is not the one that was chosen.
    reload(&mut h, &file, "places-moved");
    not_the_chosen(&mut h, "Cell 2 in West");
    assert_eq!(find(&mut h, "cell 2 west"), ["Cell 2 in West"]);
    h.get_by_label("Copy");
    assert_eq!(h.state().map.mark.len(), 5);
    // Another of the plan's files, after the map was read again.
    reload(&mut h, &file, "places");
    find(&mut h, "cell 2 west");
    h.get_by_label("Copy");
    prepared(&mut h, &dir, "places-moved");
    pick(&mut h, GEOMETRY, INPUT);
    refused(&mut h, "Cell 2 in West");
    // Typed. The cell beside a face says whether the face is the same.
    find(&mut h, "cell 2 west");
    refused(&mut h, "Cell 2 in West");
    assert_eq!(find(&mut h, "face 5 west"), ["Face 5 in West"]);
    refused(&mut h, "Cell 2 in West");
    // What is the same in both files is shown.
    assert_eq!(find(&mut h, "face 3 west"), ["Face 3 in West"]);
    h.get_by_label("Copy");
    assert_eq!(h.state().map.mark.len(), 1);
    drop(h);
    remove(&dir);
}

#[test]
fn moved_sections_and_storage_areas_show_no_numbers() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-moved", SIZE, 1.0);
    prepared(&mut h, &dir, "places-moved");
    for (y, typed, place) in [
        (235.0, "upper 900", "Cross section White / Upper / 900"),
        (-50.0, "lake", "Storage area Lake"),
    ] {
        click_at(&mut h, "places", 50.0, y);
        refused(&mut h, place);
        assert_eq!(find(&mut h, typed), [place]);
        refused(&mut h, place);
        pick(&mut h, INPUT, GEOMETRY);
        assert_eq!(answered(&mut h), [place]);
        h.get_by_label("Copy");
        pick(&mut h, GEOMETRY, INPUT);
        refused(&mut h, place);
    }
    drop(h);
    remove(&dir);
}

#[test]
fn the_same_corners_joined_otherwise_are_another_shape() {
    let line = |points: &[usize]| {
        let corners = [(0., 0.), (4., 0.), (4., 4.), (0., 4.), (2., 1.)];
        let points = points
            .iter()
            .map(|i| Coord::new(corners[*i].0, corners[*i].1));
        points.collect::<Vec<_>>()
    };
    let drawn = [line(&[0, 1, 2, 3, 4, 0])];
    // The faces of a cell come one by one, and each from either end.
    let faces = [
        line(&[4, 3]),
        line(&[1, 2, 3]),
        line(&[0, 1]),
        line(&[0, 4]),
    ];
    assert_eq!(outline(&drawn), outline(&faces));
    // The notch is in another side.
    assert_ne!(outline(&drawn), outline(&[line(&[0, 4, 1, 2, 3, 0])]));
    // A side without a length changes nothing, but a shape that has no other is somewhere.
    assert_eq!(outline(&[line(&[0, 1])]), outline(&[line(&[0, 1, 1])]));
    assert_ne!(outline(&[line(&[0, 0])]), outline(&[line(&[1, 1])]));
    assert_ne!(outline(&[line(&[0])]), outline(&[line(&[1])]));
}

#[test]
fn zoom_to_it_brings_the_place_to_the_middle_of_the_map() {
    let _window = one_window();
    // On the ground, without a place, and in degrees.
    for name in ["places", "places-metric", "places-degrees"] {
        let (mut h, dir) = opened(name, "tables-zoom", SIZE, 1.0);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num5);
        h.run_steps(3);
        answered(&mut h);
        for (typed, bearing, pitch) in [
            ("cell 2 west", 0.0, 0.0),
            ("face 5 west", 0.0, 0.0),
            ("upper 1000", 0.0, 0.0),
            ("cell 1 east", 70.0, 50.0),
        ] {
            h.state_mut().map.turn_view(bearing, pitch);
            assert_eq!(find(&mut h, typed).len(), 1);
            press(&mut h, "Zoom to it");
            h.run_steps(4);
            assert_eq!(h.state().error(), None, "{name} {typed}");
            let map = h.state().map.drawn_at().unwrap().0;
            let mark = h.state().map.mark_on_screen().expand(1.0);
            assert!(mark.contains(map.center()), "{name} {typed}: {mark:?}");
            let part = (mark.size() / map.size()).max_elem();
            assert!((0.19..0.6).contains(&part), "{name} {typed}: {part}");
            if typed == "cell 2 west" {
                settle(&mut h);
                picture(&mut h, &format!("tables, zoomed to a place, {name}"));
            }
        }
        drop(h);
        remove(&dir);
    }
    // What RustGIS says about numbers that are not on the Earth is not for the user.
    let beyond = Map::default().zoom(Extent::new(200.0, 10.0, 210.0, 20.0));
    let said = beyond.unwrap_err();
    assert!(!said.contains("minLon"), "{said}");
}

/// The lines that are painted around the place whose tables are shown.
fn painted(h: &Harness<'static, App>) -> Vec<Vec<egui::Pos2>> {
    let shapes = h.output().shapes.iter();
    let marks = shapes.filter_map(|s| match &s.shape {
        egui::Shape::Path(p) if p.stroke.color == egui::epaint::ColorMode::Solid(MARK) => {
            Some(p.points.clone())
        }
        egui::Shape::LineSegment { points, stroke } if stroke.color == MARK => {
            Some(points.to_vec())
        }
        _ => None,
    });
    marks.collect()
}

#[test]
fn a_line_that_ends_behind_the_camera_is_clicked_and_marked() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-behind", SIZE, 1.0);
    let line = "Cross section White / Upper / 1000";
    let on_it = model("places", 100.0, 250.0);
    h.state_mut().map.look_at(on_it, 15.0);
    // Along the section, once from each end.
    for (bearing, end) in [(60.0, -50.0), (240.0, 250.0)] {
        h.state_mut().map.turn_view(bearing, 60.0);
        settle(&mut h);
        let end = model("places", end, 250.0);
        assert!(!h.state().map.in_front(end), "{bearing}");
        assert_eq!(click_at(&mut h, "places", 100.0, 250.0), [line]);
        h.run_steps(3);
        picture(
            &mut h,
            &format!("tables, from behind the camera, {bearing}"),
        );
        // It is painted where it was clicked, and on to the edge of the map.
        let at = h.state().map.seen_at(on_it);
        let all = painted(&h);
        let map = h.state().map.drawn_at().unwrap().0;
        let through = all.iter().flat_map(|l| l.windows(2)).any(|l| {
            let ends = [l[0], l[1]];
            let near = egui::emath::Rangef::new(ends[0].y.min(ends[1].y), ends[0].y.max(ends[1].y));
            let part = (at.y - ends[0].y) / (ends[1].y - ends[0].y);
            let x = ends[0].x + part * (ends[1].x - ends[0].x);
            near.contains(at.y) && near.max > map.bottom() && (x - at.x).abs() < 1.0
        });
        assert!(through, "{bearing}: {all:?}");
    }
    drop(h);
    remove(&dir);
}

#[test]
fn the_table_is_seen_without_scrolling_and_the_settings_are_below_it() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-settings", SIZE, 1.0);
    click_at(&mut h, "places", 120.0, 150.0);
    let end = |h: &Harness<'static, App>| {
        let last = h.get_all_by_label("Area (ft²): 101").last();
        last.unwrap().rect().bottom()
    };
    let layers = h.get_by_label("Features").rect().top();
    assert!(end(&h) < layers, "the table ends at {}", end(&h));
    let settings = [
        "One roughness for the whole cell: Yes",
        "Roughness changes along a face: No",
        "Laminar Depth: 0.2",
        "Min Face Length Ratio: 0.05",
    ];
    for setting in settings {
        assert!(!says(&h, setting), "{setting}");
    }
    let title = "Settings of the 2D area";
    assert!(h.get_by_label(title).rect().top() > end(&h));
    h.get_by_label(title).scroll_to_me();
    h.run_steps(5);
    press(&mut h, title);
    h.run_steps(10);
    h.get_by_label(settings[3]).scroll_to_me();
    h.run_steps(5);
    picture(&mut h, "tables, settings of the area");
    for setting in settings {
        h.get_by_label(setting);
    }
    drop(h);
    remove(&dir);
}

#[test]
fn a_place_the_map_does_not_show_says_so() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-elsewhere", SIZE, 1.0);
    prepared(&mut h, &dir, "tables");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num5);
    h.run_steps(3);
    answered(&mut h);
    assert_eq!(find(&mut h, "cell 0 pool"), ["Cell 0 in Pool"]);
    h.get_by_label("Copy");
    h.get_by_label("The map doesn't show this place.");
    assert!(h.query_by_label("Zoom to it").is_none());
    assert!(h.state().map.mark.is_empty());
    picture(&mut h, "tables, not on the map");
    drop(h);
    remove(&dir);
}

#[test]
fn a_file_without_tables_says_who_makes_them() {
    let _window = one_window();
    let (mut h, dir) = opened("places-no-tables", "tables-none", SIZE, 1.0);
    assert_eq!(click_at(&mut h, "places", 150.0, 150.0), ["Cell 2 in West"]);
    h.get_by_label_contains("No table: HEC-RAS or fast-preprocess needs to make the tables");
    assert_eq!(h.state().map.mark.len(), 5);
    picture(&mut h, "tables, no tables");
    // A cell or face can't be found here by its number.
    find(&mut h, "cell 2 west");
    h.get_by_label_contains("This file has no tables: HEC-RAS or fast-preprocess");
    drop(h);
    remove(&dir);
}

#[test]
fn a_file_that_was_replaced_is_out_of_date_until_it_is_read_again() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-replaced", SIZE, 1.0);
    click_at(&mut h, "places", 150.0, 150.0);
    // The file is not held open.
    let file = dir.join("M.g02.hdf");
    std::fs::remove_file(&file).unwrap();
    replace(&file, "places-no-tables");
    wait_until_said(&mut h, "Out of date");
    picture(&mut h, "tables, out of date");
    h.get_by_label("Volume (ft³): 102");
    press(&mut h, "Read again");
    assert_eq!(answered(&mut h), ["Cell 2 in West"]);
    assert!(h.query_by_label_contains("Out of date").is_none());
    h.get_by_label_contains("No table: HEC-RAS or fast-preprocess");
    // It is read again too while something is typed, which stays.
    replace(&file, "places");
    wait_until_said(&mut h, "Out of date");
    h.get_by_role(Role::TextInput).focus();
    h.run_steps(2);
    h.event(egui::Event::Text("cell 2".into()));
    h.run_steps(3);
    press(&mut h, "Read again");
    answered(&mut h);
    assert!(h.query_by_label_contains("Out of date").is_none());
    h.get_by_label_contains("Several places fit");
    // Gone for good, it is an error with the same button.
    std::fs::remove_file(&file).unwrap();
    click_at(&mut h, "places", 80.0, 180.0);
    h.get_by_label("Read again");
    picture(&mut h, "tables, file gone");
    drop(h);
    remove(&dir);
}

fn cut_off(file: &Path) {
    let file = std::fs::OpenOptions::new().write(true).open(file).unwrap();
    file.set_len(5000).unwrap();
}

#[test]
fn a_warning_stays_above_the_numbers_and_stops_copying() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-warning", [900.0, 600.0], 1.5);
    let file = dir.join("M.g02.hdf");
    click_at(&mut h, "places", 120.0, 150.0);
    h.key_press(egui::Key::End);
    h.run_steps(5);
    cut_off(&file);
    wait_until_said(&mut h, "Out of date");
    h.run_steps(5);
    picture(&mut h, "tables, out of date, end");
    let above = h.get_by_label("Geometry tables").rect().bottom();
    let numbers = h.get_all_by_label_contains("101").last().unwrap().rect();
    for text in [
        "Project, M.g02.hdf",
        "Face 1 in West",
        "Copy",
        "Out of date: the file has changed.",
        "Copy is off until it is read again.",
        "Read again",
    ] {
        let found =
            |n: &egui_kittest::Node<'_>| (above..numbers.top()).contains(&n.rect().center().y);
        let all = h.query_all_by_label(text).chain(h.query_all_by_value(text));
        assert!(
            all.filter(found).count() > 0,
            "{text} is not above the numbers"
        );
    }
    let copy = h.get_by_label("Copy");
    assert!(copy.accesskit_node().is_disabled());
    // An answer that is there already, of a file that changed before anybody saw it.
    replace(&file, "places");
    press(&mut h, "Read again");
    answered(&mut h);
    let at = h.state().map.seen_at(model("places", 80.0, 180.0));
    // Read after the last frame of the click. Otherwise it is looked at while the file is still whole.
    let count = Arc::new(());
    let turn = || turns::TABLES.turn(false, &Arc::downgrade(&count));
    let held = turn();
    click(&mut h, at);
    drop(held);
    std::thread::sleep(Duration::from_millis(700));
    drop(turn());
    cut_off(&file);
    let start = Instant::now();
    while !says(&h, "Cell 0 in West") {
        assert!(start.elapsed() < Duration::from_secs(60), "no answer");
        h.step();
    }
    let copy = h.get_by_label("Copy");
    assert!(copy.accesskit_node().is_disabled(), "old numbers");
    h.get_by_label_contains("Out of date");
    drop(h);
    remove(&dir);
}

#[test]
fn a_file_that_cannot_be_read_now_can_be_read_again() {
    use std::os::windows::fs::OpenOptionsExt;
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-unreadable", SIZE, 1.0);
    let file = dir.join("M.g02.hdf");
    let ask = |h: &mut Harness<'static, App>| {
        click_at(h, "places", 80.0, 180.0);
    };
    for (what, said, details) in [
        ("gone", "The file isn't there any more", "os error 2"),
        ("in use", "Another program is using the file", "os error 32"),
        ("cut off", "The file isn't complete", "cut off"),
        (
            "no geometry",
            "The file isn't complete",
            "no HEC-RAS geometry",
        ),
    ] {
        replace(&file, "places");
        ask(&mut h);
        h.get_by_label("Copy");
        let mut held = None;
        match what {
            "gone" => std::fs::remove_file(&file).unwrap(),
            "cut off" => cut_off(&file),
            "no geometry" => replace(&file, "no-geometry"),
            _ => {
                let all = std::fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0)
                    .open(&file);
                held = Some(all.unwrap());
            }
        }
        ask(&mut h);
        picture(&mut h, &format!("tables, file {what}"));
        h.get_by_label_contains(said);
        assert!(h.query_by_label("Copy").is_none(), "{what}");
        for technical in ["os error", "HDF", "cut off"] {
            assert!(!says(&h, technical), "{what}: {technical}");
        }
        press(&mut h, "Details");
        h.run_steps(10);
        h.get_by_label_contains(details);
        press(&mut h, "Details");
        drop(held);
        replace(&file, "places");
        press(&mut h, "Read again");
        assert_eq!(answered(&mut h), ["Cell 0 in West"], "{what}");
        h.get_by_label("Copy");
    }
    drop(h);
    remove(&dir);
}

#[test]
fn the_keys_reach_every_column_of_the_table() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-columns", [900.0, 600.0], 1.5);
    click_at(&mut h, "places", 120.0, 150.0);
    let camera = h.state().map.camera();
    h.key_press(egui::Key::End);
    h.run_steps(5);
    let right = |h: &Harness<'static, App>, name: &str| h.get_by_label(name).rect().right();
    assert!(right(&h, "Roughness") > 900.0);
    let on_table = |h: &Harness<'static, App>| {
        let table = h.query_by_role(Role::Table);
        table.is_some_and(|t| t.is_focused())
    };
    let mut tabs = 0;
    while !on_table(&h) {
        tabs += 1;
        assert!(tabs < 60, "the table can't get the keyboard");
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
    }
    for _ in 0..4 {
        h.key_press(egui::Key::ArrowRight);
        h.run_steps(3);
    }
    picture(&mut h, "tables, last column");
    assert!(on_table(&h) && right(&h, "Roughness") <= 900.0);
    // A screen reader says the column of every number.
    for number in [
        "Water surface (ft): 2",
        "Area (ft²): 101",
        "Roughness: 0.035",
    ] {
        h.get_by_label(number);
    }
    assert_eq!(h.get_all_by_role(Role::Row).count(), 3);
    assert_eq!(h.get_all_by_role(Role::ColumnHeader).count(), 4);
    assert_eq!(h.get_all_by_role(Role::Cell).count(), 8);
    for _ in 0..4 {
        h.key_press(egui::Key::ArrowLeft);
        h.run_steps(3);
    }
    assert!(right(&h, "Roughness") > 900.0);
    assert_eq!(h.state().map.camera(), camera, "the map moved");
    drop(h);
    remove(&dir);
}

/// A click whose answer nobody takes yet.
fn ask(h: &mut Harness<'static, App>, at: egui::Pos2) {
    let ctx = h.ctx.clone();
    let near = h.state_mut().map.near(at).unwrap();
    h.state_mut().click_map(Click::One(near), &ctx);
}

#[test]
fn one_read_goes_at_a_time_and_the_last_one_counts() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-turns", SIZE, 1.0);
    let at = |h: &Harness<'static, App>, x| h.state().map.seen_at(model("places", x, 125.0));
    let (first, last) = (at(&h, 325.0), at(&h, 375.0));
    let count = Arc::new(());
    let turn = || turns::TABLES.turn(false, &Arc::downgrade(&count));
    let held = turn();
    for _ in 0..20 {
        ask(&mut h, first);
    }
    ask(&mut h, last);
    std::thread::sleep(Duration::from_millis(500));
    h.run_steps(5);
    let waits = h.state().tables.as_ref().unwrap().job.is_some();
    assert!(waits, "it was read while another one was");
    drop(held);
    assert_eq!(answered(&mut h), ["Cell 1 in East"]);
    // Closed, it reads nothing more.
    let held = turn();
    ask(&mut h, first);
    h.state_mut().close_tables();
    drop(held);
    let _next = turn().unwrap();
    h.run_steps(5);
    assert!(h.state().tables.is_none() && h.state().map.mark.is_empty());
    drop(h);
    remove(&dir);
}

#[test]
fn a_read_stops_between_two_steps_and_notices_a_file_that_is_cut_off() {
    let file = std::env::temp_dir().join(format!("ras-gui-steps-{}.hdf", std::process::id()));
    let map = Map::default().outlines();
    let read = |wanted: &dyn Fn() -> bool| {
        replace(&file, "places");
        let place = Ask::Place((Place::Face("West".into(), 1), None));
        answer(&file, None, place, &map, wanted).err()
    };
    let asked = std::cell::Cell::new(0);
    let step = || {
        asked.set(asked.get() + 1);
        asked.get()
    };
    assert_eq!(read(&|| step() > 0), None);
    let steps = asked.get();
    assert!(steps >= 4, "{steps}");
    for end in 1..=steps {
        asked.set(0);
        let given_up = read(&|| step() < end).unwrap();
        assert_eq!(given_up.to_string(), layers::GIVEN_UP);
        assert_eq!(asked.get(), end, "it went on");
        asked.set(0);
        let cut = read(&|| {
            if step() == end {
                cut_off(&file);
            }
            true
        });
        assert!(matches!(cut, Some(Refusal::File(..))), "{end}: {cut:?}");
    }
    std::fs::remove_file(&file).unwrap();
}

#[test]
fn a_late_answer_and_another_plan_leave_nothing_behind() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-late", SIZE, 1.0);
    let at = |h: &Harness<'static, App>, x| h.state().map.seen_at(model("places", x, 125.0));
    // The answer to the first click is there, and nobody took it before the second.
    let (first, second) = (at(&h, 325.0), at(&h, 375.0));
    let ctx = h.ctx.clone();
    ask(&mut h, first);
    std::thread::sleep(Duration::from_millis(500));
    ask(&mut h, second);
    assert_eq!(answered(&mut h), ["Cell 1 in East"]);
    ask(&mut h, first);
    h.state_mut().select(1, &ctx);
    std::thread::sleep(Duration::from_millis(500));
    h.run_steps(5);
    assert!(h.state().tables.is_none() && h.state().map.mark.is_empty());
    h.state_mut().select(3, &ctx);
    wait(&mut h, "map", |a| a.map_job.is_none());
    settle(&mut h);
    click_at(&mut h, "places", 325.0, 125.0);
    assert!(h.state().tables.is_some());
    let project = dir.join("M.prj");
    open(h.state_mut(), &project);
    assert!(h.state().tables.is_none() && h.state().map.mark.is_empty());
    drop(h);
    remove(&dir);
}

#[test]
fn a_new_coordinate_system_marks_the_place_again() {
    let _window = one_window();
    let (mut h, dir) = opened("places-metric", "tables-system", SIZE, 1.0);
    click_at(&mut h, "places-metric", 375.0, 125.0);
    assert!(says(&h, "Lowest ground: 1 (unit not recorded)"));
    let before = h.state().map.mark.clone();
    let ctx = h.ctx.clone();
    h.state_mut().crs = "EPSG:32616".into();
    let file = h.state().map.shown.clone().unwrap();
    h.state_mut().load_map(file, &ctx);
    wait_for_map(&mut h);
    assert_eq!(answered(&mut h), ["Cell 1 in East"]);
    assert_ne!(h.state().map.mark, before);
    // The mark is around the cell, not only somewhere.
    let mark = h.state().map.mark_on_screen();
    let middle = h.state().map.seen_at(model("places-metric", 375.0, 125.0));
    assert!(mark.contains(middle) && mark.center().distance(middle) < 2.0);
    drop(h);
    remove(&dir);
}

#[test]
fn the_panel_fits_the_smallest_window() {
    let _window = one_window();
    for (what, size, pixels) in [
        ("smallest", [900.0, 560.0], 1.0),
        // 1800 by 1120 pixels.
        ("smallest at 200 %", [900.0, 560.0], 2.0),
    ] {
        let name = "places-metric";
        let (mut h, dir) = opened(name, "tables-small", size, pixels);
        let closed = map_in_view(&h, what);
        assert_eq!(click_at(&mut h, name, 120.0, 150.0), ["Face 1 in West"]);
        picture(&mut h, &format!("tables, {what}"));
        let map = map_in_view(&h, what);
        assert_eq!(map, closed, "{what}: the map changed its size");
        for label in ["Close", "Face 1 in West"] {
            let rect = h.get_by_label(label).rect();
            assert!(
                rect.left() >= map.right() && rect.right() <= size[0],
                "{what}: {label}"
            );
            assert!(rect.bottom() < size[1], "{what}: {label}");
        }
        // The rest is scrolled to, with the keyboard too.
        h.key_press(egui::Key::End);
        h.run_steps(20);
        picture(&mut h, &format!("tables, {what}, end"));
        let end = h.get_by_label("Ground profiles along faces aren't available in this version.");
        let end = end.rect();
        let below = h.get_by_label("Features").rect();
        assert!(end.bottom() <= below.top(), "{what}: {end:?} {below:?}");
        drop(h);
        remove(&dir);
    }
}

/// Clicks on the geometry in `RAS_GUI_TEST_MESH` and prints how long the table took.
#[test]
fn a_click_on_a_large_mesh_shows_its_table_soon() {
    let Some(file) = std::env::var_os("RAS_GUI_TEST_MESH") else {
        return;
    };
    let _window = one_window();
    let name = PathBuf::from(file).with_extension("");
    let (mut h, dir) = opened(name.to_str().unwrap(), "tables-large", SIZE, 1.0);
    h.state_mut().map.zoom_out(0.01);
    settle(&mut h);
    let (map, _) = h.state().map.drawn_at().unwrap();
    for i in 0..6 {
        h.run_steps(4);
        let at = map.center() + egui::vec2(37.0 * i as f32, 11.0);
        h.hover_at(at);
        h.drag_at(at);
        h.step();
        h.drop_at(at);
        let start = Instant::now();
        let mut longest = Duration::ZERO;
        loop {
            let frame = Instant::now();
            h.step();
            longest = longest.max(frame.elapsed());
            if h.state().tables.as_ref().is_some_and(|t| !t.reads()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        println!(
            "click {i}: {:?} after {:?}, longest frame {longest:?}",
            h.state().tables.as_ref().unwrap().found(),
            start.elapsed()
        );
    }
    picture(&mut h, "tables, large mesh");
    drop(h);
    remove(&dir);
}

/// One volume in the prepared file, leaving every other byte as it was.
fn pair(size: [f32; 2], pixels: f32) -> (Harness<'static, App>, PathBuf) {
    let (mut h, dir) = opened("places", "tables-pair", size, pixels);
    prepared(&mut h, &dir, "places");
    let first = dir.join("M.p04.tmp.hdf");
    let mut bytes = std::fs::read(&first).unwrap();
    let lake = [0_f32, 1., 401., 2., 0., 1., 403., 2.]
        .map(f32::to_le_bytes)
        .concat();
    let i = bytes.windows(lake.len()).position(|w| w == lake).unwrap() + 8;
    bytes[i..i + 4].copy_from_slice(&501_f32.to_le_bytes());
    std::fs::write(first, bytes).unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().toggle_tables(&ctx);
    answered(&mut h);
    h.get_by_role_and_label(Role::ComboBox, "Compared with");
    h.get(list_that_shows("None"));
    assert!(!says(&h, "All differences"));
    (h, dir)
}

fn copied(h: &mut Harness<'static, App>) -> String {
    h.get_by_label("Copy").click();
    h.step();
    h.output()
        .platform_output
        .commands
        .iter()
        .find_map(|c| match c {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn compare_view_list_to_place_and_back() {
    let _window = one_window();
    let (mut h, dir) = pair(SIZE, 1.);
    pick(&mut h, "None", GEOMETRY);
    answered(&mut h);
    assert!(says(&h, "Second minus first") && says(&h, "Not compared"));
    picture(&mut h, "comparison groups");
    assert!(says(&h, "1 differs · ") && says(&h, " identical · "));
    assert!(says(&h, "First · As found") && says(&h, "Second · As found"));
    let list = copied(&mut h);
    assert!(list.contains("Identical\tWithin the tolerance\tDiffers\tNot compared"));
    assert!(
        list.lines()
            .any(|l| l.contains("Volume") && l.contains("\t-100\t"))
    );
    h.key_press(egui::Key::End);
    h.run_steps(12);
    picture(&mut h, "comparison list");
    let row = h.get_by_label_contains("Volume · Differs");
    let label = row.accesskit_node().label().unwrap();
    assert!(label.contains("1 of 2 places differ"));
    assert!(label.contains("Lake") && !label.contains("Storage area"));
    let before = row.rect();
    row.click();
    h.run_steps(3);
    assert_eq!(answered(&mut h), ["Storage area Lake"]);
    assert!(!h.state().map.mark.is_empty());
    picture(&mut h, "comparison place");
    assert!(says(&h, "Lowest elevation (ft)"));
    assert!(says(
        &h,
        "Differs · tolerance 0.1 %, at least 0.001 acre-feet"
    ));
    h.key_press(egui::Key::End);
    h.run_steps(6);

    assert!(says(&h, "! -100"));
    assert!(says(&h, "Volume by Water surface") && says(&h, "Outside"));
    assert!(copied(&mut h).contains("2\t501\t401\t-100"));
    press(&mut h, "All differences");
    answered(&mut h);
    assert_eq!(h.get_by_label_contains("Volume · Differs").rect(), before);
    assert_eq!(
        click_at(&mut h, "places", 200., -50.),
        ["Storage area Pond"]
    );
    assert!(copied(&mut h).contains("5\t5\t0"));
    assert_eq!(find(&mut h, "Lake"), ["Storage area Lake"]);
    h.state_mut().settings.dark = true;
    h.run_steps(4);
    picture(&mut h, "comparison dark");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().tables.is_none());
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_tolerances_and_stale_files() {
    let _window = one_window();
    let (mut h, dir) = pair(SIZE, 1.);
    pick(&mut h, "None", GEOMETRY);
    answered(&mut h);
    find(&mut h, "Lake");
    assert!(!says(&h, "Storage volume (%)"));
    press(&mut h, "Tolerances");
    h.run_steps(4);
    picture(&mut h, "comparison tolerances");
    let field = |name| h.get_by_role_and_label(Role::TextInput, name).rect();
    let storage = field("Storage volume (%)");
    assert_eq!(storage.left(), field("Area (%)").left());
    assert_eq!(
        storage.top(),
        field("Minimum Storage volume acre-feet").top()
    );
    assert!(field("Minimum Conveyance ft³/s").bottom() < h.get_by_label("Features").rect().top());
    h.get_by_role_and_label(Role::TextInput, "Storage volume (%)")
        .focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    let count = Arc::new(());
    let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
    h.event(egui::Event::Text("25".into()));
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().tables.as_ref().unwrap().reads());
    assert!(says(&h, "Within the tolerance · tolerance 25 %"));
    assert!(!says(&h, "Outside"));
    drop(held);
    assert_eq!(answered(&mut h), ["Storage area Lake"]);
    press(&mut h, "Tolerances");
    h.run_steps(5);
    assert!(says(&h, "Within the tolerance") && !says(&h, "Outside"));
    press(&mut h, "Tolerances");
    let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
    press(&mut h, "Usual tolerances");
    h.run_steps(3);
    assert!(says(&h, "Differs · tolerance 0.1 %") && says(&h, "Outside"));
    drop(held);
    assert_eq!(answered(&mut h), ["Storage area Lake"]);
    press(&mut h, "Tolerances");
    h.run_steps(4);
    assert!(says(&h, "Differs · tolerance 0.1 %"));
    for file in ["M.g02.hdf", "M.p04.tmp.hdf"] {
        replace(&dir.join(file), "places-moved");
        wait_until_said(&mut h, "Out of date");
        assert!(h.get_by_label("Copy").accesskit_node().is_disabled());
        picture(&mut h, "comparison out of date");
        press(&mut h, "Read again");
        answered(&mut h);
        assert!(!says(&h, "Out of date"));
    }
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_stop_and_discard_a_held_job() {
    let _window = one_window();
    let (mut h, dir) = pair(SIZE, 1.);
    let count = Arc::new(());
    let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
    pick(&mut h, "None", GEOMETRY);
    assert!(says(&h, "Comparing tables"));
    press(&mut h, "Stop table comparison");
    assert!(!h.state().tables.as_ref().unwrap().reads());
    pick(&mut h, GEOMETRY, "None");
    pick(&mut h, "None", GEOMETRY);
    pick(&mut h, INPUT, GEOMETRY);
    drop(held);
    answered(&mut h);
    assert!(!says(&h, "Second minus first"));
    h.get(list_that_shows("None"));
    let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
    pick(&mut h, "None", INPUT);
    let ctx = h.ctx.clone();
    h.state_mut().select(1, &ctx);
    drop(held);
    h.run_steps(6);
    assert!(h.state().tables.is_none() && !says(&h, "All differences"));
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_another_file_in_the_smallest_window() {
    let _window = one_window();
    let (mut h, dir) = pair([900., 560.], 2.);
    let (tx, rx) = channel();
    h.state_mut().pick_answer = Some(rx);
    pick(&mut h, "None", "Another file…");
    tx.send(Some(data("places"))).unwrap();
    h.run_steps(4);
    answered(&mut h);
    find(&mut h, "Lake");
    picture(&mut h, "comparison smallest at 200 percent");
    h.key_press(egui::Key::End);
    h.run_steps(8);
    picture(&mut h, "comparison smallest numbers");
    assert!(says(&h, "! -100"));
    for label in ["Close", "Copy", "All differences", "Storage area Lake"] {
        let rect = h.get_by_label(label).rect();
        assert!(
            rect.right() <= 900. && rect.bottom() < 560.,
            "{label} {rect:?}"
        );
    }
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_a_place_only_in_the_second_file() {
    let _window = one_window();
    let (mut h, dir) = pair(SIZE, 1.);
    let path = dir.join("M.p04.tmp.hdf");
    let mut bytes = std::fs::read(&path).unwrap();
    let i = bytes.windows(4).position(|w| w == b"Lake").unwrap();
    bytes[i..i + 4].copy_from_slice(b"Pool");
    std::fs::write(path, bytes).unwrap();
    pick(&mut h, "None", GEOMETRY);
    answered(&mut h);
    assert_eq!(find(&mut h, "Lake"), ["Storage area Lake"]);
    assert!(says(&h, "Second only"));
    assert!(copied(&mut h).contains("401"));
    assert!(!h.state().map.mark.is_empty());
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_a_refusal_leaves_the_first_file_available() {
    let _window = one_window();
    let (mut h, dir) = pair(SIZE, 1.);
    for (file, why) in [
        ("places-metric", "second one in metres"),
        ("broken", "Second file"),
    ] {
        let path = dir.join(format!("{file}.hdf"));
        if file == "broken" {
            std::fs::write(&path, b"unfinished").unwrap();
        } else {
            replace(&path, file);
        }
        let (tx, rx) = channel();
        h.state_mut().pick_answer = Some(rx);
        pick(&mut h, "None", "Another file…");
        tx.send(Some(path)).unwrap();
        h.run_steps(3);
        answered(&mut h);
        assert!(says(&h, why) && !says(&h, "Second minus first"));
        pick(&mut h, &format!("{file}.hdf"), "None");
        answered(&mut h);
        assert_eq!(find(&mut h, "Lake"), ["Storage area Lake"]);
        assert!(copied(&mut h).contains("501"));
    }
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_counts_the_open_place_without_either_file() {
    let _window = one_window();
    let (mut h, dir) = pair(SIZE, 1.);
    pick(&mut h, "None", GEOMETRY);
    answered(&mut h);
    find(&mut h, "Lake");
    assert!(says(&h, "! -100"));
    press(&mut h, "Tolerances");
    let count = Arc::new(());
    let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
    std::fs::remove_file(dir.join("M.p04.tmp.hdf")).unwrap();
    h.get_by_role_and_label(Role::TextInput, "Storage volume (%)")
        .focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("25".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(says(&h, "Within the tolerance · tolerance 25 %"));
    press(&mut h, "Tolerances");
    h.run_steps(4);
    assert!(!says(&h, "! -100") && says(&h, "-100"));
    picture(&mut h, "comparison counting again");
    drop(held);
    assert_eq!(answered(&mut h), ["Storage area Lake"]);
    assert!(says(&h, "Within the tolerance"));
    assert!(says(&h, "Out of date · First"));
    assert!(h.get_by_label("Copy").accesskit_node().is_disabled());
    drop(h);
    remove(&dir);
}

fn north(second: impl FnOnce(&mut Model)) -> (Harness<'static, App>, PathBuf) {
    let (mut h, dir) = north_list(second);
    assert_eq!(find(&mut h, "cell 1 north"), ["Cell 1 in North"]);
    (h, dir)
}

fn north_list(second: impl FnOnce(&mut Model)) -> (Harness<'static, App>, PathBuf) {
    let (mut h, dir) = opened("places", "tables-bad-curve", SIZE, 1.);
    prepared(&mut h, &dir, "places");
    let mut f = models::mixed();
    let path = |d| models::mesh("North", d);
    let index = "Cells Volume Elevation Info";
    let values = "Cells Volume Elevation Values";
    f.put(
        &path(index),
        &[5, 2],
        I32(vec![0, 1, 1, 1, 2, 1, 3, 0, 3, 0]),
    );
    f.put(
        &path(values),
        &[3, 2],
        F32(vec![10., 0., 11., 20., 12., 40.]),
    );
    for (dataset, columns) in [
        (index, &["Starting Index", "Count"][..]),
        (values, &["Elevation", "Volume"]),
        ("Cells Minimum Elevation", &["Minimum Elevation"]),
        ("Cells Surface Area", &["Surface Area"]),
    ] {
        f.say(
            &path(dataset),
            "Column",
            &[columns.len()],
            Text(texts(columns)),
        );
    }
    std::fs::write(dir.join("M.p04.tmp.hdf"), f.bytes()).unwrap();
    second(&mut f);
    std::fs::write(dir.join("M.g02.hdf"), f.bytes()).unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().toggle_tables(&ctx);
    answered(&mut h);
    pick(&mut h, "None", GEOMETRY);
    answered(&mut h);
    (h, dir)
}

#[test]
fn compare_view_shows_single_numbers_beside_a_damaged_curve() {
    let _window = one_window();
    let (mut h, dir) = north(|f| {
        f.set(
            &models::mesh("North", "Cells Volume Elevation Info"),
            [1, 0],
            -1.,
        )
    });
    picture(&mut h, "comparison damaged curve");
    assert!(says(&h, "Lowest ground (ft)") && says(&h, "Surface Area (ft²)"));
    assert!(says(&h, "200"));
    assert!(says(&h, "Second · The table has a negative Starting Index"));
    assert!(copied(&mut h).contains("negative Starting Index"));
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_explains_an_unreadable_single_value() {
    let _window = one_window();
    let (mut h, dir) = north(|f| {
        f.put(
            &models::mesh("North", "Cells Surface Area"),
            &[4],
            F32(vec![100., 200., 300., 0.]),
        );
    });
    picture(&mut h, "comparison unreadable area");
    assert!(says(
        &h,
        "Surface Area · Second file: the table is for 4 places instead of 3"
    ));
    assert!(!says(&h, "Surface Area: not recorded"));
    assert!(says(&h, "Lowest ground (ft)") && says(&h, "Volume") && says(&h, "20"));
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_a_short_table_does_not_make_a_cell_first_only() {
    let _window = one_window();
    let (mut h, dir) = north(|f| {
        f.put(
            &models::mesh("North", "Cells Volume Elevation Info"),
            &[1, 2],
            I32(vec![0, 1]),
        );
        // Same cells but a moved corner prevents comparing the two meshes.
        f.set(&models::mesh("North", "FacePoints Coordinate"), [1, 0], 11.);
    });
    picture(&mut h, "comparison short table");
    assert!(says(&h, "Not compared") && says(&h, "First"));
    assert!(!says(&h, "First only") && !says(&h, "Second only"));
    assert!(!says(&h, "different place.."));
    assert!(!copied(&mut h).contains("First only"));
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_missing_table_has_no_other_cells_difference() {
    let _window = one_window();
    let (mut h, dir) = north_list(|f| {
        f.set(
            &models::mesh("North", "Cells Volume Elevation Info"),
            [1, 1],
            0.,
        );
        f.set(
            &models::mesh("North", "Cells Volume Elevation Values"),
            [2, 1],
            40.03125,
        );
    });
    assert!(copied(&mut h).contains("0.03125\tCell 2 in North"));
    picture(&mut h, "comparison missing table");
    let row = h.get_by_label_contains("Volume · Differs");
    let label = row.accesskit_node().label().unwrap();
    assert!(
        label.contains("Cell 1") && !label.contains("0.031"),
        "{label}"
    );
    row.click();
    h.run_steps(3);
    assert_eq!(answered(&mut h), ["Cell 1 in North"]);
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_one_curve_and_one_simple_area() {
    let _window = one_window();
    let (mut h, dir) = pair(SIZE, 1.);
    let path = dir.join("M.p04.tmp.hdf");
    let mut bytes = std::fs::read(&path).unwrap();
    let i = bytes.windows(11).position(|w| w == b"Elev Vol RC").unwrap();
    bytes[i..i + 11].copy_from_slice(b"Simple Area");
    bytes[i + 16..i + 20].copy_from_slice(&77_f32.to_le_bytes());
    bytes[i + 20..i + 24].copy_from_slice(&888_f32.to_le_bytes());
    std::fs::write(path, bytes).unwrap();
    pick(&mut h, "None", GEOMETRY);
    answered(&mut h);
    h.key_press(egui::Key::End);
    h.run_steps(12);
    h.get_by_label_contains("Lowest level · Differs").click();
    h.run_steps(3);
    assert_eq!(answered(&mut h), ["Storage area Lake"]);
    assert!(says(&h, "First only · Area: 77 acres"));
    assert!(says(&h, "First only · Lowest level: 888 ft"));
    assert!(says(&h, "Second") && says(&h, "401"));
    assert!(says(&h, "Lowest elevation: 1 ft") && says(&h, "Highest elevation: 2 ft"));
    assert!(copied(&mut h).contains("This storage area has no curve"));
    picture(&mut h, "comparison simple area and curve");
    pick(&mut h, INPUT, GEOMETRY);
    answered(&mut h);
    pick(&mut h, "None", INPUT);
    assert_eq!(answered(&mut h), ["Storage area Lake"]);
    assert!(says(&h, "Second only · Area: 77 acres"));
    assert!(says(&h, "Second only · Lowest level: 888 ft"));
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_names_from_every_table_in_the_group() {
    use crate::validate_tests::hdf::Values::Record;
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-simple", SIZE, 1.);
    prepared(&mut h, &dir, "places");
    let mut names = texts(&["Lake", "Tank", "Silo"]);
    names.extend((1..=21).map(|i| format!("Well {i:02}")));
    for (name, n) in [("M.p04.tmp.hdf", 2), ("M.g02.hdf", names.len())] {
        let mut f = models::mixed();
        let mut modes = vec!["Simple Area"; n];
        modes[0] = "Elev Vol RC";
        let columns = vec![
            ("Name", Text(names[..n].to_vec())),
            ("Mode", Text(texts(&modes))),
            ("Avg Area", F32(vec![5.; n])),
            ("Min Elev", F32(vec![900.; n])),
        ];
        f.put("Geometry/Storage Areas/Attributes", &[n], Record(columns));
        let info = "Geometry/Storage Areas/Volume Elevation Info";
        let rows = "Geometry/Storage Areas/Volume Elevation Values";
        let mut index = vec![[2, 0]; n];
        index[0] = [0, 2];
        f.put(info, &[n, 2], I32(index.concat()));
        f.say(
            info,
            "Column",
            &[2],
            Text(texts(&["Starting Index", "Count"])),
        );
        f.put(rows, &[2, 2], F32(vec![0., 30., 40., 35.]));
        f.say(rows, "Column", &[2], Text(texts(&["Volume", "Elevation"])));
        std::fs::write(dir.join(name), f.bytes()).unwrap();
    }
    let ctx = h.ctx.clone();
    h.state_mut().toggle_tables(&ctx);
    answered(&mut h);
    pick(&mut h, "None", GEOMETRY);
    answered(&mut h);
    h.key_press(egui::Key::End);
    h.run_steps(12);
    h.get_by_label("Second only (22) · Silo").hover();
    h.run_steps(5);
    h.get_by_label("Well 19");
    h.get_by_label("and 2 more");
    assert!(!says(&h, "Well 20"));
    picture(&mut h, "comparison second only");
    let list = copied(&mut h);
    for name in &names[2..] {
        assert_eq!(list.matches(name).count(), 1);
    }
    assert_eq!(find(&mut h, "Well 21"), ["Storage area Well 21"]);
    drop(h);
    remove(&dir);
}

fn storage_percentage(h: &mut Harness<'static, App>, text: &str) {
    h.get_by_role_and_label(Role::TextInput, "Storage volume (%)")
        .focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

fn editing_list() -> (Harness<'static, App>, PathBuf) {
    let (mut h, dir) = pair(SIZE, 1.);
    pick(&mut h, "None", GEOMETRY);
    answered(&mut h);
    press(&mut h, "Tolerances");
    h.run_steps(3);
    (h, dir)
}

#[test]
fn compare_view_read_again_keeps_the_open_editor_and_limits() {
    let _window = one_window();
    let (mut h, dir) = editing_list();
    storage_percentage(&mut h, "25");
    answered(&mut h);
    replace(&dir.join("M.g02.hdf"), "places");
    wait_until_said(&mut h, "Out of date");
    press(&mut h, "Read again");
    answered(&mut h);
    assert!(says(&h, "Storage volume (%)") && says(&h, "0 differ · 1 within"));
    assert!(says(&h, "Tolerances changed"));
    for file in ["M.g02.hdf", "M.p04.tmp.hdf"] {
        replace(&dir.join(file), "places-metric");
    }
    wait_until_said(&mut h, "Out of date");
    press(&mut h, "Read again");
    answered(&mut h);
    picture(&mut h, "comparison units changed");
    assert!(says(&h, "Units changed") && says(&h, "Minimum Storage volume m³"));
    assert!(!says(&h, "Tolerances changed"));
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_read_again_after_stop_uses_the_new_limits() {
    let _window = one_window();
    let (mut h, dir) = editing_list();
    let count = Arc::new(());
    let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
    storage_percentage(&mut h, "25");
    press(&mut h, "Stop table comparison");
    drop(held);
    press(&mut h, "Read again");
    answered(&mut h);
    assert!(says(&h, "Storage volume (%)") && says(&h, "0 differ · 1 within"));
    press(&mut h, "Tolerances");
    h.run_steps(3);
    picture(&mut h, "comparison changed tolerances");
    find(&mut h, "Lake");
    assert!(says(&h, "Within the tolerance · tolerance 25 %"));
    pick(&mut h, GEOMETRY, "None");
    answered(&mut h);
    pick(&mut h, "None", GEOMETRY);
    answered(&mut h);
    assert!(says(&h, "Differs · tolerance 0.1 %"));
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_keyboard_reaches_rows_below_the_edge() {
    let _window = one_window();
    let (mut h, dir) = pair([900., 560.], 2.);
    pick(&mut h, "None", GEOMETRY);
    answered(&mut h);
    let lake = "Volume · Differs";
    assert!(h.get_by_label_contains(lake).rect().top() > 560.);
    h.get_by_label("Copy").focus();
    h.run_steps(2);
    for _ in 0..60 {
        h.key_press(egui::Key::Tab);
        h.run_steps(10);
        let row = h
            .query_all(egui_kittest::kittest::By::new())
            .find(|n| n.accesskit_node().is_focused())
            .unwrap();
        let label = row.accesskit_node().label().unwrap();
        assert!(
            !label.trim().is_empty()
                && row.rect().bottom() < h.get_by_label("Features").rect().top(),
            "{label} {:?}",
            row.rect()
        );
        if label.contains(lake) {
            break;
        }
    }
    assert!(h.get_by_label_contains(lake).accesskit_node().is_focused());
    picture(&mut h, "comparison keyboard focus");
    super::small_window_tests::wheel(&mut h, egui::pos2(770., 320.), 1000.);
    h.run_steps(20);
    let row = h.get_by_label_contains(lake);
    assert!(row.rect().top() > 560. && row.accesskit_node().is_focused());
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(answered(&mut h), ["Storage area Lake"]);
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_double_click_and_slow_place() {
    let _window = one_window();
    let (mut h, dir) = editing_list();
    let count = Arc::new(());
    let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
    storage_percentage(&mut h, "25");
    let at = h.state().map.seen_at(model("places", 180., 150.));
    double_click(&mut h, at);
    drop(held);
    answered(&mut h);
    assert!(says(&h, "0 differ · 1 within") && !says(&h, "previous tolerances"));
    let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
    enter(&mut h, "Lake");
    assert!(says(&h, "Reading…"));
    picture(&mut h, "comparison reading");
    drop(held);
    answered(&mut h);
    drop(h);
    remove(&dir);
}

pub(crate) type DuringCount = Box<dyn FnOnce(Arc<std::sync::atomic::AtomicBool>) + Send>;

pub(crate) fn pause(
    pause: &std::cell::Cell<Option<DuringCount>>,
    progress: f64,
    cancel: &Arc<std::sync::atomic::AtomicBool>,
) {
    if progress > 0.
        && let Some(pause) = pause.take()
    {
        pause(cancel.clone());
    }
}

#[test]
fn compare_view_cancel_a_running_count() {
    let _window = one_window();
    let (mut h, dir) = pair(SIZE, 1.);
    for stop in [true, false] {
        let (started, counting) = channel();
        let (resume, wait) = channel();
        h.state_mut().tables.as_mut().unwrap().in_count = Some(Box::new(move |cancel| {
            started.send(cancel).unwrap();
            let _ = wait.recv();
        }));
        pick(&mut h, "None", GEOMETRY);
        let cancel = counting.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(!cancel.load(Ordering::Relaxed));
        if stop {
            press(&mut h, "Stop table comparison");
        } else {
            pick(&mut h, GEOMETRY, "None");
        }
        assert!(cancel.load(Ordering::Relaxed), "stop = {stop}");
        resume.send(()).unwrap();
        if stop {
            pick(&mut h, GEOMETRY, "None");
        }
        answered(&mut h);
    }
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_close_forgets_the_chooser() {
    let _window = one_window();
    let (mut h, dir) = pair(SIZE, 1.);
    let (tx, rx) = channel();
    h.state_mut().pick_answer = Some(rx);
    pick(&mut h, "None", "Another file…");
    assert!(h.state().pick.is_some());
    press(&mut h, "Close");
    assert!(tx.send(Some(data("places"))).is_err());
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_copy_waits_for_the_count() {
    let _window = one_window();
    let (mut h, dir) = editing_list();
    let count = Arc::new(());
    let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
    storage_percentage(&mut h, "25");
    assert!(h.get_by_label("Copy").accesskit_node().is_disabled());
    drop(held);
    answered(&mut h);
    assert!(!h.get_by_label("Copy").accesskit_node().is_disabled());
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_old_list_names_the_previous_limits() {
    let _window = one_window();
    let (mut h, dir) = editing_list();
    let count = Arc::new(());
    let held = turns::TABLES.turn(false, &Arc::downgrade(&count));
    storage_percentage(&mut h, "25");
    assert!(says(&h, "The list still uses the previous tolerances."));
    picture(&mut h, "comparison previous tolerances");
    drop(held);
    answered(&mut h);
    assert!(!says(&h, "previous tolerances"));
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_same_file_is_refused() {
    let _window = one_window();
    let (mut h, dir) = pair(SIZE, 1.);
    let (tx, rx) = channel();
    h.state_mut().pick_answer = Some(rx);
    pick(&mut h, "None", "Another file…");
    tx.send(Some(dir.join("M.p04.tmp.hdf"))).unwrap();
    h.run_steps(4);
    answered(&mut h);
    h.get(list_that_shows("None"));
    assert!(says(&h, "already the first file"));
    picture(&mut h, "comparison same file");
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_elevation_is_on_the_right_row() {
    let _window = one_window();
    let (mut h, dir) = pair(SIZE, 1.);
    pick(&mut h, "None", GEOMETRY);
    answered(&mut h);
    find(&mut h, "Lake");
    let top = h.get_by_label("! -100").rect().top();
    assert!(
        h.query_all_by_label("2").any(|n| n.rect().top() == top),
        "elevation 2 beside the difference"
    );
    drop(h);
    remove(&dir);
}

#[test]
fn compare_view_copy_marks_values_between_rows() {
    let _window = one_window();
    let (mut h, dir) = pair(SIZE, 1.);
    let path = dir.join("M.g02.hdf");
    let mut bytes = std::fs::read(&path).unwrap();
    let row = [401_f32, 2.].map(f32::to_le_bytes).concat();
    let i = bytes.windows(row.len()).position(|w| w == row).unwrap() + 4;
    bytes[i..i + 4].copy_from_slice(&3_f32.to_le_bytes());
    std::fs::write(path, bytes).unwrap();
    pick(&mut h, "None", GEOMETRY);
    answered(&mut h);
    find(&mut h, "Lake");
    assert!(says(&h, "Between rows"));
    picture(&mut h, "comparison between rows");
    let text = copied(&mut h);
    assert!(
        text.contains("Between rows") && text.contains("2\t501\t200.5\t-300.5"),
        "{text}"
    );
    drop(h);
    remove(&dir);
}

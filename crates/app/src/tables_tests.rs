//! The tables of a place that is clicked on the map or typed, in the real window without a screen.

use super::small_window_tests::{map_in_view, sized};
use super::tests::*;
use super::*;
use egui_kittest::{Harness, kittest::Queryable};
use std::time::Instant;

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
        a.tables.as_ref().is_none_or(|t| t.job.is_none())
    });
    h.state().tables.as_ref().map_or(Vec::new(), |t| t.found())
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
            (425.0, 125.0, &["Storage area Basin", "Cell 2 in East"]),
            (50.0, 235.0, &["Cross section White / Upper / 900"]),
            (-40.0, 251.0, &["Cross section White / Upper / 1000"]),
            (50.0, -50.0, &["Storage area Lake"]),
            (275.0, 60.0, &["Nothing with a table is drawn here."]),
        ] {
            assert_eq!(click_at(&mut h, name, x, y), places, "{name} {x} {y}");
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
        assert!(h.state().map.raw_values().is_none());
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
        std::fs::remove_dir_all(&dir).unwrap();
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
    std::fs::remove_dir_all(&dir).unwrap();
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
    std::fs::remove_dir_all(&dir).unwrap();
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
    let said = click_at(&mut h, name, 375.0, 125.0).remove(0);
    let closer = said.split_whitespace().find_map(|w| w.parse::<f64>().ok());
    let closer = closer.unwrap_or_else(|| panic!("{said}"));
    picture(&mut h, "tables, cells too small");
    assert_eq!(click_at(&mut h, name, 50.0, -90.0), ["Storage area Lake"]);
    zoom(&mut h, 1.0 / closer);
    let found = click_at(&mut h, name, 375.0, 125.0);
    assert!(
        found.contains(&"Cell 1 in East".into()),
        "{closer} {found:?}"
    );
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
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
    let find = |h: &mut Harness<'static, App>, text: &str| {
        h.event(egui::Event::Text(text.into()));
        h.run_steps(3);
        picture(h, &format!("tables, find {text}"));
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        answered(h)
    };
    assert_eq!(find(&mut h, "west 2"), ["Cell 2 in West"]);
    assert_eq!(h.state().map.mark.len(), 5);
    // A ghost cell is found by its number only, and says why it has no table.
    h.get_by_role(egui::accesskit::Role::TextInput).focus();
    h.run_steps(2);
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
    std::fs::remove_dir_all(&dir).unwrap();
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
            "102",
            "Water surface (ft)\tVolume (ft³)\n1\t0\n2\t102",
        ),
        (
            120.0,
            150.0,
            "face",
            "101",
            "1\t0\t0\t0.05\n2\t101\t100\t0.035",
        ),
        (50.0, 235.0, "section", "1.2345678", "2\t302\t1.2345678"),
        (
            50.0,
            -50.0,
            "storage area",
            "401",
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
    }
    click_at(&mut h, "places", 120.0, 150.0);
    pick(&mut h, "Area", "Wetted Perimeter");
    picture(&mut h, "tables, face by perimeter");
    h.get_by_label("Wetted Perimeter by Water surface, 2 rows");
    // The next face keeps the column.
    click_at(&mut h, "places", -1.0, 150.0);
    h.get_by_label("Wetted Perimeter by Water surface, 2 rows");
    h.ctx.set_theme(egui::Theme::Dark);
    h.run_steps(3);
    picture(&mut h, "tables, dark");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_tables_come_from_the_file_the_plan_would_run_from_or_a_chosen_one() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-files", SIZE, 1.0);
    // Its mesh is not the one on the map: a corner was moved.
    let prepared = dir.join("M.p04.tmp.hdf");
    std::fs::copy(data("places-moved"), &prepared).unwrap();
    let project = Arc::make_mut(h.state_mut().project.as_mut().unwrap());
    project.plans[3].input = Input::Ready {
        path: prepared,
        kind: InputKind::PreSolve,
        newer_sources: Vec::new(),
        passed_over: None,
        companions: Default::default(),
    };
    // Clicked while the map still shows the geometry.
    assert_eq!(click_at(&mut h, "places", 80.0, 180.0), ["Cell 0 in West"]);
    let why = click_at(&mut h, "places", 160.0, 150.0).remove(0);
    assert!(
        why.contains("has another shape in this file than on the map"),
        "{why}"
    );
    picture(&mut h, "tables, another mesh");
    pick(
        &mut h,
        "input, not computed, M.p04.tmp.hdf",
        "geometry, M.g02.hdf",
    );
    assert_eq!(answered(&mut h), ["Cell 2 in West"]);
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_without_tables_says_who_makes_them() {
    let _window = one_window();
    let (mut h, dir) = opened("places-no-tables", "tables-none", SIZE, 1.0);
    assert_eq!(click_at(&mut h, "places", 150.0, 150.0), ["Cell 2 in West"]);
    h.get_by_label_contains("No table: HEC-RAS or fast-preprocess needs to make the tables");
    assert_eq!(h.state().map.mark.len(), 5);
    picture(&mut h, "tables, no tables");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_that_was_replaced_is_out_of_date_until_it_is_read_again() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-replaced", SIZE, 1.0);
    click_at(&mut h, "places", 150.0, 150.0);
    // The file is not held open.
    let file = dir.join("M.g02.hdf");
    std::fs::remove_file(&file).unwrap();
    // A copy would have the time of the made-up file, which can be the same for both.
    std::fs::write(&file, std::fs::read(data("places-no-tables")).unwrap()).unwrap();
    let start = Instant::now();
    while h.query_by_label_contains("Out of date").is_none() {
        assert!(start.elapsed() < Duration::from_secs(60), "it says nothing");
        std::thread::sleep(Duration::from_millis(50));
        h.step();
    }
    picture(&mut h, "tables, out of date");
    h.get_all_by_label("102").next().unwrap();
    press(&mut h, "Read again");
    assert_eq!(answered(&mut h), ["Cell 2 in West"]);
    assert!(h.query_by_label_contains("Out of date").is_none());
    h.get_by_label_contains("No table: HEC-RAS or fast-preprocess");
    // Gone for good, it is an error with the same button.
    std::fs::remove_file(&file).unwrap();
    click_at(&mut h, "places", 80.0, 180.0);
    h.get_by_label("Read again");
    picture(&mut h, "tables, file gone");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_late_answer_and_another_plan_leave_nothing_behind() {
    let _window = one_window();
    let (mut h, dir) = opened("places", "tables-late", SIZE, 1.0);
    let at = |h: &Harness<'static, App>, x| h.state().map.seen_at(model("places", x, 125.0));
    // The answer to the first click is there, and nobody took it before the second.
    let (first, second) = (at(&h, 325.0), at(&h, 375.0));
    let ctx = h.ctx.clone();
    h.state_mut().click_map(first, false, &ctx);
    std::thread::sleep(Duration::from_millis(500));
    h.state_mut().click_map(second, false, &ctx);
    assert_eq!(answered(&mut h), ["Cell 1 in East"]);
    h.state_mut().click_map(first, false, &ctx);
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
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_new_coordinate_system_marks_the_place_again() {
    let _window = one_window();
    let (mut h, dir) = opened("places-metric", "tables-system", SIZE, 1.0);
    click_at(&mut h, "places-metric", 375.0, 125.0);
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
    std::fs::remove_dir_all(&dir).unwrap();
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
        let end = h.get_by_label_contains("Not shown").rect();
        let below = h.get_by_label("Features").rect();
        assert!(end.bottom() <= below.top(), "{what}: {end:?} {below:?}");
        drop(h);
        std::fs::remove_dir_all(&dir).unwrap();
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
            if h.state().tables.as_ref().is_some_and(|t| t.job.is_none()) {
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
    std::fs::remove_dir_all(&dir).unwrap();
}

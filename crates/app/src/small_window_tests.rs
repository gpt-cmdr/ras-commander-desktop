//! What stays in reach in a small window, and what is said only once or quietly.

use super::runs_tests::{earlier, input_of};
use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT as _, Queryable as _};
use ras_gui_core::layers::Layers;
use ras_gui_core::mapper::Mapper;

/// The smallest height of the map, in points, that this program promises.
const MAP: f32 = 160.0;

const NOTES: [&str; 3] = [
    "The project's projection file somewhere\\far\\away\\projection.prj is missing, and the program \
     that could write it again is RAS Mapper, which has to open the project once for that.",
    "Second: the results hold no value for 12 of the cells, which are left blank on the map.",
    "Third: the land cover of the project cannot be read, because its raster is not there.",
];
const ERROR: &str = "p01-faer: the run's own record could not be saved, because something else has \
                     the name of the file. The results are there and can be looked at, but the next \
                     start of the program will not list the run. Rename that file.\nThen run it again.";
const NOTICE: &str = "The choices saved at an earlier start could not be read, so the ones the program \
                      comes with are used. The old file was kept beside the new one, with another name.";

pub(super) fn sized(app: App, size: [f32; 2], pixels: f32) -> Harness<'static, App> {
    let harness = Harness::builder().with_size(size);
    harness.with_pixels_per_point(pixels).wgpu().build_ui_state(
        |ui, app: &mut App| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx, None);
            app.ui(ui);
        },
        app,
    )
}

fn window(h: &Harness<'static, App>) -> egui::Rect {
    h.ctx.content_rect()
}

/// The window on a plan with a run that can be compared, and a map without a coordinate system.
fn compared(name: &str, size: [f32; 2], pixels: f32) -> (Harness<'static, App>, PathBuf) {
    let (prj, _) = small_project(name);
    let run = earlier(&prj, "p02", "p02-faer", "written", input_of(&prj, "p02"));
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/data");
    let (a, b) = ("mesh-2d-placeholder.hdf", "mesh-2d-no-xs.hdf");
    let mut app = App::new(Settings::default());
    app.engine = None;
    app.hold_maps = true;
    open(&mut app, &prj);
    let mut h = sized(app, size, pixels);
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    let layers = Layers {
        layers: vec![line_layer("Cross sections", &[[0.0, 0.0], [100.0, 50.0]])],
        ..Layers::default()
    };
    let made = map::make(&run, Some(layers), Mapper::default(), wish("", "ft")).unwrap();
    app.map.show(run.clone(), made).unwrap();
    assert!(!app.map.placed && app.map.notes.len() == 1);
    app.map_job = None;
    app.view_against(data.join(a), Some(("reference".into(), data.join(b))), &ctx);
    wait(&mut h, "results", |a| {
        let v = a.viewed.as_ref().unwrap();
        v.summary.ready().is_some() && v.comparison.as_ref().unwrap().ready().is_some()
    });
    (h, prj.parent().unwrap().to_owned())
}

/// Everything that can stand above the map at the same time as the map.
fn all_notes(app: &mut App) {
    app.map.notes.extend(NOTES.map(Into::into));
    app.report(Notice::Project, ERROR.into());
    app.report(Notice::Settings, NOTICE.into());
    // This takes a second row in the smallest window.
    app.engine = Some(Engine::new("fast-unsteady.exe".into()));
    app.about = Some(Job::Ready(Err("It is not there.".into())));
    let (sender, never) = channel();
    // A job without a sender has ended.
    std::mem::forget(sender);
    app.opening = Some((PathBuf::from("Another project.prj"), Job::Working(never)));
}

/// Where the map is. Fails unless it is high enough, inside the window and not covered.
pub(super) fn map_in_view(h: &Harness<'static, App>, what: &str) -> egui::Rect {
    let (map, frame) = h.state().map.drawn_at().expect("no map was drawn");
    let now = h.ctx.cumulative_frame_nr();
    assert!(
        frame + 1 >= now,
        "{what}: there was no room to draw the map"
    );
    assert!(map.height() >= MAP, "{what}: the map is at {map:?}");
    assert!(map.width() >= MAP, "{what}: the map is at {map:?}");
    assert!(window(h).contains_rect(map), "{what}: {map:?}");
    let notices_layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("map notices"));
    let notices_bar = (!h.state().notices.is_empty()).then(|| {
        let rows = h.state().notices.len().min(3) as f32;
        let style = h.ctx.global_style();
        let height = 8.0
            + rows * style.spacing.interact_size.y
            + (rows - 1.0) * style.spacing.item_spacing.y
            + 2.0;
        egui::Rect::from_min_size(map.min, egui::vec2(map.width(), height))
    });
    for at in [0.02, 0.25, 0.5, 0.75, 0.98] {
        for down in [0.02, 0.25, 0.5, 0.75, 0.98] {
            let p = map.min + egui::vec2(at, down) * map.size();
            let on_top = h.ctx.layer_id_at(p);
            let base = egui::LayerId::background();
            let expected = if notices_bar.is_some_and(|r| r.contains(p)) {
                notices_layer
            } else {
                base
            };
            assert_eq!(on_top, Some(expected), "{what}: covered at {p:?}");
        }
    }
    let apply = h.get_by_label("Apply").rect();
    assert!(
        window(h).contains_rect(apply) && apply.bottom() <= map.top(),
        "{what}: Apply is at {apply:?}, the map at {map:?}"
    );
    let choose = h.get_by_label("Choose a .prj file…").rect();
    assert!(
        choose.right() <= map.right() + 1.0,
        "{what}: the button for a file is at {choose:?}, the map at {map:?}"
    );
    // Panels are on the same layer as the map: none of their words may be on it. A row that is
    // scrolled out above the map is not painted there, and floating map notices intentionally sit
    // over the top edge of the map.
    for node in h.get_all(By::new().predicate(|n| n.label().is_some())) {
        let role = node.accesskit_node().role();
        let words = matches!(
            role,
            egui::accesskit::Role::Label | egui::accesskit::Role::Button
        );
        let scrolled = node.rect().top() < map.top() && node.rect().left() > map.left() - 1.0;
        let in_notices = notices_bar.is_some_and(|bar| bar.expand(2.0).contains_rect(node.rect()));
        let over = node.rect().intersect(map.shrink(1.0));
        assert!(
            !(words && !scrolled && !in_notices && over.is_positive()),
            "{what}: {node:?} at {:?} is on the map at {map:?}",
            node.rect()
        );
    }
    map
}

/// Fails unless all of a widget is in view, between the map and the line at the bottom.
fn in_panel(h: &Harness<'static, App>, label: &str, map: egui::Rect) {
    let bottom = h
        .get_by_label_contains("Experimental. The Fast Unsteady")
        .rect();
    let nodes = h.get_all_by_label_contains(label);
    let found: Vec<egui::Rect> = nodes.map(|n| n.rect()).collect();
    let fits = |r: &&egui::Rect| r.top() >= map.bottom() && r.bottom() <= bottom.top();
    assert!(
        found.iter().any(|r| fits(&r)),
        "{label} is at {found:?}, the map at {map:?}"
    );
}

/// Presses a button where a person can: all of it inside the window, with nothing over it.
fn click(h: &mut Harness<'static, App>, label: &str) {
    let rect = h.get_by_label(label).rect();
    assert!(
        window(h).contains_rect(rect),
        "{label} is out of reach at {rect:?}"
    );
    let node = h.get_by_label(label);
    assert!(!node.accesskit_node().is_disabled(), "{label} is off");
    node.click();
    h.run_steps(2);
}

pub(super) fn wheel(h: &mut Harness<'static, App>, at: egui::Pos2, by: f32) {
    h.hover_at(at);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Wheel,
        delta: egui::vec2(0.0, by),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(20);
}

fn map_stays(name: &str, size: [f32; 2], pixels: f32) {
    let _window = one_window();
    let (mut h, dir) = compared(name, size, pixels);
    h.run_steps(5);
    picture(&mut h, &format!("{name}, one note"));
    map_in_view(&h, "one note");
    h.state_mut().map.notes.extend(NOTES.map(Into::into));
    h.run_steps(5);
    picture(&mut h, name);
    map_in_view(&h, "notes about the map");
    all_notes(h.state_mut());
    h.run_steps(5);
    picture(&mut h, &format!("{name}, every note"));
    let map = map_in_view(&h, "every note");
    // None of them is lost: a screen reader gets all of it.
    for text in NOTES.iter().chain([&ERROR, &NOTICE]) {
        h.get_by_label_contains(text);
    }
    // The results have their headline and the first rows, and the rest can be scrolled to.
    in_panel(&h, "mesh-2d-placeholder.hdf", map);
    in_panel(&h, "Compared with", map);
    in_panel(&h, "Bitwise identical", map);
    let below = egui::pos2(map.center().x, map.bottom() + 100.0);
    wheel(&mut h, below, -2000.0);
    in_panel(&h, "Run summary", map);
    // The runs too.
    h.state_mut().below = Some(Tab::Runs);
    h.run_steps(5);
    picture(&mut h, &format!("{name}, runs"));
    let map = map_in_view(&h, "runs");
    in_panel(&h, "Completed", map);
    in_panel(&h, "View results", map);
    // The coordinate system can be entered.
    h.state_mut().below = Some(Tab::Results);
    reach_apply(&mut h, "usual sides");
    // Also between the widest panels at the sides.
    all_notes(h.state_mut());
    h.run_steps(5);
    drag_edge(&mut h, map.right_center(), egui::vec2(-600.0, 0.0));
    let map = map_in_view(&h, "wide at the right");
    drag_edge(&mut h, map.left_center(), egui::vec2(600.0, 0.0));
    picture(&mut h, &format!("{name}, wide sides"));
    let map = map_in_view(&h, "wide sides");
    let below = egui::pos2(map.center().x, map.bottom() + 100.0);
    wheel(&mut h, below, 2000.0);
    in_panel(&h, "Compared with", map);
    reach_apply(&mut h, "wide sides");
    drop(h);
    remove(&dir);
}

/// Enters a coordinate system.
fn reach_apply(h: &mut Harness<'static, App>, what: &str) {
    h.state_mut().opening = None;
    h.state_mut().crs = "EPSG:2965".into();
    h.run_steps(5);
    map_in_view(h, what);
    click(h, "Apply");
    assert!(h.state().map_job.is_some(), "Apply did nothing");
    h.state_mut().map_job = None;
}

#[test]
fn the_map_stays_in_the_smallest_window() {
    map_stays("small window", [900.0, 560.0], 1.0);
}

#[test]
fn the_map_stays_on_a_scaled_screen() {
    map_stays("scaled window", [1100.0, 700.0], 2.0);
}

/// Whether all of a text is on the screen, in the list over the window.
fn listed(h: &Harness<'static, App>, text: &str) -> bool {
    let over = |p| h.ctx.layer_id_at(p) != Some(egui::LayerId::background());
    h.get_all_by_label(text).any(|n| {
        let r = n.rect();
        window(h).contains_rect(r) && over(r.left_top()) && over(r.left_bottom())
    })
}

#[test]
fn every_note_can_be_brought_into_view() {
    let _window = one_window();
    let (mut h, dir) = compared("all notes", [900.0, 560.0], 1.0);
    let first = h.state().map.notes[0].clone();
    let last = "The last one: 12 cells have no value and are left blank on the map.";
    let area = |n| format!("Flow area {n} is not drawn: its file has no corner points for it.");
    let notes = &mut h.state_mut().map.notes;
    notes.extend((1..=20).map(area));
    notes.push(last.into());
    h.run_steps(5);
    map_in_view(&h, "many notes");
    let height = |name: &str| h.get_by_label(name).rect().height();
    assert_eq!(height("Show all"), height("Full extent"));
    click(&mut h, "Show all");
    h.run_steps(5);
    picture(&mut h, "all notes, open");
    assert!(listed(&h, &first) && !listed(&h, last));
    let at = h.get_by_label(&first).rect().center();
    wheel(&mut h, at, -5000.0);
    picture(&mut h, "all notes, the last");
    assert!(listed(&h, last) && !listed(&h, &first), "with the wheel");
    // Without a mouse.
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label(last).is_none(), "Escape closes the list");
    h.get_by_label("Show all").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(5);
    h.key_press(egui::Key::Home);
    h.run_steps(5);
    assert!(listed(&h, &first) && !listed(&h, last), "with Home");
    for _ in 0..4 {
        h.key_press(egui::Key::PageDown);
        h.run_steps(5);
    }
    assert!(listed(&h, last), "with Page Down");
    h.key_press(egui::Key::PageUp);
    h.run_steps(5);
    assert!(!listed(&h, last), "with Page Up");
    h.key_press(egui::Key::End);
    h.run_steps(5);
    assert!(listed(&h, last), "with End");
    h.key_press(egui::Key::Escape);
    // One note can be too long too. One that fits needs no button.
    h.state_mut().map.notes = vec![ERROR.into()];
    h.run_steps(5);
    click(&mut h, "Show all");
    h.run_steps(5);
    assert!(listed(&h, ERROR), "one long note");
    h.key_press(egui::Key::Escape);
    h.state_mut().map.notes = vec!["Short.".into()];
    h.run_steps(5);
    assert!(h.query_by_label("Show all").is_none());
    drop(h);
    remove(&dir);
}

/// The height of the panel below the map, from its edge to the line at the bottom of the window.
fn below(h: &Harness<'static, App>, map: egui::Rect) -> f32 {
    let bottom = h.get_by_label_contains("Experimental. The Fast Unsteady");
    bottom.rect().top() - map.bottom()
}

/// Drags the edge of a panel that is near a point.
fn drag_edge(h: &mut Harness<'static, App>, near: egui::Pos2, by: egui::Vec2) {
    let edges = h.get_all_by_role(egui::accesskit::Role::Splitter);
    let edges: Vec<egui::Rect> = edges.map(|n| n.rect()).collect();
    let level = |r: &egui::Rect| r.width() > r.height();
    let mut edges = edges.iter().filter(|r| level(r) == (by.x == 0.0));
    let edge = edges.find(|r| r.expand(14.0).contains(near));
    let edge = *edge.expect("no edge there");
    let from = edge.center();
    h.hover_at(from);
    h.run_steps(2);
    h.drag_at(from);
    h.run_steps(2);
    for part in [0.5, 1.0] {
        h.hover_at(from + by * part);
        h.run_steps(2);
    }
    h.drop_at(from + by);
    h.run_steps(3);
    let mut edges = h.get_all_by_role(egui::accesskit::Role::Splitter);
    let stayed = edges.any(|n| n.rect() == edge);
    assert!(!stayed, "the edge at {from:?} did not move");
}

/// Drags the edge between the map and the panel below it up or down.
pub(super) fn drag_below(h: &mut Harness<'static, App>, by: f32) {
    let map = map_in_view(h, "before dragging");
    drag_edge(h, map.center_bottom(), egui::vec2(0.0, by));
}

#[test]
fn a_height_the_user_chose_comes_back_when_the_window_grows() {
    let _window = one_window();
    let (mut h, dir) = compared("chosen height", [1360.0, 860.0], 1.0);
    all_notes(h.state_mut());
    h.run_steps(5);
    let first = below(&h, map_in_view(&h, "large"));
    drag_below(&mut h, -120.0);
    let chosen = below(&h, map_in_view(&h, "dragged"));
    assert!(
        (chosen - first - 120.0).abs() < 4.0,
        "{first}, then {chosen}"
    );
    // Other words in the panel do not change it either.
    h.state_mut().below = Some(Tab::Runs);
    h.run_steps(5);
    h.state_mut().below = Some(Tab::Results);
    h.run_steps(5);
    let small = |h: &mut Harness<'static, App>, size: [f32; 2]| {
        h.set_size(size.into());
        h.run_steps(5);
        let map = map_in_view(h, "small again");
        in_panel(h, "Compared with", map);
        below(h, map)
    };
    let least = small(&mut h, [900.0, 560.0]);
    assert!(least < chosen - 50.0, "{least}");
    small(&mut h, [1100.0, 700.0]);
    let again = small(&mut h, [1360.0, 860.0]);
    assert!((again - chosen).abs() < 2.0, "{chosen}, then {again}");
    // A height chosen in the small window is the new choice.
    h.state_mut().below = Some(Tab::Results);
    h.state_mut().notices.clear();
    let before = small(&mut h, [900.0, 640.0]);
    drag_below(&mut h, 30.0);
    let after = below(&h, map_in_view(&h, "dragged in a small window"));
    assert!(
        (before - after - 30.0).abs() < 4.0,
        "{before}, then {after}"
    );
    let large = small(&mut h, [1360.0, 860.0]);
    assert!((large - after).abs() < 2.0, "{after}, then {large}");
    drop(h);
    remove(&dir);
}

/// The buttons that have a plan's files made, whatever they say.
fn starts(h: &Harness<'static, App>) -> Vec<bool> {
    let names = [
        "Run, Pre-compute",
        "Run anyway, Pre-compute",
        "Run anyway, Pre-compute",
    ];
    let found = names.iter().flat_map(|n| h.query_all_by_label(n));
    found.map(|n| !n.accesskit_node().is_disabled()).collect()
}

#[test]
fn a_plan_that_is_not_prepared_has_one_button_for_that() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("one button");
    let mut h = harness(app);
    let ctx = h.ctx.clone();
    super::early_tests::looked(&mut h);
    let select = |h: &mut Harness<'static, App>, plan: usize| {
        h.state_mut().select(plan, &ctx);
        wait(h, "map", |a| a.map_job.is_none());
        h.run_steps(3);
    };
    select(&mut h, 4);
    picture(&mut h, "one button, not started");
    assert_eq!(starts(&h), [true], "not started");
    h.get_by_label_contains("Pre-compute prepares the inputs for the map.");
    // It is in view there in the smallest window too.
    h.set_size([900.0, 560.0].into());
    h.run_steps(5);
    picture(&mut h, "one button, small window");
    let button = h.get_by_label("Run, Pre-compute").rect();
    let layers = h.get_by_label("Features").rect();
    assert!(button.bottom() <= layers.top(), "{button:?}, {layers:?}");
    h.set_size([1360.0, 860.0].into());
    h.run_steps(5);
    // The empty map says where to go when the plan is hidden.
    h.state_mut().plan_panel = false;
    h.run_steps(3);
    assert_eq!(starts(&h).len(), 0);
    h.get_by_label_contains("Pre-compute prepares the inputs for the map.");
    h.state_mut().plan_panel = true;
    h.run_steps(3);
    // The stand-in for HEC-RAS cannot do this plan.
    press(&mut h, "Run, Pre-compute");
    wait(&mut h, "failure", |a| a.make.failed.contains_key("p05"));
    wait(&mut h, "the end", |a| !a.make.working());
    picture(&mut h, "one button, failed");
    assert_eq!(starts(&h), [true], "failed");
    h.get_by_label_contains("details of pre-compute").click();
    h.run_steps(4);
    h.get_by_label_contains("no files");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    // It never ends with this one.
    select(&mut h, 5);
    press(&mut h, "Run, Pre-compute");
    wait(&mut h, "work", |a| a.make.stage("p06") == Some(true));
    picture(&mut h, "one button, working");
    assert!(starts(&h).is_empty(), "it cannot be started twice");
    h.get_by_label("Stop Pre-compute");
    h.state_mut().make.stop();
    wait(&mut h, "stop", |a| !a.make.working());
    drop(h);
    remove(&dir);
}

/// The colour and size of the text on the screen that holds these words.
fn looks(h: &Harness<'static, App>, words: &str) -> (Color32, f32) {
    let texts = look::tests::texts(&h.output().shapes);
    let found = texts.iter().find(|(t, _)| t.galley.text().contains(words));
    let (t, color) = found.unwrap_or_else(|| panic!("{words:?} is not on the screen"));
    (*color, t.galley.job.sections[0].format.font_id.size)
}

#[test]
fn only_an_output_this_plan_asks_for_is_a_warning() {
    let _window = one_window();
    let (prj, engine) = small_project("left out");
    // Plan 02 asks for a restart file too, which the engine does not write.
    does(prj.parent().unwrap(), "02", "restart");
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    app.hold_maps = true;
    open(&mut app, &prj);
    let mut h = harness(app);
    let ctx = h.ctx.clone();
    let style = h.ctx.global_style();
    let small = egui::TextStyle::Small.resolve(&style).size;
    let normal = style.visuals.text_color();
    let amber = look::LIGHT.warn.text;
    assert!(!style.visuals.dark_mode);
    for plan in [0, 1] {
        h.state_mut().select(plan, &ctx);
        wait(&mut h, "assessment", checked);
        let usual = "Will be left out: no DSS file";
        h.get_by_label(usual);
        assert_eq!(looks(&h, usual), (normal, small), "plan {plan}");
    }
    let own = "Will be left out: no restart file";
    h.get_by_label(own);
    assert_eq!(looks(&h, own).0, amber);
    picture(&mut h, "left out");
    // The same in the list of runs.
    press(&mut h, "Run, Compute");
    wait(&mut h, "start", |a| a.before.is_none());
    wait(&mut h, "run", |a| !a.busy());
    h.state_mut().below = Some(Tab::Runs);
    h.run_steps(5);
    assert_eq!(looks(&h, "Left out: no DSS file"), (normal, small));
    assert_eq!(looks(&h, "Left out: no restart file").0, amber);
    picture(&mut h, "left out of a run");
    drop(h);
    remove(prj.parent().unwrap());
}

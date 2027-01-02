//! Drives the real window without a screen.
//!
//! The tests that need HEC-RAS files are ignored by default. They read `RAS_GUI_TEST_PRJ` (a
//! project whose current plan the engine supports, or would with its permission),
//! `RAS_GUI_TEST_REFUSED_PRJ` (one whose plan needs a permission) and `FAST_UNSTEADY_EXE`; also
//! `RAS_GUI_TEST_MKL` and `RAS_GUI_TEST_GPU_PLUGIN` when the engine needs them. They write only
//! under those projects' `fast-unsteady-runs`:
//!
//! `cargo test -p ras-commander-desktop -- --ignored`

use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT as _, Queryable as _};
use ras_gui_core::layers::Layers;
use ras_gui_core::mapper::{Item, Mapper, What};
use ras_gui_core::native::{Release, Tools};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

#[path = "../../core/tests/data/prepared.rs"]
pub(super) mod prepared;

pub(super) const SIZE: [f32; 2] = [1360.0, 860.0];

/// Held by each test that opens a window. The program has one window; two graphics devices in one
/// process, both saving pictures on a busy machine, sometimes crashed the test program. Under
/// `cargo nextest` each test has a process of its own, and windows are tested side by side.
pub(super) fn one_window() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tries this again while Windows refuses. It does for a moment after a program in a folder has ended, or
/// while the window still reads there.
#[track_caller]
pub(super) fn soon<T>(what: impl Fn() -> std::io::Result<T>) -> T {
    let start = Instant::now();
    loop {
        match what() {
            Ok(done) => return done,
            Err(e) => assert!(start.elapsed() < Duration::from_secs(20), "{e}"),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Removes what a test made.
#[track_caller]
pub(super) fn remove(dir: impl AsRef<Path>) {
    soon(|| std::fs::remove_dir_all(dir.as_ref()));
}

pub(super) fn open(app: &mut App, path: &Path) {
    let ctx = egui::Context::default();
    app.open_project(path, &ctx);
    assert!(app.able().is_empty());
    let start = Instant::now();
    while app.opening.is_some() {
        assert!(start.elapsed() < Duration::from_secs(60), "timed out");
        std::thread::sleep(Duration::from_millis(10));
        app.poll(&ctx);
    }
}

fn engine_settings() -> Settings {
    let path = |name| std::env::var_os(name).map(PathBuf::from);
    Settings {
        mkl_dir: path("RAS_GUI_TEST_MKL"),
        gpu_plugin: path("RAS_GUI_TEST_GPU_PLUGIN"),
        ..Settings::default()
    }
}

/// Whether the engine has answered about the selected plan.
pub(super) fn checked(app: &App) -> bool {
    app.key().is_some_and(|k| app.answers(&k).is_some())
}

/// The stand-in writes no real results. The snapshot worker reads them after the run and
/// its notice can change the layout in the middle of the next click.
pub(super) fn snapshot_notice(h: &mut Harness<'static, App>) {
    wait(h, "word of its snapshot", |a| {
        a.notices.iter().any(|(_, t)| t.starts_with("Snapshot: "))
    });
}

/// Reads the project again, as is done when HEC-RAS has made files.
pub(super) fn read_again(h: &mut Harness<'static, App>) {
    let ctx = h.ctx.clone();
    let project = &h.state().project.as_ref().unwrap().path;
    let project = Project::open_with_notes(project, &h.state().settings.attempts()).unwrap();
    h.state_mut().refreshed(project, None, &ctx);
}

/// What a list in the window does with the item that is picked.
pub(super) fn chosen(h: &mut Harness<'static, App>, what: Chosen) {
    let ctx = h.ctx.clone();
    h.state_mut().choose(what, &ctx);
}

/// Whether the engine still looks at plans that were asked to be run.
fn looking(app: &App) -> bool {
    app.before.is_some() && app.question().is_none()
}

pub(super) fn harness(app: App) -> Harness<'static, App> {
    Harness::builder().with_size(SIZE).wgpu().build_ui_state(
        |ui, app: &mut App| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx, None);
            app.ui(ui);
        },
        app,
    )
}

pub(super) fn wait(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    h.run_steps(4);
}

/// Fails unless the whole button is inside the window, where a user can press it.
pub(super) fn prepare_ticked(h: &mut Harness<'static, App>, plans: &[&str], count: usize) {
    h.state_mut().ticked = plans.iter().map(|s| s.to_string()).collect();
    h.run_steps(4);
    press(h, "Steps");
    let label = format!("Pre-compute: {count} plan");
    h.get_by_label_contains(&label).click();
    h.run_steps(4);
}

fn queue_press(h: &Harness<'static, App>, label: &str) -> egui::Rect {
    let node = h.get_all_by_label(label).next().unwrap();
    let rect = node.rect();
    assert!(
        rect.min.x >= 0.0 && rect.min.y >= 0.0 && rect.max.x <= SIZE[0] && rect.max.y <= SIZE[1],
        "{label} is out of reach at {rect:?}"
    );
    node.click();
    rect
}

/// Stop after the input event, before another layout pass can poll the job it starts.
pub(super) fn step_once(h: &mut Harness<'static, App>) {
    let passes = h.ctx.options(|o| o.max_passes);
    h.ctx
        .options_mut(|o| o.max_passes = std::num::NonZeroUsize::MIN);
    h.step();
    h.ctx.options_mut(|o| o.max_passes = passes);
}

pub(super) fn press_to_start(h: &mut Harness<'static, App>, label: &str) {
    queue_press(h, label);
    step_once(h);
}

pub(super) fn press(h: &mut Harness<'static, App>, label: &str) {
    let rect = queue_press(h, label);
    h.run_steps(2);
    // A click takes three frames, and misses a button that moves between them.
    if let Some(now) = h.query_all_by_label(label).next().map(|n| n.rect())
        && now != rect
    {
        println!("{label} moved from {rect:?} to {now:?} while it was pressed");
    }
}

/// Opens Engine files, with the button at the top that says how the engine stands.
pub(super) fn press_engine(h: &mut Harness<'static, App>) {
    let (_, word, _) = h.state().engine_state(h.ctx.content_rect().width());
    press(h, &word);
}

/// Reads the project again, with the menu behind its name.
pub(super) fn press_reload(h: &mut Harness<'static, App>) {
    let title = h.state().project.as_ref().unwrap().title.clone();
    press(h, &format!("Project: {title}"));
    press(h, "Reload");
}

pub(super) fn wait_for_map(h: &mut Harness<'static, App>) {
    wait(h, "map", |a| a.map_job.is_none());
    assert_eq!(h.state().error(), None);
    println!("map notes: {:?}", h.state().map.notes);
    assert!(h.state().map.shown.is_some());
    assert!(!h.state().map.layer_names().is_empty());
    // RustGIS draws in the background and shows the last image, stretched, until it is done.
    settle(h);
}

pub(super) fn line_layer(name: &str, points: &[[f64; 2]]) -> layers::Layer {
    let mut shapes = layers::Shapes::default();
    shapes.push([points.iter().copied()]);
    layers::Layer {
        name: name.into(),
        kind: layers::LayerKind::Lines,
        columns: Vec::new(),
        shapes,
    }
}

pub(super) fn wish(crs: &str, unit: &str) -> map::Wish {
    map::Wish {
        crs: crs.into(),
        unit: unit.into(),
        ..map::Wish::default()
    }
}

fn show(map: &mut Map, layers: Layers, crs: &str, unit: &str) -> Result<(), String> {
    let file = Path::new("a.hdf");
    let made = map::make(file, Some(layers), Mapper::default(), wish(crs, unit))?;
    map.show(file.into(), made)?;
    map.land();
    Ok(())
}

/// Draws the geometry or plan HDF in `RAS_GUI_TEST_MESH` and prints how long the window's own
/// thread was busy. A long frame is a window that does not answer.
#[test]
fn a_large_mesh_leaves_the_window_free() {
    let Some(file) = std::env::var_os("RAS_GUI_TEST_MESH") else {
        return;
    };
    let _window = one_window();
    let mut h = harness(App::new(Settings::default()));
    h.run_steps(4);
    let ctx = h.ctx.clone();
    let project = Project::open(&small_project("mesh").0).unwrap();
    h.state_mut().project = Some(Arc::new(project));
    h.state_mut().load_map(file.into(), &ctx);
    let start = std::time::Instant::now();
    let frame = |h: &mut Harness<'static, App>, what: &str, n: usize| {
        let mut times = Vec::new();
        for _ in 0..n {
            let t = std::time::Instant::now();
            h.step();
            times.push(t.elapsed().as_millis());
            std::thread::sleep(Duration::from_millis(16));
        }
        let max = times.iter().max().copied().unwrap_or(0);
        if max > 60 || n > 1 {
            println!(
                "{:?} {what}: longest frame {max} ms of {n}",
                start.elapsed()
            );
        }
        max
    };
    while h.state().map_job.is_some() {
        frame(&mut h, "loading", 1);
    }
    frame(&mut h, "shown", 100);
    println!("notes {:?}", h.state().map.notes);
    picture(&mut h, "mesh-full");
    let middle = h.get_by_label("Full extent").rect().center() + egui::vec2(300.0, 350.0);
    for zoom in 0..8 {
        h.input_mut().events.push(egui::Event::PointerMoved(middle));
        h.input_mut().events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: egui::vec2(0.0, 200.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        });
        frame(&mut h, &format!("zoom {zoom}"), 60);
    }
    picture(&mut h, "mesh-near");
}

/// The solvers on the screen that have their command-line word for a name. In the engine's log, which is
/// in the type of a console, and under the pointer it belongs.
pub(super) fn bare_words(h: &Harness<'static, App>) -> Vec<String> {
    fn add(shape: &egui::Shape, found: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(all) => all.iter().for_each(|s| add(s, found)),
            egui::Shape::Text(t) => {
                let mut parts = t.galley.job.sections.iter();
                if parts.any(|s| s.format.font_id.family == egui::FontFamily::Monospace) {
                    return;
                }
                let about = |line: &&str| Solver::ALL.iter().any(|s| s.about() == *line);
                let lines = t.galley.text().lines().filter(|line| !about(line));
                // The name of a file or folder is one word.
                let words = lines
                    .flat_map(|l| l.split(|c: char| !c.is_alphanumeric() && !"-_".contains(c)));
                let bare = words.filter(|w| Solver::from_flag(w).is_some());
                found.extend(bare.map(str::to_owned));
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for s in &h.output().shapes {
        add(&s.shape, &mut found);
    }
    found
}

/// Saves what is in the window, which has a sign wherever a colour says something and no command-line
/// word for a solver.
pub(super) fn picture(h: &mut Harness<'static, App>, name: &str) {
    let dark = h.ctx.global_style().visuals.dark_mode;
    let alone = look::tests::without_a_sign(dark, &h.output().shapes);
    assert!(alone.is_empty(), "{name}: no sign before {alone:?}");
    let bare = bare_words(h);
    assert!(bare.is_empty(), "{name} names solvers {bare:?}");
    if let Some(dir) = std::env::var_os("RAS_GUI_TEST_PICTURES") {
        let image = h.render().unwrap();
        image
            .save(PathBuf::from(dir).join(format!("{name}.png")))
            .unwrap();
    }
}

#[test]
fn without_a_project_the_window_offers_to_open_one() {
    let _window = one_window();
    let mut h = harness(App::new(Settings::default()));
    h.run_steps(4);
    h.get_by_label("Open a HEC-RAS project");
    h.get_by_label("Inspect its plans and run them with HEC-RAS or the Fast Unsteady Engine.");
    picture(&mut h, "welcome");
    h.set_size(egui::vec2(900.0, 560.0));
    h.state_mut().report(
        Notice::General,
        "Could not open project. The plan file is missing.".into(),
    );
    h.run_steps(5);
    picture(&mut h, "error");
    press(&mut h, "Dismiss");
    assert!(h.state().error().is_none());
    // The engine's files can be looked at, here with none found.
    h.state_mut().engine = None;
    h.run_steps(2);
    press_engine(&mut h);
    h.run_steps(5);
    picture(&mut h, "engine");
}

#[test]
fn engine_files_can_be_opened_with_a_working_engine() {
    let _window = one_window();
    let mut app = App::new(Settings::default());
    app.engine = Some(ras_gui_core::engine::Engine::new(PathBuf::from(
        "engine.exe",
    )));
    let mut h = harness(app);
    h.run_steps(4);
    press_engine(&mut h);
    h.run_steps(4);
    h.get_by_label("Engine");
}

#[test]
fn the_engine_files_window_names_a_python_and_looking_again() {
    let _window = one_window();
    let mut app = App::new(Settings::default());
    app.engine = None;
    let mut h = harness(app);
    h.run_steps(4);
    press_engine(&mut h);
    h.run_steps(4);
    h.get_by_label("Python");
    h.get_by_label("Look again");
}

#[test]
fn looking_again_searches_even_when_nothing_is_missing() {
    let mut app = App::new(Settings::default());
    app.make.tools = Some(Job::Ready(Tools {
        releases: vec![Release {
            name: "6.6".into(),
            exe: PathBuf::new(),
        }],
        python: Some(PathBuf::from("python.exe")),
        ..Tools::default()
    }));
    assert!(app.make.tools.as_ref().and_then(Job::ready).is_some());
    app.make.look_again();
    assert!(app.make.tools.is_none(), "the search starts again");
}

#[test]
fn damaged_settings_are_shown_in_the_window() {
    let _window = one_window();
    let notice = "The choices saved at some place could not be read.".to_owned();
    let settings = Settings {
        notice: Some(notice.clone()),
        ..Settings::default()
    };
    let mut h = harness(App::new(settings));
    h.run_steps(4);
    h.get_by_label(&notice);
    press(&mut h, "Dismiss");
    assert!(h.state().notices.is_empty());
}

#[test]
fn look_again_in_the_window_searches_again() {
    let _window = one_window();
    let mut app = App::new(Settings::default());
    app.engine = None;
    app.make.tools = Some(Job::Ready(Tools {
        precompute: Some(PathBuf::from("old-marker.exe")),
        ..Tools::default()
    }));
    let mut h = harness(app);
    h.run_steps(4);
    press_engine(&mut h);
    h.run_steps(4);
    press(&mut h, "Look again");
    h.run_steps(4);
    let ready = h
        .state()
        .make
        .tools
        .as_ref()
        .and_then(Job::ready)
        .map(|t| t.precompute.clone());
    assert_ne!(
        ready,
        Some(Some(PathBuf::from("old-marker.exe"))),
        "the old search is not kept"
    );
}

#[test]
fn a_bad_chosen_python_is_said_in_the_engine_files_window() {
    let _window = one_window();
    let mut app = App::new(Settings::default());
    app.engine = None;
    app.settings.python = Some(PathBuf::from("chosen-python.exe"));
    app.make.tools = Some(Job::Ready(Tools {
        python: Some(PathBuf::from("found-python.exe")),
        chosen_python_problem: Some(
            "The Python you chose has no RAS Commander, so the one found automatically is \
             being used."
                .into(),
        ),
        ..Tools::default()
    }));
    let mut h = harness(app);
    h.run_steps(4);
    press_engine(&mut h);
    h.run_steps(4);
    h.get_by_label("Python");
    h.get_by_label(
        "The Python you chose has no RAS Commander, so the one found automatically is \
         being used.",
    );
}

#[test]
fn the_window_is_drawn_while_a_chooser_is_open() {
    use egui_kittest::kittest::NodeT as _;
    let _window = one_window();
    let mut app = App::new(Settings::default());
    let (_keep, rx) = std::sync::mpsc::channel();
    app.pick = Some((Pick::Engine, Job::Working(rx)));
    let mut h = harness(app);
    h.run_steps(6);
    h.get_by_label("Open a HEC-RAS project");
    assert!(matches!(
        h.state().pick,
        Some((Pick::Engine, Job::Working(_)))
    ));
    // Opening another one is not offered while this one is open.
    let choose = h.get_all_by_label("Choose a .prj file…").next().unwrap();
    assert!(choose.accesskit_node().is_disabled(), "a second chooser");
}

#[test]
fn a_chooser_that_died_is_freed_and_said() {
    let mut app = App::new(Settings::default());
    let ctx = egui::Context::default();
    // The sender is gone at once: the worker died without answering.
    app.pick = Some((Pick::Engine, Job::Working(std::sync::mpsc::channel().1)));
    app.poll(&ctx);
    assert!(app.pick.is_none());
    let notice = app.error().expect("a word about it");
    assert!(
        notice.contains("file window could not be opened"),
        "{notice}"
    );
    app.projection = Some(Job::Working(std::sync::mpsc::channel().1));
    app.poll(&ctx);
    assert!(app.projection.is_none());
}

#[test]
fn opening_another_project_drops_an_open_project_choice() {
    let mut app = App::new(Settings::default());
    let ctx = egui::Context::default();
    let (_keep, rx) = std::sync::mpsc::channel();
    app.pick = Some((Pick::Project, Job::Working(rx)));
    app.open_project(Path::new("other.prj"), &ctx);
    assert!(app.pick.is_none());
}

#[test]
fn an_engine_answer_after_the_window_closed_changes_nothing() {
    let mut app = App::new(Settings::default());
    let ctx = egui::Context::default();
    assert!(!app.engine_files);
    app.pick = Some((Pick::Engine, Job::Ready(Some(PathBuf::from("late.exe")))));
    app.poll(&ctx);
    assert_eq!(app.settings.engine, None);
}

#[test]
fn a_second_chooser_cannot_open_and_a_late_answer_changes_nothing_while_busy() {
    let mut app = App::new(Settings::default());
    let ctx = egui::Context::default();
    let (_keep, rx) = std::sync::mpsc::channel();
    app.pick = Some((Pick::Engine, Job::Working(rx)));
    app.start_pick(Pick::Python, &ctx);
    assert!(matches!(app.pick, Some((Pick::Engine, _))));
    // While another project is being opened, a finished pick changes nothing.
    let (_opening, opening) = std::sync::mpsc::channel();
    app.opening = Some((PathBuf::from("other.prj"), Job::Working(opening)));
    app.engine_files = true;
    app.pick = Some((Pick::Engine, Job::Ready(Some(PathBuf::from("late.exe")))));
    app.poll(&ctx);
    assert_eq!(app.settings.engine, None);
    assert!(app.pick.is_none());
    // And the user is told that it was not taken.
    let error = app.error().expect("told");
    assert!(error.contains("not taken"), "{error}");
    app.notices.clear();
    app.engine_files = true;
    // Idle again, the same answer is taken.
    app.opening = None;
    app.pick = Some((Pick::Engine, Job::Ready(Some(PathBuf::from("late.exe")))));
    app.poll(&ctx);
    assert_eq!(app.settings.engine, Some(PathBuf::from("late.exe")));
    // A project pick that finishes while another project is being opened changes nothing.
    let (_opening, opening) = std::sync::mpsc::channel();
    app.opening = Some((PathBuf::from("other.prj"), Job::Working(opening)));
    app.pick = Some((Pick::Project, Job::Ready(Some(PathBuf::from("late.prj")))));
    app.poll(&ctx);
    let opening = app.opening.as_ref().map(|(p, _)| p.clone());
    assert_eq!(opening, Some(PathBuf::from("other.prj")));
}

#[test]
fn a_projection_answer_counts_only_for_what_it_was_asked_for() {
    let ctx = egui::Context::default();
    let file = PathBuf::from("a.p01.hdf");
    let mut app = App::new(Settings::default());
    let (_keep, rx) = std::sync::mpsc::channel();
    app.map_job = Some((file.clone(), Job::Working(rx)));
    // Asked for this file with nothing typed; the same answer is used.
    app.projection_stamp = Some((Some(file.clone()), String::new()));
    app.projection = Some(Job::Ready(Some(Ok("EPSG:2278".into()))));
    app.poll(&ctx);
    assert_eq!(app.crs, "EPSG:2278");
    // Asked again, then a system is typed and applied: the typed one wins.
    app.projection_stamp = Some((Some(file.clone()), String::new()));
    app.projection = Some(Job::Ready(Some(Ok("EPSG:2278".into()))));
    app.crs = "EPSG:2965".into();
    app.poll(&ctx);
    assert_eq!(app.crs, "EPSG:2965", "what was typed meanwhile wins");
    // Asked for another file than the one being read: not used.
    app.projection_stamp = Some((Some(PathBuf::from("other.hdf")), "EPSG:2965".into()));
    app.projection = Some(Job::Ready(Some(Ok("EPSG:2278".into()))));
    app.poll(&ctx);
    assert_eq!(app.crs, "EPSG:2965", "it was asked for other results");
}

#[test]
fn look_again_is_not_offered_while_a_chooser_is_open() {
    use egui_kittest::kittest::NodeT as _;
    let _window = one_window();
    let mut app = App::new(Settings::default());
    app.engine = None;
    let mut h = harness(app);
    h.run_steps(4);
    press_engine(&mut h);
    h.run_steps(4);
    let (_keep, rx) = std::sync::mpsc::channel();
    h.state_mut().pick = Some((Pick::Engine, Job::Working(rx)));
    h.run_steps(3);
    let again = h.get_all_by_label("Look again").next().unwrap();
    assert!(again.accesskit_node().is_disabled());
}

#[test]
fn the_start_message_says_what_to_try() {
    let text = startup_message("boom in the driver");
    assert!(text.contains("could not be opened"), "{text}");
    assert!(text.contains("graphics driver"), "{text}");
    assert!(text.contains("Remote Desktop"), "{text}");
    assert!(text.contains("WGPU_BACKEND=gl"), "{text}");
    assert!(text.contains("boom in the driver"), "{text}");
}

#[test]
fn a_file_that_is_no_project_is_an_error_not_a_crash() {
    let mut app = App::new(Settings::default());
    open(&mut app, Path::new(file!()));
    assert!(app.project.is_none());
    assert!(app.error().is_some());
}

#[test]
fn layers_land_on_the_map_in_the_models_coordinates() {
    let map = &mut Map::default();
    // NAD83 / Indiana East (US survey feet), near Muncie.
    let data = || {
        let mut cells = layers::Shapes::default();
        for x in [405950.0, 406000.0, 406050.0] {
            let (y, side) = (1800000.0, 50.0);
            cells.push([[[x, y], [x + side, y], [x + side, y + side], [x, y]]]);
        }
        let mesh = layers::Layer {
            name: "Cell Faces".into(),
            kind: layers::LayerKind::Cells,
            // RustGIS would take values that begin with blanks for text.
            columns: vec![(
                "max_depth".into(),
                layers::Column::Number(vec![None, Some(2.0), Some(3.0)]),
            )],
            shapes: cells,
        };
        let name = layers::Column::Text(vec!["White".into()]);
        let line = [[406000.0, 1800000.0], [406100.0, 1800050.0]];
        let mut sections = line_layer("Cross Sections", &line);
        sections.columns = vec![("river".into(), name)];
        Layers {
            layers: vec![sections, mesh],
            ..Layers::default()
        }
    };
    show(map, data(), "", "m").unwrap();
    assert!(!map.scale_bar_in_feet());
    let metres = map.extent();
    show(map, data(), "", "ft").unwrap();
    assert!(map.scale_bar_in_feet());
    // RustGIS counts a drawing's coordinates as metres, so feet must arrive converted.
    let feet = map.extent();
    let ratio = (feet[2] - feet[0]) / (metres[2] - metres[0]);
    assert!((ratio - 0.3048).abs() < 1e-6, "{ratio}");
    assert!(!map.placed, "an unknown coordinate system is never guessed");
    assert_eq!(map.notes.len(), 1, "{:?}", map.notes);
    let names = ["Cross Sections", "Cell Faces", "Depth (Max)"];
    assert_eq!(map.layer_names(), names, "the one on top first");
    show(map, data(), "EPSG:2965", "ft").unwrap();
    assert!(map.scale_bar_in_feet());
    assert!(map.placed);
    assert!(map.notes.is_empty(), "{:?}", map.notes);
    assert_eq!(map.layer_names(), names);
    assert_eq!(map.depth_classes().last().unwrap().2, 15.0);
    let [west, south, east, north] = map.extent();
    assert!((-86.0..-84.0).contains(&west) && (-86.0..-84.0).contains(&east));
    assert!((39.0..41.0).contains(&south) && (39.0..41.0).contains(&north));
}

#[test]
#[ignore = "needs RAS_GUI_TEST_PRJ and FAST_UNSTEADY_EXE"]
fn a_plan_is_opened_run_compared_and_mapped() {
    let _window = one_window();
    let prj = PathBuf::from(std::env::var_os("RAS_GUI_TEST_PRJ").expect("RAS_GUI_TEST_PRJ"));
    let mut app = App::new(engine_settings());
    assert!(app.engine.is_some(), "no engine");
    open(&mut app, &prj);
    assert_eq!(app.error(), None);
    let before = app.runs.len();
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    picture(&mut h, "plan");
    let able = h.state().able();
    println!("solvers that can run it: {able:?}");
    assert!(
        able.contains(&h.state().solver),
        "the engine refuses this plan"
    );
    let several = able.len() > 1 && !h.state().one_solver_only();
    let able = if several {
        able
    } else {
        vec![h.state().solver]
    };
    if several {
        press(&mut h, &format!("Run with all {} solvers", able.len()));
    } else {
        press(&mut h, "Run, Compute");
    }
    wait(&mut h, "answers", |a| !looking(a));
    if h.state().question().is_some() {
        // For the permission that a plan can need.
        let button = match able.len() {
            1 => "Run 1 plan".to_owned(),
            n => format!("Start {n} runs"),
        };
        press(&mut h, &button);
    }
    h.run_steps(8);
    picture(&mut h, "running");
    wait(&mut h, "runs", |a| {
        a.running.is_empty() && a.queue.is_empty()
    });
    assert_eq!(h.state().error(), None);
    assert_eq!(h.state().runs.len(), before + able.len());
    for (run, solver) in h.state().runs.iter().zip(able.iter().rev()) {
        assert_eq!(run.status, Status::Written, "{run:?}");
        println!(
            "{}: ran {:?}, {:?} s, tier {:?}, unqualified {:?}, omitted {}",
            solver.flag(),
            run.solver(),
            run.compute_seconds(),
            run.accuracy_tier(),
            run.unqualified(),
            run.omitted.len()
        );
        assert_eq!(run.asked(), Some(solver.flag()));
        assert!(run.solver().is_some());
    }
    picture(&mut h, "runs");
    press(&mut h, "View results");
    let read = |a: &App| {
        a.viewed.as_ref().is_some_and(|v| {
            v.summary.ready().is_some() && v.comparison.as_ref().is_none_or(|j| j.ready().is_some())
        })
    };
    wait(&mut h, "results", read);
    picture(&mut h, "results");
    h.set_size(egui::vec2(900.0, 560.0));
    h.run_steps(5);
    picture(&mut h, "results-small");
    h.set_size(SIZE.into());
    h.run_steps(5);
    let viewed = h.state().viewed.as_ref().unwrap();
    let summary = viewed.summary.ready().unwrap().as_ref().unwrap();
    assert!(!summary.peaks.is_empty());
    // The newest run against HEC-RAS and against each other solver's run.
    let ran = viewed.path.clone();
    let ctx = egui::Context::default();
    for reference in h.state().references(&ran).into_iter().take(able.len()) {
        let name = reference.0.clone();
        let app = h.state_mut();
        app.view_against(ran.clone(), Some(reference), &ctx);
        wait(&mut h, "comparison", read);
        let viewed = h.state().viewed.as_ref().unwrap();
        let rows = viewed.comparison.as_ref().unwrap().ready().unwrap();
        for d in &rows.as_ref().unwrap().rows {
            println!(
                "{name}: {} {} of {} identical, largest {}",
                d.name, d.identical, d.elements, d.largest
            );
        }
    }
    let same = h.state().viewed.as_ref().unwrap().path == ran;
    assert!(same, "comparing changed the run being looked at");
    press(&mut h, "Show on map");
    wait_for_map(&mut h);
    assert_eq!(h.state().map.shown.as_ref(), Some(&ran));
    picture(&mut h, "map");
    h.set_size(egui::vec2(900.0, 560.0));
    h.run_steps(5);
    picture(&mut h, "map-small");
    h.set_size(SIZE.into());
    h.run_steps(5);
    if !h.state().map.placed {
        // Any system will do: what matters is that the run stays on the map.
        h.state_mut().crs = "EPSG:3857".into();
        h.run_steps(2);
        press(&mut h, "Apply");
        wait_for_map(&mut h);
        assert!(h.state().map.placed);
        assert_eq!(h.state().map.shown.as_ref(), Some(&ran));
    }
}

/// Sends one tool call as an agent would, and gives its result.
pub(super) fn agent_call(url: &str, token: &str, name: &str, arguments: &str) -> serde_json::Value {
    use std::io::{Read as _, Write as _};
    let host = url.strip_prefix("http://").unwrap();
    let host = host.strip_suffix("/mcp").unwrap();
    let body = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{name}","arguments":{arguments}}}}}"#
    );
    let mut s = std::net::TcpStream::connect(host).unwrap();
    write!(
        s,
        "POST /mcp HTTP/1.0\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut text = String::new();
    s.read_to_string(&mut text).unwrap();
    let json = &text[text.find("\r\n\r\n").unwrap()..];
    let start = json.find('{').unwrap();
    let mut all = serde_json::Deserializer::from_str(&json[start..]).into_iter();
    let answer: serde_json::Value = all.next().unwrap().unwrap();
    answer["result"].clone()
}

/// The picture of the map that an agent would get.
fn png_of(h: &mut Harness<'static, App>) -> Vec<u8> {
    h.state_mut().map.picture().unwrap().draw().unwrap()
}

/// The text of a tool's answer, and whether it is an error.
pub(super) fn said(result: &serde_json::Value) -> (String, bool) {
    let text = result["content"][0]["text"].as_str().unwrap().to_owned();
    (text, result["isError"] == true)
}

/// Calls a tool while the window keeps drawing, as it does for a user.
fn call(h: &mut Harness<'static, App>, name: &str, arguments: &str) -> serde_json::Value {
    call_while(h, name, arguments, |_| ())
}

/// Calls a tool while `meanwhile` happens in the window.
pub(super) fn call_while(
    h: &mut Harness<'static, App>,
    name: &str,
    arguments: &str,
    mut meanwhile: impl FnMut(&mut Harness<'static, App>),
) -> serde_json::Value {
    let server = h.state().agent.server.as_ref().unwrap();
    let (url, token) = (server.url(), server.token().to_owned());
    let (name, arguments) = (name.to_owned(), arguments.to_owned());
    let client = std::thread::spawn(move || agent_call(&url, &token, &name, &arguments));
    let start = Instant::now();
    while !client.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(120), "no answer");
        std::thread::sleep(Duration::from_millis(10));
        h.step();
        meanwhile(h);
    }
    client.join().unwrap()
}

#[test]
fn agent_access_is_off_until_it_is_switched_on() {
    let _window = one_window();
    let mut h = harness(App::new(Settings::default()));
    h.run_steps(2);
    assert!(h.state().agent.server.is_none());
    press(&mut h, "Agent access: off");
    press(&mut h, "Allow an agent to use this window");
    assert!(h.state().agent.server.is_some());
    #[cfg(windows)]
    h.get_by_label("Copy MCP entry");
    assert!(h.query_by_label("Copy token").is_none());
    h.get_by_label("HTTP address and token");
    let (text, error) = said(&call(&mut h, "project_state", "{}"));
    assert!(error && text.contains("no project"), "{text}");
    picture(&mut h, "agent");
    press(&mut h, "Allow an agent to use this window");
    assert!(h.state().agent.server.is_none());
}

#[test]
#[ignore = "needs RAS_GUI_TEST_REFUSED_PRJ and FAST_UNSTEADY_EXE"]
fn an_agent_runs_a_plan_only_with_approval() {
    let _window = one_window();
    let prj = std::env::var_os("RAS_GUI_TEST_REFUSED_PRJ").expect("RAS_GUI_TEST_REFUSED_PRJ");
    let mut app = App::new(engine_settings());
    open(&mut app, Path::new(&prj));
    let plans = &app.project.as_ref().unwrap().plans;
    let plan = plans.iter().find(|p| p.native_results.is_some()).unwrap();
    let plan = plan.number.clone();
    app.set_agent_access(true, &egui::Context::default())
        .unwrap();
    let mut h = harness(app);
    let select = format!(r#"{{"plan":"{plan}"}}"#);
    let (text, error) = said(&call(&mut h, "select_plan", &select));
    assert!(!error && text.contains(&plan), "{text}");
    wait(&mut h, "assessment", checked);
    let runs = h.state().runs.len();
    let (state, _) = said(&call(&mut h, "project_state", "{}"));
    let state: serde_json::Value = serde_json::from_str(&state).unwrap();
    println!("{state:#}");
    assert_eq!(state["checking"], false);
    let needs = &state["solvers"][0]["needs"];
    assert_eq!(needs, &serde_json::json!(["plan.breach"]));
    let refuses = state["solvers"][0]["refuses"].as_array().unwrap();
    assert_eq!(refuses.len(), 1, "{refuses:?}");
    // The whole-GPU solver has no route for this plan, so it must not ask for a permission.
    let vram = state["solvers"].as_array().unwrap().last().unwrap();
    assert!(vram["needs"].is_null(), "{vram}");
    assert!(vram.to_string().contains("not qualified on"), "{vram}");

    let (text, error) = said(&call(&mut h, "start_run", "{}"));
    assert!(error && text.contains("allow_unqualified"), "{text}");
    let ask = format!(r#"{{"plan":"{plan}","solver":"faer","allow_unqualified":["plan.breach"]}}"#);
    let (text, error) = said(&call(&mut h, "start_run", &ask));
    assert!(!error && text.contains("awaiting_approval"), "{text}");
    let supported = |a: &App| {
        let ask = a.agent.ask.as_ref().unwrap();
        a.answer(&ask.key, ask.solver).is_some()
    };
    wait(&mut h, "check", supported);
    assert!(h.state().running.is_empty(), "it ran without approval");
    picture(&mut h, "approval");
    press(&mut h, "Decline");
    let (text, _) = said(&call(&mut h, "run_status", "{}"));
    assert!(text.contains("declined"), "{text}");
    assert_eq!(h.state().runs.len(), runs);

    call(&mut h, "start_run", &ask);
    wait(&mut h, "check", supported);
    press(&mut h, "Allow this run");
    assert!(!h.state().running.is_empty(), "approval did not start it");
    let (text, _) = said(&call(&mut h, "run_status", "{}"));
    assert!(text.contains(r#""state":"running""#), "{text}");
    // The solve itself is tested elsewhere.
    h.state().running[0].run.cancel();
    wait(&mut h, "cancel", |a| a.running.is_empty());
    let (text, _) = said(&call(&mut h, "run_status", "{}"));
    assert!(text.contains(r#""status":"cancelled""#), "{text}");

    let map = call(&mut h, "view_map", "{}");
    let (text, error) = said(&map);
    assert!(!error, "{text}");
    let image = &map["content"][1];
    assert_eq!(image["mimeType"], "image/png");
    let size = image["data"].as_str().unwrap().len();
    println!("map: {text}, {size} characters");
    assert!(size > 20_000, "the picture is empty");
    if let Some(dir) = std::env::var_os("RAS_GUI_TEST_PICTURES") {
        let png = png_of(&mut h);
        std::fs::write(PathBuf::from(dir).join("agent-map.png"), png).unwrap();
    }
}

#[test]
#[ignore = "needs RAS_GUI_TEST_REFUSED_PRJ and FAST_UNSTEADY_EXE"]
fn a_refused_plan_runs_only_with_a_permission_and_can_be_inspected() {
    let _window = one_window();
    let prj = PathBuf::from(
        std::env::var_os("RAS_GUI_TEST_REFUSED_PRJ").expect("RAS_GUI_TEST_REFUSED_PRJ"),
    );
    let mut app = App::new(engine_settings());
    let ctx = egui::Context::default();
    open(&mut app, &prj);
    let plans = &app.project.as_ref().unwrap().plans;
    app.selected = plans
        .iter()
        .position(|p| p.native_results.is_some())
        .unwrap();
    app.check_selected(&ctx);
    let source = app.map_source();
    app.map_selected(&ctx);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    picture(&mut h, "refused");
    h.set_size(egui::vec2(900.0, 560.0));
    h.run_steps(5);
    picture(&mut h, "minimum");
    for open in [Some(Tab::Runs), None] {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num2);
        h.run_steps(3);
        assert_eq!(
            h.state().below,
            open,
            "the shortcut opens and closes a panel"
        );
    }
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num1);
    h.run_steps(3);
    assert!(!h.state().plan_panel);
    for key in [egui::Key::Num1, egui::Key::Num2] {
        h.key_press_modifiers(egui::Modifiers::COMMAND, key);
        h.run_steps(3);
    }
    assert!(h.state().plan_panel && h.state().below == Some(Tab::Runs));
    h.state_mut().settings.dark = true;
    h.run_steps(5);
    picture(&mut h, "dark");
    h.set_size(SIZE.into());
    h.run_steps(5);
    let able = h.state().able();
    assert!(
        able.contains(&Solver::Mkl) && able.contains(&Solver::Faer),
        "{able:?}"
    );
    press(&mut h, "Run again, Compute");
    wait(&mut h, "question", |a| a.before.is_some());
    wait(&mut h, "answer", |a| !looking(a));
    picture(&mut h, "before");
    h.get_by_label_contains("results may differ from HEC-RAS");
    press(&mut h, "Cancel");
    assert!(
        !h.state().busy() && h.state().before.is_none(),
        "a refused plan was started"
    );
    wait_for_map(&mut h);
    assert_eq!(h.state().map.shown, source, "a refused plan is still drawn");
    picture(&mut h, "refused-map");
}

#[test]
fn switching_projects_discards_the_previous_map_override_and_ticks() {
    let mut app = App::new(Settings::default());
    app.crs = "EPSG:2965".into();
    app.ticked.insert("p09".into());
    app.make.failed.insert("p01".into(), "no files".into());
    let path = Path::new("other.prj");
    let project = Project {
        path: path.into(),
        title: "Other".into(),
        units: "SI",
        plans: vec![],
        notes: vec![],
        hec_ras_runs: vec![],
    };
    app.opened(path, Ok((project, vec![], None)), &egui::Context::default());
    assert!(app.crs.is_empty());
    assert!(app.ticked.is_empty());
    assert!(app.make.failed.is_empty());
}

#[test]
fn projects_sharing_a_folder_do_not_share_plan_results() {
    let mut app = App::new(Settings::default());
    let path = Path::new("model.a.prj");
    let project = Project {
        path: path.into(),
        title: "A".into(),
        units: "SI",
        plans: vec![],
        notes: vec![],
        hec_ras_runs: vec![],
    };
    let record = |input: &str| {
        serde_json::from_value(serde_json::json!({
            "schema": "test", "plan": "p01", "input": input, "engine": "engine",
            "status": "written", "arguments": [], "started_unix": 1,
            "wall_seconds": 1.0, "report": {}
        }))
        .unwrap()
    };
    let runs = vec![
        record("old/model.b.p01.hdf"),
        record("old/model.a.p01.tmp.hdf"),
        record("old/model.a.p01.hdf"),
    ];
    app.opened(path, Ok((project, runs, None)), &egui::Context::default());
    assert_eq!(app.runs.len(), 2);
    assert!(
        app.runs
            .iter()
            .all(|r| r.input.to_string_lossy().contains("model.a."))
    );
}

/// Needs a project with a terrain and classification layers in RAS Mapper: RAS_GUI_TEST_LAYERS_PRJ,
/// and a plan of it: RAS_GUI_TEST_LAYERS_PLAN.
#[test]
#[ignore = "needs a HEC-RAS project with RAS Mapper layers"]
fn ras_mapper_layers_turn_on_and_off() {
    let _window = one_window();
    let var = |name: &str| std::env::var_os(name).expect(name);
    let mut app = App::new(engine_settings());
    open(&mut app, Path::new(&var("RAS_GUI_TEST_LAYERS_PRJ")));
    let plan = var("RAS_GUI_TEST_LAYERS_PLAN");
    let plans = &app.project.as_ref().unwrap().plans;
    app.selected = plans
        .iter()
        .position(|p| plan == p.number.as_str())
        .unwrap();
    app.map_selected(&egui::Context::default());
    let mut h = harness(app);
    wait_for_map(&mut h);
    let terrains = |h: &Harness<'static, App>| -> Vec<bool> {
        let rows = h.state().map.rows.iter();
        let terrains = rows.filter(|r| r.key.starts_with("Terrains|") && !r.dead);
        terrains.map(|r| r.on).collect()
    };
    let shown = terrains(&h).into_iter().filter(|on| *on).count();
    assert_eq!(shown, terrains(&h).len().min(1), "one terrain at first");
    wait(&mut h, "terrain", |a| !a.map.busy());
    settle(&mut h);
    picture(&mut h, "geometry");
    let ctx = h.ctx.clone();
    for i in 0..h.state().map.rows.len() {
        if h.state().map.rows[i].level == 1 && h.state().map.rows[i].legend.is_some() {
            h.state_mut().map.turn(i, false);
        }
    }
    // A terrain the user turned off stays off.
    h.state_mut().map_selected(&ctx);
    wait_for_map(&mut h);
    assert!(!terrains(&h).contains(&true));
    let extent = h.state().map.extent();
    let rasters = |h: &Harness<'static, App>| -> Vec<usize> {
        let rows = h.state().map.rows.iter().enumerate();
        let raster = |r: &tree::Row| matches!(r.what, Some(What::Terrain(..) | What::Classes(_)));
        let rows = rows.filter(|(_, r)| raster(r) && !r.dead);
        rows.map(|(i, _)| i).collect()
    };
    let rasters = rasters(&h);
    for i in 0..h.state().map.rows.len() {
        let row = &h.state().map.rows[i];
        if !row.on || !row.draws() {
            continue;
        }
        let name = row.name.clone();
        let drawn = png_of(&mut h);
        h.state_mut().map.turn(i, false);
        let without = png_of(&mut h);
        if drawn == without {
            println!("{name}: hidden under other layers");
        }
        h.state_mut().map.turn(i, true);
    }
    for &i in &rasters {
        let name = h.state().map.rows[i].name.clone();
        let start = Instant::now();
        h.state_mut().map.turn(i, true);
        println!("{name}: turned on in {:?}", start.elapsed());
        wait(&mut h, "raster", |a| !a.map.busy());
        let row = &h.state().map.rows[i];
        println!("  ready in {:?}, notes {:?}", start.elapsed(), row.notes);
        assert_eq!(row.problem, None, "{name} was not drawn");
        assert!(row.on);
        if let Some(legend::Legend::Classes(classes)) = &row.legend {
            assert!(!classes.is_empty(), "{name}");
            let unknown = classes.iter().filter(|c| c.1.contains("not in the layer"));
            assert_eq!(unknown.count(), 0, "{name}: {classes:?}");
        }
        settle(&mut h);
        picture(&mut h, &format!("raster-{i}"));
        let drawn = png_of(&mut h);
        h.state_mut().map.turn(i, false);
        let without = png_of(&mut h);
        assert_ne!(drawn, without, "{name} changed nothing on the map");
    }
    assert_ne!(extent, [0.0; 4]);
    // What was on stays on when the plan is shown again.
    let last = *rasters.last().unwrap();
    h.state_mut().map.turn(last, true);
    let last = h.state().map.rows[last].key.clone();
    h.state_mut().map_selected(&ctx);
    wait_for_map(&mut h);
    let mut rows = h.state().map.rows.iter();
    assert!(rows.any(|r| r.key == last && r.on));
    h.set_size(egui::vec2(900.0, 560.0));
    settle(&mut h);
    picture(&mut h, "small");
}

pub(super) fn settle(h: &mut Harness<'static, App>) {
    let start = Instant::now();
    let mut still = 0;
    while still < 5 {
        assert!(start.elapsed() < Duration::from_secs(60), "still drawing");
        std::thread::sleep(Duration::from_millis(10));
        h.step();
        still = if h.state().map.drawing() {
            0
        } else {
            still + 1
        };
    }
}

#[test]
fn the_terrain_of_the_geometry_is_shown_first() {
    let dir = std::env::temp_dir().join(format!("ras-gui-terrain-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("Terrain")).unwrap();
    let terrain = |name: &str, on| {
        let path = dir.join("Terrain").join(format!("{name}.hdf"));
        // The one named D is not there.
        if name != "D" {
            std::fs::write(&path, "").unwrap();
        }
        Item {
            name: name.into(),
            on,
            open: false,
            path,
            what: What::Terrain(Vec::new(), None),
        }
    };
    let first = |source: &str, second_on: bool| {
        let mut map = map::Map::default();
        let data = Layers {
            sources: vec![source.into()],
            ..Layers::default()
        };
        let mut mapper = Mapper::default();
        mapper.group("Terrains").items = vec![
            terrain("D", true),
            terrain("A", false),
            terrain("B", second_on),
            terrain("C", true),
        ];
        let file = Path::new("a.hdf");
        let made = map::make(file, Some(data), mapper, wish("EPSG:2965", "ft")).unwrap();
        map.show(file.into(), made).unwrap();
        let on = map.rows.iter().filter(|r| r.on && r.what.is_some());
        let on: Vec<_> = on.map(|r| (r.name.clone(), r.notes.len())).collect();
        assert_eq!(on.len(), 1, "{on:?}");
        on.into_iter().next().unwrap()
    };
    assert_eq!(first(r".\Terrain\a.hdf", true), ("A".into(), 0));
    // Without one of its own, the first that RAS Mapper shows, and a note that says so.
    assert_eq!(first("gone.hdf", true), ("B".into(), 1));
    assert_eq!(first("gone.hdf", false), ("C".into(), 1));
    remove(&dir);
}

#[test]
fn the_window_closes_after_a_map_was_shown() {
    let _window = one_window();
    let mut h = harness(App::new(Settings::default()));
    let data = Layers {
        layers: vec![line_layer("a", &[[0.0, 0.0], [9.0, 9.0]])],
        ..Layers::default()
    };
    let map = &mut h.state_mut().map;
    show(map, data, "", "ft").unwrap();
    h.run_steps(2);
    assert!(closes(&mut h), "the close button did nothing");
}

/// Presses the window's close button. False when the window stays open.
pub(super) fn closes(h: &mut Harness<'static, App>) -> bool {
    let root = h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT);
    root.unwrap().events.push(egui::ViewportEvent::Close);
    h.step();
    !h.output().viewport_output[&egui::ViewportId::ROOT]
        .commands
        .contains(&egui::ViewportCommand::CancelClose)
}

#[test]
fn closing_while_plans_run_asks_and_then_stops_them() {
    let _window = one_window();
    let (prj, engine) = small_project("close");
    let dir = prj.parent().unwrap().to_owned();
    for n in ["01", "02", "03"] {
        does(&dir, n, "hang");
    }
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    app.at_once = 2;
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    press(&mut h, "All");
    press(&mut h, "Tick Never computed");
    press(&mut h, "Run 3 ticked plans");
    wait(&mut h, "start", |a| a.before.is_none());
    assert!(!closes(&mut h), "closed without asking");
    h.run_steps(2);
    press(&mut h, "Keep running");
    assert_eq!((h.state().running.len(), h.state().queue.len()), (2, 1));
    assert!(!closes(&mut h), "closed without asking the second time");
    h.run_steps(2);
    press(&mut h, "Stop them and close");
    assert!(!h.state().busy(), "a plan still runs or waits");
    assert!(closes(&mut h), "the window stayed open");
    drop(h);
    remove(&dir);
}

#[test]
fn the_question_before_closing_goes_when_the_work_has_ended() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("ended-meanwhile");
    let mut h = harness(app);
    let (project, answer) = channel();
    h.state_mut().make.refresh = Some(Job::Working(answer));
    assert!(!closes(&mut h) && h.state().confirm_close);
    h.run_steps(2);
    h.get_by_label("Keep running");
    project.send(Err("In use".into())).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label("Keep running").is_none());
    assert!(!h.state().closing);
    drop(h);
    remove(&dir);
}

#[test]
fn a_search_that_breaks_down_does_not_say_that_hec_ras_is_missing() {
    let _window = one_window();
    let mut app = App::new(Settings::default());
    app.engine_files = true;
    app.make.tools = Some(Job::Working(channel().1));
    let mut h = harness(app);
    h.run_steps(3);
    // The button for it is right there, and has another name than the one in the plans' panel.
    h.get_by_label("The search for HEC-RAS and Python stopped unexpectedly.");
    h.get_by_label("Look again");
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    for task in [native::Task::Prepare, native::Task::Compute] {
        let why = app.tools(&ctx).unwrap().problem(task).unwrap();
        assert!(
            why.ends_with("stopped unexpectedly. Press F5 to search again"),
            "{why}"
        );
    }
    // Reload searches again.
    app.make.look_again_if_missing();
    assert!(app.make.tools.is_none());
}

#[test]
fn a_background_check_that_dies_is_a_failure_the_user_can_try_again() {
    let mut app = App::new(Settings::default());
    let ctx = egui::Context::default();
    let (woke, wakes) = channel();
    ctx.set_request_repaint_callback(move |_| {
        let _ = woke.send(());
    });
    app.about = Some(Job::start(&ctx, || -> Result<Description, String> {
        panic!("the stand-in dies")
    }));
    // As in the window, which looks once when it is woken.
    wakes.recv_timeout(Duration::from_secs(20)).unwrap();
    app.poll(&ctx);
    let answer = app.about.as_ref().and_then(Job::ready);
    assert!(
        // Without a full stop: the window puts one after every reason.
        matches!(answer, Some(Err(e)) if e.ends_with("stopped unexpectedly")),
        "a dead check stays working for ever: {answer:?}"
    );
    // Trying again is possible: a new answer is taken as usual.
    app.about = Some(Job::Ready(Ok(Description::default())));
    app.poll(&ctx);
    assert!(app.description().is_some());
}

#[test]
fn stopping_to_close_draws_stopping_and_then_closes_without_a_child() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("close-stop");
    let mut h = harness(app);
    let ctx = egui::Context::default();
    h.state_mut().select(5, &ctx);
    h.run_steps(3);
    super::early_tests::looked(&mut h);
    press(&mut h, "Run, Pre-compute");
    wait(&mut h, "HEC-RAS on plan 06", |a| {
        a.make.stage("p06") == Some(true) && copies()
    });
    assert!(!closes(&mut h), "closed without asking");
    h.run_steps(2);
    let stop = h.get_all_by_label("Stop them and close").next().unwrap();
    stop.click();
    h.step();
    // That frame did not wait for HEC-RAS. Its copy is cleared away while the window goes on drawing.
    assert_eq!(h.state().stopping.len(), 1);
    let closed = |h: &Harness<'static, App>| {
        let window = &h.output().viewport_output[&egui::ViewportId::ROOT];
        window.commands.contains(&egui::ViewportCommand::Close)
    };
    assert!(!closed(&h), "it closed and left HEC-RAS behind");
    let (start, mut frames, mut said) = (Instant::now(), 0, false);
    while !closed(&h) {
        assert!(start.elapsed() < Duration::from_secs(60), "it stays open");
        if !said && h.query_by_label("Stopping…").is_some() {
            said = true;
            picture(&mut h, "stopping");
        }
        h.step();
        frames += 1;
    }
    // The first frame of a box only measures it, so the word may first stand in the last one.
    said |= h.query_by_label("Stopping…").is_some();
    // When all has ended by the next frame, there is nothing to say.
    assert!(
        said || frames == 1,
        "nothing said what the window waits for"
    );
    assert!(
        !copies(),
        "the temporary copy of the project is still there"
    );
    assert!(
        !h.state().busy() && !h.state().make.working(),
        "work is still shown as going after the window closed"
    );
    drop(h);
    remove(&dir);
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn drop_on_window(h: &mut Harness<'static, App>, path: &Path) {
    let file = std::sync::Arc::new(Dropped(path.into()));
    h.input_mut().dropped_files.push(file);
    h.step();
    wait(h, "search", |a| {
        a.offer.as_ref().is_none_or(|j| j.ready().is_some())
    });
}

#[test]
fn a_dropped_folder_or_project_file_is_opened_after_asking() {
    let _window = one_window();
    let (prj, engine) = small_project("drop");
    let dir = prj.parent().unwrap().to_owned();
    std::fs::write(dir.join("Texas.prj"), "PROJCS[\"NAD_1983\"]").unwrap();
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    let mut h = harness(app);
    h.input_mut()
        .hovered_files
        .push(egui::HoveredFile::default());
    h.run_steps(2);
    picture(&mut h, "drop-hint");
    h.input_mut().hovered_files.clear();

    drop_on_window(&mut h, &dir);
    h.get_by_label("Open this HEC-RAS project?");
    let place = Path::new(dir.file_name().unwrap()).join("M.prj");
    h.get_by_label(&place.display().to_string());
    picture(&mut h, "drop-folder");
    press(&mut h, "Cancel");
    assert!(h.state().offer.is_none() && h.state().opening.is_none());
    assert!(h.state().project.is_none());

    drop_on_window(&mut h, &dir.join("Texas.prj"));
    assert!(h.state().offer.is_none());
    let error = h.state().error().unwrap();
    assert!(error.contains("Map projection files"), "{error}");

    drop_on_window(&mut h, &prj);
    press(&mut h, "Open");
    wait(&mut h, "opening", |a| a.opening.is_none());
    assert_eq!(h.state().project.as_ref().unwrap().path, prj);

    // A search that still runs does not take the keys.
    let (_search, unfinished) = channel();
    h.state_mut().offer = Some(Job::Working(unfinished));
    let shown = h.state().layer_panel;
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num4);
    h.run_steps(2);
    assert_ne!(h.state().layer_panel, shown);
    h.state_mut().offer = None;

    // With a project open, a folder of two projects asks which.
    let other = dir.join("Other.prj");
    std::fs::write(&other, "Proj Title=Other\nEnglish Units\n").unwrap();
    drop_on_window(&mut h, &dir);
    picture(&mut h, "drop-two");
    press(&mut h, "Other");
    wait(&mut h, "opening", |a| a.opening.is_none());
    assert_eq!(h.state().project.as_ref().unwrap().path, other);
    drop(h);
    remove(&dir);
}

#[test]
fn a_dropped_project_waits_for_the_plans_that_run() {
    let _window = one_window();
    let (prj, engine) = small_project("drop-busy");
    let dir = prj.parent().unwrap().to_owned();
    does(&dir, "02", "hang");
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    press(&mut h, "Run 1 ticked plan");
    // The question waits behind the look that comes before a run.
    wait(&mut h, "the run", |a| !a.running.is_empty());
    drop_on_window(&mut h, &prj);
    press(&mut h, "Open");
    assert!(h.state().opening.is_none() && h.state().busy());
    press(&mut h, "Cancel");
    press(&mut h, "Stop");
    wait(&mut h, "stop", |a| !a.busy());
    drop(h);
    remove(&dir);
}

#[test]
fn solvers_that_cannot_apply_are_off_and_missing_inputs_are_listed() {
    let _window = one_window();
    let (prj, engine) = small_project("fit");
    let dir = prj.parent().unwrap().to_owned();
    std::fs::write(
        dir.join("M.u01"),
        "Flow Title=Storm\nBoundary Location=R,A,1, , , , , \nFlow Hydrograph= 0 \n\
         DSS File=in\\rain.dss\nDSS Path=//A/FLOW//1HOUR/R/\nUse DSS=True\n",
    )
    .unwrap();
    // Only the second geometry has a 2D flow area.
    std::fs::write(
        dir.join("M.g02"),
        "Geom Title=After\nStorage Area Is2D=-1\n",
    )
    .unwrap();
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let why = |h: &Harness<'static, App>, s, numbers: &[&str]| {
        let app = h.state();
        let plans = &app.project.as_ref().unwrap().plans;
        let plans = plans
            .iter()
            .filter(|p| numbers.contains(&p.number.as_str()));
        app.unfit(s, plans)
    };
    assert_eq!(why(&h, Solver::Faer, &["p01", "p03"]), None);
    assert!(why(&h, Solver::Mkl, &["p03"]).unwrap().contains("build"));
    assert_eq!(why(&h, Solver::Amg, &["p03"]), None);
    assert!(why(&h, Solver::Amg, &["p01"]).unwrap().contains("2D"));
    // For one of these it is of use. Before they run, it is asked what runs the other.
    assert_eq!(why(&h, Solver::Amg, &["p01", "p03"]), None);
    assert!(
        why(&h, Solver::GpuAmg, &["p03"])
            .unwrap()
            .contains("no plugin")
    );
    // The selected plan is 1D, so only the general solver is offered for it.
    assert_eq!(h.state().able(), [Solver::Faer]);
    assert_eq!(h.state().solver, Solver::Faer);
    h.get_by_label("Missing from this project");
    h.get_by_label("in\\rain.dss");
    press(&mut h, "Solvers");
    h.run_steps(20);
    picture(&mut h, "fit");

    // A 2D solver chosen for a 2D plan is not kept for a 1D one.
    let ctx = egui::Context::default();
    h.state_mut().select(2, &ctx);
    chosen(&mut h, Chosen::Solver(Solver::Amg));
    h.run_steps(2);
    for (plan, solver) in [(0, Solver::Faer), (2, Solver::Amg), (0, Solver::Faer)] {
        h.state_mut().select(plan, &ctx);
        h.run_steps(2);
        assert_eq!(h.state().solver, solver);
    }
    // The version to solve as follows the plan until one is picked.
    let release = |h: &Harness<'static, App>| h.state().key().unwrap().version.unwrap().release();
    assert_eq!(release(&h), "6.6");
    h.state_mut().version = Some(Version::V70);
    assert_eq!(release(&h), "7.0.2");
    h.state_mut().check_selected(&ctx);
    wait(&mut h, "assessment as 7.0.2", checked);
    h.get_by_label_contains("•  HEC-RAS 6.4.1");
    drop(h);
    remove(&dir);
}

#[test]
fn a_plan_the_6_6_rules_do_not_cover_is_solved_as_7_0_2() {
    let _window = one_window();
    let (prj, engine) = small_project("version");
    let dir = prj.parent().unwrap().to_owned();
    std::fs::write(
        dir.join("M.g02"),
        "Geom Title=After\nType RM Length L Ch R = 1 ,100 ,1,1,1\nStorage Area Is2D=-1\n",
    )
    .unwrap();
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let ctx = egui::Context::default();
    h.state_mut().version = Some(Version::V66);
    h.state_mut().select(2, &ctx);
    let app = h.state();
    let plans = &app.project.as_ref().unwrap().plans;
    assert!(app.not_as(Version::V66, plans).is_some());
    assert_eq!(app.not_as(Version::V70, plans), None);
    assert_eq!(app.not_as(Version::V66, &plans[..2]), None);
    // It cannot stay at 6.6 for this plan.
    assert_eq!(app.version, None);
    assert_eq!(app.key().unwrap().version, Some(Version::V70));

    // A run keeps the version that was looked at when another is chosen since.
    let mut key = app.key_of(&plans[0]).unwrap();
    assert_eq!(key.version, Some(Version::V66));
    key.version = Some(Version::V70);
    let run = app.request(0, Solver::Faer, 1, false, &key, None).unwrap();
    assert_eq!(run.choice.version, Some(Version::V70));

    // An engine without the nearest rules uses those it has, but not for a plan they do not cover.
    let only = |h: &mut Harness<'static, App>, versions: &[Version]| {
        let Some(Job::Ready(Ok(d))) = &mut h.state_mut().about else {
            panic!("no description")
        };
        d.versions = versions.to_vec();
        let app = h.state();
        let plans = &app.project.as_ref().unwrap().plans;
        [0, 2].map(|i| app.version_for(&plans[i]))
    };
    let v70 = Some(Version::V70);
    assert_eq!(only(&mut h, &[Version::V70]), [v70, v70]);
    h.state_mut().select(0, &ctx);
    h.run_steps(3);
    assert!(h.query_by_label("as 6.6").is_none());
    assert_eq!(only(&mut h, &[Version::V66]), [Some(Version::V66), None]);
    assert_eq!(only(&mut h, &[]), [None, None]);
    drop(h);
    remove(&dir);
}

/// Writes a plan's prepared HDF, with what the stand-in engine does with it.
pub(super) fn does(dir: &Path, plan: &str, what: &str) {
    let hdf = dir.join(format!("M.p{plan}.tmp.hdf"));
    std::fs::write(hdf, prepared::hdf(plan, what)).unwrap();
}

/// A project of three plans, two of one geometry, for the stand-in engine of the core tests.
pub(super) fn small_project(name: &str) -> (PathBuf, Engine) {
    let exe = std::env::current_exe().unwrap();
    let target = exe.parent().unwrap().parent().unwrap();
    let fake = format!("fake_engine{}", std::env::consts::EXE_SUFFIX);
    let engine = Engine::new(target.join("examples").join(fake));
    assert!(
        engine.exe.is_file(),
        "run the whole workspace's tests: they build the engine"
    );
    let dir = std::env::temp_dir().join(format!("ras-gui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write(
        "M.prj",
        "Proj Title=Small\nCurrent Plan=p02\nEnglish Units\nGeom File=g01\nGeom File=g02\n\
         Unsteady File=u01\nPlan File=p01\nPlan File=p02\nPlan File=p03\nPlan File=p04\n",
    );
    write("M.g01", "Geom Title=Before\n");
    write("M.g02", "Geom Title=After\n");
    write("M.u01", "Flow Title=Storm\n");
    write("M.x01", &prepared::execution("01"));
    write("M.x02", &prepared::execution("03"));
    for (n, title, g) in [
        ("01", "Small storm", "01"),
        ("02", "Large storm", "01"),
        ("03", "Large storm after", "02"),
        ("04", "Never computed", "02"),
    ] {
        write(
            &format!("M.p{n}"),
            &format!(
                "Plan Title={title}\nProgram Version=6.41\nShort Identifier=id {n}\nGeom File=g{g}\n\
                 Flow File=u01\n"
            ),
        );
        if n != "04" {
            does(&dir, n, "ok");
            write(&format!("M.b{n}"), &prepared::boundary(n));
        }
    }
    (dir.join("M.prj"), engine)
}

#[test]
fn ticked_plans_run_together_and_each_shows_how_it_ended() {
    let _window = one_window();
    let (prj, engine) = small_project("ticked");
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    assert_eq!(app.error(), None);
    assert_eq!(app.ticked, HashSet::from(["p02".to_owned()]));
    assert!(app.at_once >= 1);
    app.at_once = 2;
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let dir = prj.parent().unwrap().to_owned();
    let runs = dir.join("fast-unsteady-runs");
    assert!(!runs.exists(), "looking at a plan left something behind");
    // The drawing of a file that is no HDF is refused, and that is not what is tested here.
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.state_mut().notices.clear();
    h.run_steps(3);
    h.get_by_label("Tick Never computed");
    press(&mut h, "All");
    assert_eq!(
        h.state().ticked.len(),
        4,
        "even a plan without input can be ticked"
    );
    press(&mut h, "Before");
    assert_eq!(
        h.state().ticked,
        HashSet::from(["p03".to_owned(), "p04".to_owned()])
    );
    press(&mut h, "Tick Small storm");
    press(&mut h, "All");
    press(&mut h, "Tick Never computed");
    picture(&mut h, "ticked");
    press(&mut h, "Run 3 ticked plans");
    wait(&mut h, "start", |a| a.before.is_none());
    assert!(h.state().running.len() <= 2);
    wait(&mut h, "runs", |a| !a.busy());
    assert_eq!(h.state().error(), None);
    assert_eq!(h.state().finished, 3);
    for n in ["p01", "p02", "p03"] {
        let run = h.state().runs.iter().find(|r| r.plan == n).unwrap();
        assert_eq!(run.status, Status::Written, "{run:?}");
        // One file is shared by p01 and p02, and it names p01.
        assert_eq!(run.prepared.is_some(), n == "p02", "{n}");
        assert!(belongs_to(h.state().project.as_ref().unwrap(), run));
    }
    h.run_steps(3);
    picture(&mut h, "ticked-done");
    // Reloading finds the same runs, and keeps what is ticked.
    press_reload(&mut h);
    wait(&mut h, "reload", |a| a.opening.is_none());
    assert_eq!((h.state().runs.len(), h.state().ticked.len()), (3, 3));
    drop(h);
    remove(&dir);
}

#[test]
fn stop_ends_what_runs_and_what_waits() {
    let _window = one_window();
    let (prj, engine) = small_project("stop");
    let dir = prj.parent().unwrap().to_owned();
    for n in ["01", "02", "03"] {
        does(&dir, n, "hang");
    }
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    app.at_once = 1;
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    press(&mut h, "All");
    press(&mut h, "Tick Never computed");
    press(&mut h, "Run 3 ticked plans");
    wait(&mut h, "start", |a| a.before.is_none());
    assert_eq!((h.state().running.len(), h.state().queue.len()), (1, 2));
    picture(&mut h, "waiting");
    press(&mut h, "Stop");
    wait(&mut h, "stop", |a| !a.busy());
    let runs = &h.state().runs;
    assert_eq!(runs.len(), 1, "a waiting plan was started");
    assert_eq!(runs[0].status, Status::Cancelled);
    drop(h);
    remove(&dir);
}

#[test]
fn a_terrain_is_known_by_its_path_when_two_share_a_name() {
    let two = [Path::new("C:/m/Old/T.hdf"), Path::new("C:/m/New/T.hdf")];
    assert_eq!(map::named(r".\new\t.hdf", &two), [1]);
    assert_eq!(map::named(r"D:\elsewhere\T.hdf", &two), [] as [usize; 0]);
    assert_eq!(map::named(r"D:\elsewhere\T.hdf", &two[..1]), [0]);
}

/// Runs every plan that has its input. Needs RAS_GUI_TEST_MANY_PRJ: a project with HEC-RAS results.
#[test]
#[ignore = "needs RAS_GUI_TEST_MANY_PRJ and FAST_UNSTEADY_EXE"]
fn every_plan_of_a_project_runs_and_is_compared() {
    let _window = one_window();
    let prj = std::env::var_os("RAS_GUI_TEST_MANY_PRJ").expect("RAS_GUI_TEST_MANY_PRJ");
    let mut app = App::new(engine_settings());
    open(&mut app, Path::new(&prj));
    app.runs.clear();
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    wait_for_map(&mut h);
    press(&mut h, "All");
    picture(&mut h, "many-ticked");
    let n = h.state().ticked.len();
    let start = Instant::now();
    press(&mut h, &format!("Run {n} ticked plans"));
    wait(&mut h, "half the runs", move |a| a.finished >= n / 2);
    picture(&mut h, "many-running");
    wait(&mut h, "runs", |a| !a.busy());
    println!("{n} plans in {:?}", start.elapsed());
    let working = |a: &App, r: &Record| {
        let out = r.output.as_deref();
        out.is_some_and(|o| matches!(a.verdict(o), plans::Verdict::Working))
    };
    wait(&mut h, "comparisons", move |a| {
        !a.runs.iter().any(|r| working(a, r))
    });
    picture(&mut h, "many-done");
    let app = h.state();
    assert_eq!((app.runs.len(), app.error()), (n, None));
    for r in &app.runs {
        let verdict = match r.output.as_deref().map(|o| app.verdict(o)) {
            Some(plans::Verdict::Matches(d, _)) => format!("matches, {:.5}", d.largest),
            Some(plans::Verdict::Differs(d, _)) => format!("differs, {:.5} at {}", d.largest, d.at),
            Some(plans::Verdict::Not(why)) => why,
            Some(plans::Verdict::Working | plans::Verdict::None) | None => "no results".into(),
        };
        println!("{} {:?} {verdict} {:?}", r.plan, r.status, r.message);
        assert_eq!(r.status, Status::Written);
    }
}

/// An app whose HEC-RAS is the stand-in, with two more plans that were never computed.
pub(super) fn with_hec_ras(name: &str) -> (App, PathBuf) {
    let mut app = App::new(Settings::default());
    let dir = before_opening(&mut app, name);
    open(&mut app, &dir.join("M.prj"));
    (app, dir)
}

fn before_opening(app: &mut App, name: &str) -> PathBuf {
    let (prj, engine) = small_project(name);
    let dir = prj.parent().unwrap().to_owned();
    let listed = std::fs::read_to_string(&prj).unwrap();
    std::fs::write(&prj, listed + "Plan File=p05\nPlan File=p06\n").unwrap();
    for n in ["05", "06"] {
        let text = std::fs::read_to_string(dir.join("M.p04")).unwrap();
        std::fs::write(dir.join(format!("M.p{n}")), text.replace("04", n)).unwrap();
    }
    app.make.tools = Some(Job::Ready(stand_in_tools(&engine)));
    app.engine = Some(engine);
    dir
}

/// A complete set so that opening the project does not start a search for missing tools.
pub(super) fn stand_in_tools(engine: &Engine) -> Tools {
    let releases = ["6.4.1", "6.6", "7.0.2"].map(|name| Release {
        name: name.into(),
        exe: PathBuf::new(),
    });
    Tools {
        releases: releases.into(),
        python: Some(engine.exe.clone()),
        ..Tools::default()
    }
}

/// The names in a folder.
fn names(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).unwrap().flatten();
    let mut names: Vec<String> = entries
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Copies of the project that HEC-RAS worked on.
fn copies() -> bool {
    let parent = std::env::temp_dir();
    let own = format!(".hec-ras-copy-of-M-{}-", std::process::id());
    names(&parent).iter().any(|n| n.starts_with(&own))
}

#[test]
fn a_plan_without_files_gets_them_from_hec_ras_and_can_be_run() {
    let _window = one_window();
    let mut app = App::new(Settings::default());
    let dir = before_opening(&mut app, "make");
    let project_files = || {
        let mut files = names(&dir);
        files.retain(|n| !n.starts_with(ras_gui_core::stage::LOOK));
        files
    };
    let before = project_files();
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    wait(&mut h, "first assessment", checked);
    let ctx = egui::Context::default();
    h.state_mut().select(3, &ctx);
    h.run_steps(3);
    h.get_by_label("Not prepared");
    picture(&mut h, "not prepared");
    press(&mut h, "Run, Pre-compute");
    wait(&mut h, "files", |a| {
        !a.make.working() && matches!(a.plan().unwrap().input, Input::Ready { .. })
    });
    wait(&mut h, "selected and ticked plans", |a| {
        checked(a) && a.looks.values().all(|look| look.job.ready().is_some())
    });
    // A cancelled look can still be clearing up, even after it left the list.
    soon(|| {
        match names(&dir)
            .iter()
            .find(|n| n.starts_with(ras_gui_core::stage::LOOK))
        {
            Some(dir) => Err(std::io::Error::other(format!("look left {dir}"))),
            None => Ok(()),
        }
    });
    let mut after = project_files();
    after.retain(|n| n != "fast-unsteady-runs");
    assert_eq!(after, before);
    let app = h.state();
    assert_eq!(app.plan().unwrap().number, "p04");
    assert!(!app.ticked.contains("p04"));
    let Input::Ready { path, .. } = &app.plan().unwrap().input else {
        unreachable!()
    };
    assert!(path.starts_with(dir.join("fast-unsteady-runs")));
    assert!(!copies());
    h.run_steps(3);
    h.get_by_label_contains("While HEC-RAS made the plan's files, it showed this");
    h.get_by_label_contains("RAS: Warning in p04");
    let below = |h: &Harness<'static, App>, button: &str, text: &str| {
        let button = h.get_by_label(button).rect();
        let text = h.get_by_label_contains(text).rect();
        assert!(text.top() >= button.bottom(), "{text} at {button}");
    };
    below(&h, "Run, Compute", "While HEC-RAS made the plan's files");
    press(&mut h, "Run, Compute");
    wait(&mut h, "start", |a| a.before.is_none());
    wait(&mut h, "run", |a| !a.busy());
    assert_eq!(h.state().runs[0].status, Status::Written);

    // Computed in HEC-RAS, it has results to compare with.
    assert!(h.state().plan().unwrap().native_results.is_none());
    let text = std::fs::read_to_string(dir.join("M.p04")).unwrap();
    std::fs::write(dir.join("M.p04"), text + "DSS File=..\\Out.dss\n").unwrap();
    h.state_mut().hec_ras = true;
    h.run_steps(2);
    press(&mut h, "Run again, Compute");
    h.run_steps(2);
    h.get_by_label("HEC-RAS is working");
    wait(&mut h, "HEC-RAS", |a| {
        !a.make.working() && a.plan().unwrap().native_results.is_some()
    });
    h.run_steps(5);
    h.get_by_label_contains("HEC-RAS also wrote M.p04.02JAN2000 0000.rst and Out.dss.");
    h.get_by_label_contains("RAS: Warning in p04");
    below(&h, "Run again, Compute", "HEC-RAS also wrote M.p04");
    below(&h, "Run again, Compute", "While HEC-RAS computed the plan");
    assert!(!dir.with_file_name("Out.dss").exists());
    picture(&mut h, "made");

    // Something else held a file that HEC-RAS wrote.
    let results = h.state().plan().unwrap().native_results.clone().unwrap();
    std::fs::write(results.with_file_name("not kept.txt"), "Two.dss (in use)\n").unwrap();
    h.state_mut().make.more = true;
    wait(&mut h, "news", |a| a.plan().unwrap().not_kept.is_some());
    h.run_steps(3);
    h.get_by_label_contains("could not be kept");
    h.get_by_label_contains("Two.dss (in use)");
    picture(&mut h, "not kept");

    // New files the window could not take in are not passed over.
    h.state_mut().make.refresh = Some(Job::Ready(Err("in use".into())));
    h.run_steps(3);
    let error = h.state().error().unwrap();
    assert!(
        error.contains("in use") && error.contains("Press F5"),
        "{error}"
    );
    assert!(!h.state().make.working());
    drop(h);
    remove(&dir);
}

#[test]
fn hec_ras_that_fails_says_why_and_can_be_stopped() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("make-fail");
    let mut h = harness(app);
    let ctx = egui::Context::default();
    h.state_mut().select(4, &ctx);
    h.run_steps(3);
    super::early_tests::looked(&mut h);
    prepare_ticked(&mut h, &["p04", "p05", "p06"], 3);
    wait(&mut h, "failure", |a| a.make.failed.contains_key("p05"));
    let why = &h.state().make.failed["p05"];
    assert!(
        why.contains("no files") && why.contains("No boundary at A"),
        "{why}"
    );
    // The one that never ends.
    assert_eq!(h.state().make.stage("p06"), Some(true));
    assert!(copies());
    h.state_mut().select(5, &ctx);
    wait(&mut h, "news", |a| {
        a.make.now().unwrap().contains("nothing")
    });
    h.run_steps(3);
    let quiet = "working on p06, but nothing has moved since 14:32";
    // The plan has the shorter line.
    assert_eq!(h.query_all_by_label_contains(quiet).count(), 2);
    let whole = h.query_all_by_label_contains("If you stop it, your project stays as it is.");
    assert_eq!(whole.count(), 1, "said once in full");
    // A message can have several sentences, and all of them are HEC-RAS's.
    let asks =
        "it shows a message that this program can't answer: RAS: M.p06 was changed. Save it?";
    let mut doing = ras_gui_core::native::Doing::plain("HEC-RAS 6.6 is working on p06");
    doing.plan = Some("p06".into());
    doing.stuck = Some((asks.into(), "Answer it in its window, or stop it."));
    h.state_mut().make.doing = doing;
    h.run_steps(3);
    assert_eq!(h.query_all_by_label_contains(asks).count(), 3);
    let help = format!("{asks} Answer it in its window, or stop it.");
    assert_eq!(h.query_all_by_label_contains(&help).count(), 1);
    picture(&mut h, "in HEC-RAS");
    h.get_all_by_label("Stop Pre-compute")
        .next()
        .unwrap()
        .click();
    wait(&mut h, "stop", |a| !a.make.working());
    assert!(!copies());
    let app = h.state();
    assert!(
        !app.make.failed.contains_key("p06"),
        "stopping is not a failure"
    );
    let plans = &app.project.as_ref().unwrap().plans;
    assert!(matches!(plans[3].input, Input::Ready { .. }));
    assert!(matches!(plans[5].input, Input::Missing { .. }));

    // Files can be there although something went wrong, so the project is read again even then.
    wait(&mut h, "news", |a| a.make.refresh.is_none() && !a.make.more);
    let plan = dir.join("M.p05");
    let text = std::fs::read_to_string(&plan).unwrap();
    std::fs::write(&plan, text.replace("Plan Title=", "Plan Title=Renamed ")).unwrap();
    h.state_mut().select(4, &ctx);
    h.run_steps(3);
    h.get_all_by_label("Run, Pre-compute")
        .next()
        .unwrap()
        .click();
    wait(&mut h, "news of a plan that failed", |a| {
        let plans = &a.project.as_ref().unwrap().plans;
        plans[4].title.starts_with("Renamed ")
    });
    assert!(h.state().make.failed.contains_key("p05"));
    drop(h);
    remove(&dir);
}

pub(super) fn list_that_shows(value: &str) -> By<'_> {
    By::new().role(egui::accesskit::Role::ComboBox).value(value)
}

/// Opens a list and picks an item in it.
pub(super) fn pick(h: &mut Harness<'static, App>, list: &str, item: &str) {
    h.get(list_that_shows(list)).click();
    h.run_steps(3);
    h.get_all_by_label(item).last().unwrap().click();
    h.run_steps(3);
}

#[test]
fn hec_ras_is_one_of_the_solvers_and_takes_plans_that_are_not_prepared() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("native");
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    // The engine has nothing to read for the last plans.
    let row =
        |h: &Harness<'static, App>, i: usize| h.state().project.as_ref().unwrap().plans[i].clone();
    assert!(h.state().can_tick(&row(&h, 3)));
    pick(&mut h, "Pure Rust", "HEC-RAS");
    assert!(h.state().hec_ras && h.state().can_tick(&row(&h, 3)));
    // The installed versions, with the one the plans were authored in picked beforehand.
    h.get(list_that_shows("6.4.1"));
    assert!(h.query_by_label("Threads each").is_none());
    assert_eq!(h.state().make.release, None);
    pick(&mut h, "6.4.1", "7.0.2");
    assert_eq!(h.state().make.release.as_deref(), Some("7.0.2"));
    let ctx = egui::Context::default();
    h.state_mut().select(3, &ctx);
    h.run_steps(3);
    assert_eq!(
        h.state().make.release.as_deref(),
        Some("7.0.2"),
        "it holds for the next plan"
    );
    picture(&mut h, "HEC-RAS chosen");

    h.state_mut().ticked = ["p01", "p04", "p05"].map(Into::into).into();
    h.run_steps(2);
    press(&mut h, "Run 3 ticked plans");
    wait(&mut h, "HEC-RAS", |a| !a.make.working());
    let plans = &h.state().project.as_ref().unwrap().plans;
    let done = |i: usize| plans[i].native_results.is_some();
    assert!(done(0) && done(3) && !done(4));
    assert!(h.state().make.failed.contains_key("p05"));
    h.get_by_label_contains("Failed");
    assert!(h.state().runs.is_empty(), "the engine ran too");
    picture(&mut h, "HEC-RAS done");
    // Each is in the list of runs, with the reason of the one that failed.
    press(&mut h, "Runs and results");
    h.run_steps(3);
    assert_eq!(h.query_all_by_label_contains("(HEC-RAS 7.0.2)").count(), 3);
    h.get_by_label_contains("No boundary at A");
    assert_eq!(h.get_all_by_label("Show on map").count(), 2);
    picture(&mut h, "HEC-RAS runs");
    press(&mut h, "Runs and results");
    // Computed once more, the results before are still there to compare with.
    h.state_mut().ticked = ["p04".into()].into();
    let before = h.state().project.as_ref().unwrap().plans[3]
        .native_results
        .clone();
    h.run_steps(2);
    press(&mut h, "Run 1 ticked plan");
    wait(&mut h, "HEC-RAS again", |a| !a.make.working());
    let plan = h.state().project.as_ref().unwrap().plans[3].clone();
    assert_ne!(plan.native_results, before);
    let others = h.state().references(plan.native_results.as_ref().unwrap());
    let others: Vec<_> = others.into_iter().map(|(_, file)| file).collect();
    assert_eq!(others, [before.clone().unwrap()]);
    let (of, what) = h.state().what_is(before.as_ref().unwrap()).unwrap();
    assert!(of == "p04" && what.contains("HEC-RAS 7.0.2"), "{what}");
    h.state_mut().ticked = ["p01", "p04", "p05"].map(Into::into).into();

    // A reload keeps what is ticked, also a plan that only HEC-RAS can take.
    press_reload(&mut h);
    wait(&mut h, "reload", |a| a.opening.is_none());
    assert_eq!(h.state().ticked.len(), 3);
    wait(&mut h, "assessment", checked);

    // What the map says moves the lists.
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.run_steps(2);
    let faer = format!("Pure Rust {}", Solver::Faer.hint());
    pick(&mut h, "HEC-RAS", &faer);
    assert!(!h.state().hec_ras);
    // Picking a solver of the engine under the plan does the same.
    h.state_mut().hec_ras = true;
    h.run_steps(2);
    h.get_by_label("Solvers").scroll_to_me();
    h.run_steps(5);
    press(&mut h, "Solvers");
    let radio = By::new().role(egui::accesskit::Role::RadioButton);
    let faer = radio.label("Pure Rust");
    h.get(faer.clone()).scroll_to_me();
    h.run_steps(5);
    h.get(faer).click();
    h.run_steps(2);
    assert!(!h.state().hec_ras && h.state().solver == Solver::Faer);

    // Two earlier ones side by side say that the plan is not what they computed any more.
    let second = plan.native_results.clone().unwrap();
    h.state_mut().run_in_hec_ras(&[3], &ctx);
    wait(&mut h, "HEC-RAS a third time", |a| !a.make.working());
    let text = std::fs::read_to_string(dir.join("M.p04")).unwrap();
    std::fs::write(dir.join("M.p04"), text + "Description=edited\n").unwrap();
    press_reload(&mut h);
    wait(&mut h, "reload", |a| a.opening.is_none());
    let reference = h.state().what_is(&second).unwrap().1;
    h.state_mut()
        .view_against(before.unwrap(), Some((reference.clone(), second)), &ctx);
    h.run_steps(3);
    let old = "The plan was edited after this run.";
    assert_eq!(h.query_all_by_label_contains(old).count(), 2);
    h.get_by_label_contains(&format!("{reference}: {old}"));
    picture(&mut h, "two old HEC-RAS runs");
    // Its list closes too when the choice is made with the keyboard.
    h.get(list_that_shows(&reference)).focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(egui::Popup::is_any_open(&h.ctx));
    for key in [egui::Key::ArrowDown, egui::Key::Enter] {
        h.key_press(key);
        h.run_steps(3);
    }
    assert!(!egui::Popup::is_any_open(&h.ctx), "the list stays open");
    drop(h);
    remove(&dir);
}

#[test]
fn a_run_of_hec_ras_that_was_stopped_is_in_the_list_at_once() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("stopped-run");
    let mut h = harness(app);
    h.state_mut().hec_ras = true;
    // The one that never ends.
    h.state_mut().select(5, &egui::Context::default());
    h.run_steps(3);
    press(&mut h, "Run, Compute");
    wait(&mut h, "HEC-RAS", |a| {
        a.make.now().is_some_and(|now| now.contains("nothing"))
    });
    h.run_steps(3);
    h.get_all_by_label("Stop HEC-RAS").next().unwrap().click();
    wait(&mut h, "the stopped run", |a| {
        !a.project.as_ref().unwrap().hec_ras_runs.is_empty()
    });
    let run = &h.state().project.as_ref().unwrap().hec_ras_runs[0];
    assert_eq!((run.plan.as_str(), run.why()), ("p06", Some("stopped")));
    drop(h);
    remove(&dir);
}

#[test]
fn no_plan_is_started_only_to_be_refused() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("before");
    does(&dir, "02", "breach");
    does(&dir, "03", "refuse");
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    h.state_mut().ticked = ["p01", "p02", "p03"].map(Into::into).into();
    h.run_steps(2);
    press(&mut h, "Run 3 ticked plans");
    wait(&mut h, "answers", |a| !looking(a));
    picture(&mut h, "before they run");
    assert!(h.state().running.is_empty(), "it started before the answer");
    h.get_by_label("p01: ready with the Pure Rust solver as 6.6");
    h.get_by_label("p02: needs your permission with the Pure Rust solver");
    // HEC-RAS is not started for the refused one unless that is asked for.
    h.get_by_label("p03: can't run with any solver");
    h.get_by_label("p03: left out, can't run with the Pure Rust solver");
    press(&mut h, "Run 2 plans");
    wait(&mut h, "runs", |a| a.before.is_none() && !a.busy());
    let mut ran: Vec<_> = h
        .state()
        .runs
        .iter()
        .map(|r| (r.plan.clone(), r.status))
        .collect();
    ran.sort_by(|a, b| a.0.cmp(&b.0));
    let written = |p: &str| (p.to_owned(), Status::Written);
    assert_eq!(ran, [written("p01"), written("p02")]);

    // The permission was for that run.
    press(&mut h, "Run 3 ticked plans");
    wait(&mut h, "answers", |a| !looking(a));
    h.get_by_label("p02: needs your permission with the Pure Rust solver");
    press(&mut h, "Cancel");
    assert!(h.state().before.is_none() && !h.state().busy());

    // With nothing else to run, HEC-RAS is what is offered.
    h.state_mut().ticked = ["p03".to_owned()].into();
    h.run_steps(2);
    press(&mut h, "Run 1 ticked plan");
    wait(&mut h, "answers", |a| !looking(a));
    assert!(h.state().question() == Some(super::before::With::HecRas));
    press(&mut h, "Run 1 plan");
    wait(&mut h, "HEC-RAS", |a| {
        a.before.is_none() && a.later.is_empty() && !a.make.working()
    });
    let plans = &h.state().project.as_ref().unwrap().plans;
    assert!(plans[2].native_results.is_some());
    drop(h);
    remove(&dir);
}

#[test]
fn a_plan_with_new_files_is_looked_at_again_before_it_runs() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("again");
    std::fs::write(dir.join("M.p02.tmp.hdf"), "breach").unwrap();
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    h.state_mut().ticked = ["p02".to_owned()].into();
    h.run_steps(2);
    press(&mut h, "Run 1 ticked plan");
    wait(&mut h, "answers", |a| !looking(a));
    h.get_by_label("p02: needs your permission with the Pure Rust solver");

    // HEC-RAS finishes with the plan while the question is open.
    let new = dir.join("M.p02.new.hdf");
    std::fs::write(&new, "refuse").unwrap();
    let project = Arc::make_mut(h.state_mut().project.as_mut().unwrap());
    let plan = &mut project.plans[1];
    let Input::Ready { path, .. } = &mut plan.input else {
        panic!("{:?}", plan.input)
    };
    *path = new;
    press(&mut h, "Run 1 plan");
    wait(&mut h, "answers", |a| !looking(a));
    h.get_by_label("p02: can't run with any solver");
    assert!(!h.state().busy() && h.state().runs.is_empty());

    // Opening a project drops what was asked for in the one before.
    let prj = h.state().project.as_ref().unwrap().path.clone();
    h.state_mut().open_project(&prj, &egui::Context::default());
    assert!(h.state().before.is_none());
    drop(h);
    remove(&dir);
}

#[test]
fn a_run_an_agent_waits_for_is_looked_at_again_when_the_plan_has_new_files() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("agent-again");
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let plan = h.state().selected;
    let number = h.state().plan().unwrap().number.clone();
    h.state_mut().agent.ask = Some(super::agent::Ask {
        plan: number,
        solver: Solver::Faer,
        threads: 1,
        follow_ras: false,
        key: h.state().key().unwrap(),
        shown: None,
    });
    h.run_steps(2);
    h.get_by_label("The engine can run this plan.");

    // HEC-RAS finishes with the plan while the question is open.
    let new = dir.join("M.p02.new.hdf");
    std::fs::write(&new, "refuse").unwrap();
    let project = Arc::make_mut(h.state_mut().project.as_mut().unwrap());
    let row = &mut project.plans[plan];
    let Input::Ready { path, .. } = &mut row.input else {
        panic!("{:?}", row.input)
    };
    path.clone_from(&new);
    h.run_steps(2);
    let ask = h.state().agent.ask.as_ref().unwrap();
    assert_eq!(ask.key.input, new);
    wait(&mut h, "answer", |a| {
        let ask = a.agent.ask.as_ref().unwrap();
        a.answer(&ask.key, ask.solver).is_some()
    });
    h.run_steps(2);
    h.get_by_label("The engine cannot run this plan:");
    press(&mut h, "Allow this run");
    assert!(!h.state().busy() && h.state().agent.ask.is_some());
    drop(h);
    remove(&dir);
}

#[test]
fn a_hec_ras_failure_shows_until_the_engine_runs_the_plan() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("failure-stays");
    std::fs::write(dir.join("M.p01.tmp.hdf"), "hang").unwrap();
    app.at_once = 1;
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    h.state_mut().make.failed.insert("p02".into(), "no".into());
    h.state_mut()
        .make
        .failed_step
        .insert("p02".into(), native::Task::Compute);
    h.state_mut().ticked = ["p01", "p02"].map(Into::into).into();
    h.run_steps(2);
    press(&mut h, "Run 2 ticked plans");
    wait(&mut h, "start", |a| a.before.is_none());
    assert_eq!((h.state().running.len(), h.state().queue.len()), (1, 1));
    press(&mut h, "Stop");
    wait(&mut h, "stop", |a| !a.busy());
    let shown = |h: &Harness<'static, App>| {
        h.get_by_label_contains("details of compute")
            .accesskit_node()
            .description()
            .is_some_and(|d| d.contains("Failed")) as usize
    };
    assert!(shown(&h) > 0);
    h.state_mut().ticked = ["p02".to_owned()].into();
    h.run_steps(2);
    press(&mut h, "Run 1 ticked plan");
    wait(&mut h, "start", |a| a.before.is_none());
    wait(&mut h, "run", |a| !a.busy());
    assert_eq!(h.state().runs[0].status, Status::Written);
    assert_eq!(shown(&h), 0);

    // Results of HEC-RAS are named also when the engine lacks files for the plan.
    let project = Arc::make_mut(h.state_mut().project.as_mut().unwrap());
    let plan = &mut project.plans[3];
    assert!(matches!(plan.input, Input::Missing { .. }));
    plan.native_results = Some(dir.join("M.p04.hdf"));
    h.run_steps(2);
    h.get_by_label_contains("Results, not prepared");
    drop(h);
    remove(&dir);
}

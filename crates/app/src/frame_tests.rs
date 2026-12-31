//! The frame that the window keeps: the bar at the top, the drawer below the map, the line at the
//! bottom, and About.

use super::small_window_tests::{drag_below, map_in_view, sized};
use super::tests::*;
use super::*;
use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ras_gui_core::layers::Layers;
use ras_gui_core::mapper::Mapper;

const LONG: &str = "Lower river with both tributaries, the levees, nine bridges and the gated \
                    diversion, existing conditions, second calibration";
const EXPERIMENTAL: &str = "Experimental. The fast-unsteady engine is not HEC-RAS and its results \
                            are not for regulatory use. Validate each model against HEC-RAS.";
const DRAWER: &str = "Runs and results";
const ABOUT: &str = "CLB Engineering, about this program";

/// Every sign the window draws beside words, or instead of them.
const SIGNS: &str = "✔▲✖◌◆○⏷🗖🗗🗙🌙";

/// The bar at the top after the project, from left to right.
const BAR: [&str; 8] = [
    "Plans",
    "Engine not found",
    "Agent access: off",
    "Plan",
    DRAWER,
    "Layers",
    "Tables",
    "Dark",
];

/// A project with this title.
fn titled(name: &str, title: &str) -> PathBuf {
    let (prj, _) = small_project(name);
    let text = std::fs::read_to_string(&prj).unwrap();
    let text = text.replace("Proj Title=Small", &format!("Proj Title={title}"));
    std::fs::write(&prj, text).unwrap();
    prj
}

/// The window on a project, with a model on the map that has no coordinate system.
fn window(prj: &Path, settings: Settings, size: [f32; 2]) -> Harness<'static, App> {
    let mut app = App::new(settings);
    app.engine = None;
    app.hold_maps = true;
    open(&mut app, prj);
    let mut h = sized(app, size, 1.0);
    let app = h.state_mut();
    app.map.streets = false;
    let layers = Layers {
        layers: vec![line_layer("Cross sections", &[[0.0, 0.0], [100.0, 50.0]])],
        ..Layers::default()
    };
    let file = prj.with_extension("g01.hdf");
    let made = map::make(&file, Some(layers), Mapper::default(), wish("", "ft")).unwrap();
    app.map.show(file, made).unwrap();
    app.map_job = None;
    h.run_steps(10);
    h
}

/// The tab. A group of layers has the same name.
fn show_results(h: &mut Harness<'static, App>) {
    h.get_by_role_and_label(egui::Role::Button, "Results")
        .click();
    h.run_steps(3);
}

fn end(h: Harness<'static, App>, prj: &Path) {
    drop(h);
    std::fs::remove_dir_all(prj.parent().unwrap()).unwrap();
}

/// Fails unless these are beside each other in one line and in the window.
fn in_one_line(h: &Harness<'static, App>, names: &[&str]) {
    let size = h.ctx.content_rect();
    let mut last: Option<egui::Rect> = None;
    for name in names {
        let now = h.get_by_label(name).rect();
        assert!(size.contains_rect(now), "{name} is at {now:?} in {size:?}");
        if let Some(last) = last {
            assert!(
                (now.center().y - last.center().y).abs() < 1.0 && now.left() >= last.right(),
                "{name} is at {now:?}, the one before it at {last:?}, in {size:?}"
            );
        }
        last = Some(now);
    }
}

#[test]
fn the_top_bar_and_the_bottom_line_are_one_line_each() {
    let _window = one_window();
    let prj = titled("one line", LONG);
    let mut h = window(&prj, Settings::default(), [1366.0, 768.0]);
    let project = format!("Project: {LONG}");
    let names: Vec<&str> = [project.as_str()].into_iter().chain(BAR).collect();
    for size in [
        [1920.0, 1080.0],
        [1366.0, 768.0],
        [1100.0, 700.0],
        [900.0, 560.0],
    ] {
        h.set_size(size.into());
        h.run_steps(5);
        picture(&mut h, &format!("frame, {} wide", size[0]));
        in_one_line(&h, &names);
        assert!(h.get_by_label("Plans").rect().bottom() < 40.0);
        let mut heights = names.iter().map(|n| h.get_by_label(n).rect().height());
        let first = heights.next().unwrap();
        assert!(heights.all(|height| (height - first).abs() < 1.0));
        // The project's name is whole, or takes all the room there is.
        let name = h.get_by_label(&project).rect().width();
        let free = h.get_by_label(BAR[1]).rect().left() - h.get_by_label(BAR[0]).rect().right();
        assert!(name > 600.0 || free < 30.0, "{name} wide, {free} free");
        if size[0] >= 1100.0 {
            let name = h.get_by_label("RAS Commander Desktop").rect();
            assert!(name.right() <= h.get_by_label(&project).rect().left());
        }
        let line = ["No coordinate system, ft", ABOUT];
        in_one_line(&h, &line);
        let warning = h.get_by_label(EXPERIMENTAL).rect();
        assert!(warning.right() <= h.get_by_label(line[0]).rect().left());
        assert!(warning.height() < 24.0, "{warning:?}");
        // Only a mode that does something is there.
        let plans = h.get_by_label("Plans");
        assert_eq!(plans.accesskit_node().toggled(), Some(Toggled::True));
        assert!(h.query_by_label("Validate").is_none());
    }
    end(h, &prj);
}

#[test]
fn every_sign_can_be_drawn() {
    let _window = one_window();
    let prj = titled("signs", "Small");
    let h = window(&prj, Settings::default(), SIZE);
    let body = egui::TextStyle::Body.resolve(&h.ctx.global_style());
    for sign in SIGNS.chars() {
        let known = h.ctx.fonts_mut(|f| f.has_glyph(&body, sign));
        assert!(known, "no font has {sign}");
    }
    end(h, &prj);
}

#[test]
fn open_and_reload_are_behind_the_project() {
    let _window = one_window();
    let prj = titled("behind the project", "Small");
    let mut h = window(&prj, Settings::default(), SIZE);
    assert!(h.query_by_label("Reload").is_none());
    press(&mut h, "Project: Small");
    picture(&mut h, "project menu");
    let (answer, chosen) = channel();
    h.state_mut().pick_answer = Some(chosen);
    press(&mut h, "Open project…");
    assert!(matches!(h.state().pick, Some((Pick::Project, _))));
    answer.send(None).unwrap();
    wait(&mut h, "no choice", |a| a.pick.is_none());
    // Without a mouse.
    h.get_by_label("Project: Small").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    h.get_by_label("Reload").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(1);
    assert!(h.state().opening.is_some());
    wait(&mut h, "reload", |a| a.opening.is_none());
    end(h, &prj);
}

#[test]
fn the_drawer_opens_covers_the_map_and_closes_and_the_map_stays() {
    let _window = one_window();
    let prj = titled("drawer", "Small");
    let mut h = window(&prj, Settings::default(), SIZE);
    let before = h.state().map.camera();
    let stays = |h: &Harness<'static, App>, what: &str| {
        assert_eq!(h.state().map.camera(), before, "{what} moved the map");
    };
    let alone = map_in_view(&h, "closed");
    press(&mut h, DRAWER);
    h.get_by_label("No runs yet");
    show_results(&mut h);
    h.get_by_label("Choose results");
    h.run_steps(3);
    let map = map_in_view(&h, "open");
    assert!(map.height() < alone.height() - 100.0);
    stays(&h, "opening");
    picture(&mut h, "drawer open");
    press(&mut h, "Enlarge over the map");
    h.run_steps(3);
    let (_, drawn) = h.state().map.drawn_at().unwrap();
    assert!(drawn + 2 < h.ctx.cumulative_frame_nr(), "the map is there");
    let words = h.get_by_label("Choose results").rect();
    assert!(words.bottom() < map.top() + 60.0, "{words:?}");
    picture(&mut h, "drawer over the map");
    press(&mut h, "Show the map again");
    h.run_steps(3);
    assert_eq!(map_in_view(&h, "back"), map);
    stays(&h, "enlarging");
    press(&mut h, "Close runs and results");
    h.run_steps(3);
    assert!(h.query_by_label("Enlarge over the map").is_none());
    assert_eq!(map_in_view(&h, "closed again"), alone);
    stays(&h, "closing");
    // The switch opens what was open last.
    press(&mut h, DRAWER);
    h.get_by_label("Choose results");
    for key in [
        egui::Key::Num1,
        egui::Key::Num2,
        egui::Key::Num3,
        egui::Key::Num4,
        egui::Key::Num5,
    ] {
        for _ in 0..2 {
            h.key_press_modifiers(egui::Modifiers::COMMAND, key);
            h.run_steps(3);
            stays(&h, key.name());
        }
    }
    end(h, &prj);
}

#[test]
fn a_look_at_the_map_brings_it_back() {
    let _window = one_window();
    let prj = titled("back to the map", "Small");
    let mut h = window(&prj, Settings::default(), SIZE);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/data");
    let ctx = h.ctx.clone();
    h.state_mut()
        .view_results(data.join("mesh-2d-placeholder.hdf"), &ctx);
    h.run_steps(3);
    press(&mut h, "Enlarge over the map");
    press(&mut h, "Show on map");
    h.run_steps(3);
    h.get_by_label("Enlarge over the map");
    map_in_view(&h, "shown");
    end(h, &prj);
}

#[test]
fn what_is_open_and_how_high_is_kept_for_the_next_start() {
    let _window = one_window();
    let prj = titled("kept", "Small");
    let file = prj.with_file_name("settings.json");
    let kept = || {
        let text = std::fs::read(&file).unwrap_or_else(|_| b"{}".into());
        let mut settings: Settings = serde_json::from_slice(&text).unwrap();
        settings.file = Some(file.clone());
        settings
    };
    let mut h = window(&prj, kept(), SIZE);
    press(&mut h, DRAWER);
    show_results(&mut h);
    h.run_steps(3);
    let first = map_in_view(&h, "first");
    drag_below(&mut h, -120.0);
    let chosen = map_in_view(&h, "dragged");
    assert!((first.bottom() - chosen.bottom() - 120.0).abs() < 4.0);
    press(&mut h, "Dark");
    drop(h);
    let mut h = window(&prj, kept(), SIZE);
    h.get_by_label("Choose results");
    assert!(h.ctx.global_style().visuals.dark_mode);
    assert_eq!(map_in_view(&h, "started again"), chosen);
    // A window that was once small forgets nothing.
    h.set_size([900.0, 560.0].into());
    h.run_steps(5);
    drop(h);
    let mut h = window(&prj, kept(), SIZE);
    assert_eq!(map_in_view(&h, "after a small window"), chosen);
    press(&mut h, "Close runs and results");
    drop(h);
    let mut h = window(&prj, kept(), SIZE);
    assert!(h.query_by_label("Choose results").is_none());
    press(&mut h, DRAWER);
    h.run_steps(3);
    assert_eq!(map_in_view(&h, "opened again").bottom(), chosen.bottom());
    drop(h);
    // A later version may have another tab, and an earlier one had none.
    for text in [r#"{"drawer":"something else","dark":false}"#, "{}"] {
        std::fs::write(&file, text).unwrap();
        let h = window(&prj, kept(), SIZE);
        assert!(h.query_by_label("Enlarge over the map").is_none(), "{text}");
        assert!(!h.ctx.global_style().visuals.dark_mode, "{text}");
    }
    std::fs::remove_dir_all(prj.parent().unwrap()).unwrap();
}

#[test]
fn the_window_is_light_until_dark_is_switched_on() {
    let _window = one_window();
    let prj = titled("dark", LONG);
    let mut h = window(&prj, Settings::default(), SIZE);
    // What Windows is set to does not decide.
    h.input_mut().system_theme = Some(egui::Theme::Dark);
    h.run_steps(4);
    assert!(!h.ctx.global_style().visuals.dark_mode);
    let dark = |h: &Harness<'static, App>| h.get_by_label("Dark").accesskit_node().toggled();
    assert_eq!(dark(&h), Some(Toggled::False));
    press(&mut h, "Dark");
    assert_eq!(dark(&h), Some(Toggled::True));
    assert!(h.ctx.global_style().visuals.dark_mode);
    press(&mut h, DRAWER);
    for size in [[1920.0, 1080.0], [1366.0, 768.0], [900.0, 560.0]] {
        h.set_size(size.into());
        h.run_steps(5);
        picture(&mut h, &format!("frame, dark, {} wide", size[0]));
    }
    h.set_size(SIZE.into());
    h.run_steps(5);
    press(&mut h, "Dark");
    assert!(!h.ctx.global_style().visuals.dark_mode);
    end(h, &prj);
}

#[test]
fn the_line_at_the_bottom_says_what_goes_on_and_stops_it() {
    let _window = one_window();
    let (prj, engine) = small_project("bottom line");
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
    wait(&mut h, "map", |a| a.map_job.is_none());
    press(&mut h, "All");
    press(&mut h, "Run 3 ticked plans");
    wait(&mut h, "start", |a| a.before.is_none());
    let going = "2 plans running, 1 waiting";
    in_one_line(&h, &["Stop the runs", ABOUT]);
    let (words, stop) = (h.get_by_label(going), h.get_by_label("Stop the runs"));
    assert!(words.rect().right() <= stop.rect().left());
    assert!((words.rect().center().y - stop.rect().center().y).abs() < 2.0);
    picture(&mut h, "bottom line, runs");
    h.set_size([900.0, 560.0].into());
    h.run_steps(3);
    picture(&mut h, "bottom line, runs, small");
    in_one_line(&h, &["Stop the runs", ABOUT]);
    press(&mut h, "Stop the runs");
    wait(&mut h, "stop", |a| !a.busy());
    h.run_steps(2);
    assert!(h.query_by_label("Stop the runs").is_none());
    end(h, &prj);
}

#[test]
fn the_line_at_the_bottom_stops_hec_ras_too() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("bottom line, HEC-RAS");
    app.hold_maps = true;
    let mut h = harness(app);
    let ctx = h.ctx.clone();
    super::early_tests::looked(&mut h);
    // The stand-in never ends with this plan.
    h.state_mut().select(5, &ctx);
    h.state_mut().map_job = None;
    h.run_steps(3);
    press(&mut h, "Create them");
    wait(&mut h, "work", |a| a.make.stage("p06") == Some(true));
    h.get_by_label("Plans are being prepared");
    press(&mut h, "Stop the work of HEC-RAS");
    wait(&mut h, "stop", |a| !a.make.working());
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What the button copies.
fn copied(h: &mut Harness<'static, App>) -> String {
    // The window can have more lines than before.
    h.run_steps(3);
    h.get_by_label("Copy").click();
    h.step();
    let commands = &h.output().platform_output.commands;
    let text = commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(text) => Some(text.clone()),
        _ => None,
    });
    text.expect("nothing was copied")
}

#[test]
fn about_says_what_this_is_and_is_copied_without_paths() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("about");
    app.hold_maps = true;
    let engine = app.engine.as_ref().unwrap().exe.display().to_string();
    let mut h = harness(app);
    wait(&mut h, "engine", |a| a.description().is_some());
    press(&mut h, ABOUT);
    h.run_steps(3);
    picture(&mut h, "about");
    h.get_by_label("by CLB Engineering");
    h.get_by_label_contains("not HEC software");
    h.get_by_label_contains("MIT licence");
    let version = env!("CARGO_PKG_VERSION");
    let text = copied(&mut h);
    let runs = h.state().description().unwrap().version.clone();
    for part in ["RAS Commander Desktop", version, &runs, "6.4.1, 6.6, 7.0.2"] {
        assert!(text.contains(part), "{part} is not in {text}");
        h.get_all_by_label_contains(part).next().unwrap();
    }
    let folder = dir.file_name().unwrap().to_string_lossy();
    for private in [engine.as_str(), &folder, ":\\", "Small"] {
        assert!(!text.contains(private), "{private} is in {text}");
    }
    press(&mut h, "Include file paths");
    let text = copied(&mut h);
    assert!(text.contains(&engine), "{text}");
    // It says why an engine does not start, which can hold a path.
    let why = "C:\\Tools\\engine.exe could not be started";
    h.state_mut().about = Some(Job::Ready(Err(why.into())));
    assert!(copied(&mut h).contains(why));
    press(&mut h, "Include file paths");
    let text = copied(&mut h);
    assert!(
        !text.contains("Tools") && text.contains("does not start"),
        "{text}"
    );
    // The smallest window, and what a screen of 1080 lines has at 200 %.
    for size in [[900.0, 560.0], [960.0, 480.0]] {
        h.set_size(size.into());
        h.run_steps(5);
        picture(&mut h, &format!("about, {} high", size[1]));
        for part in ["Copy", "CLB Engineering Corporation", "MIT licence"] {
            let rect = h.get_by_label_contains(part).rect();
            assert!(h.ctx.content_rect().contains_rect(rect), "{part}: {rect:?}");
        }
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("by CLB Engineering").is_none());
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// As many plans as HEC-RAS allows, with long names, in a folder with a long name.
#[test]
fn many_plans_and_long_names_keep_the_frame() {
    let _window = one_window();
    let (prj, _) = small_project("many plans, in a folder with a name that is rather long");
    let dir = prj.parent().unwrap().to_owned();
    let mut list = format!("Proj Title={LONG}\nCurrent Plan=p02\nEnglish Units\n");
    list.push_str("Geom File=g01\nGeom File=g02\nUnsteady File=u01\n");
    for n in 1..=99 {
        list.push_str(&format!("Plan File=p{n:02}\n"));
        let plan = format!(
            "Plan Title=Storm {n} of the design set, with the gates open and the levee breached\n\
             Program Version=6.41\nShort Identifier=s{n}\nGeom File=g{:02}\nFlow File=u01\n",
            1 + n % 2
        );
        std::fs::write(dir.join(format!("M.p{n:02}")), plan).unwrap();
    }
    std::fs::write(&prj, list).unwrap();
    let mut h = window(&prj, Settings::default(), [1366.0, 768.0]);
    let project = format!("Project: {LONG}");
    let names: Vec<&str> = [project.as_str()].into_iter().chain(BAR).collect();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num2);
    for size in [[1366.0, 768.0], [900.0, 560.0]] {
        h.set_size(size.into());
        h.run_steps(5);
        picture(&mut h, &format!("many plans, {} wide", size[0]));
        in_one_line(&h, &names);
        map_in_view(&h, "many plans");
    }
    end(h, &prj);
}

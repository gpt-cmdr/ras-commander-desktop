//! The frame that the window keeps: the bar at the top, the drawer below the map, the line at the
//! bottom, and About.

use super::small_window_tests::{drag_below, map_in_view, sized, wheel};
use super::tests::*;
use super::*;
use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ras_gui_core::layers::Layers;
use ras_gui_core::mapper::Mapper;
use ras_gui_core::native::Tools;

const LONG: &str = "Lower river with both tributaries, the levees, nine bridges and the gated \
                    diversion, existing conditions, second calibration";
const EXPERIMENTAL: &str = "Experimental. The fast-unsteady engine is not HEC-RAS and its results \
                            are not for regulatory use. Validate each model against HEC-RAS.";
const DRAWER: &str = "Runs and results";
const ABOUT: &str = "CLB Engineering, about this program";

/// Every sign the window draws beside words, or instead of them.
const SIGNS: &str = "✔▲✖●◆○⏷🗖🗗🗙🌙";

/// The bar at the top after the project, from left to right.
const BAR: [&str; 8] = [
    "Plans",
    "Engine not found",
    "Agent access: off",
    "Plan",
    DRAWER,
    "Layers",
    "Tables",
    "Dark colours",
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
        // The list of the layers has the name of its switch.
        let now = h.get_all_by_label(name).next().unwrap().rect();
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
        let switch = |name: &str| h.get_all_by_label(name).next().unwrap().rect();
        let mut heights = names.iter().map(|n| switch(n).height());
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
    use look::Tone::*;
    for tone in [Good, Warn, Bad, Going, Agent, Idle] {
        assert!(SIGNS.contains(tone.sign()), "{tone:?}");
    }
    end(h, &prj);
}

/// RustGIS brings the font of the headings. In a version without it they have the font of the rest.
#[test]
fn headings_have_their_font_and_do_without() {
    let _window = one_window();
    let own = egui::FontFamily::Name("semibold".into());
    let heading = |ctx: &egui::Context| {
        let style = ctx.global_style();
        egui::TextStyle::Heading.resolve(&style).family
    };
    let prj = titled("fonts", "Small");
    let h = window(&prj, Settings::default(), SIZE);
    assert_eq!(heading(&h.ctx), own);
    assert!(h.ctx.fonts(|f| f.families().contains(&own)));
    end(h, &prj);
    let ctx = egui::Context::default();
    look::apply(&ctx, false);
    assert_eq!(heading(&ctx), egui::FontFamily::Proportional);
    // It can come later.
    let mut fonts = egui::FontDefinitions::default();
    let normal = fonts.families[&egui::FontFamily::Proportional].clone();
    fonts.families.insert(own.clone(), normal);
    ctx.set_fonts(fonts);
    let mut frame = ctx.run_ui(egui::RawInput::default(), |_| {});
    frame.textures_delta.clear();
    look::apply(&ctx, false);
    assert_eq!(heading(&ctx), own);
}

/// The ground of a button as it is drawn, on the ground of the panels.
fn ground(h: &Harness<'static, App>, button: egui::Rect) -> Color32 {
    let canvas = h.ctx.global_style().visuals.panel_fill;
    let mut shapes = h.output().shapes.iter().rev();
    let fill = shapes.find_map(|s| match &s.shape {
        egui::Shape::Rect(r) if r.rect.expand(1.0).contains_rect(button) => Some(r),
        _ => None,
    });
    let fill = fill.filter(|r| button.expand(1.0).contains_rect(r.rect));
    canvas.blend(fill.map_or(Color32::TRANSPARENT, |r| r.fill))
}

#[test]
fn a_button_that_cannot_be_pressed_can_be_read() {
    let _window = one_window();
    let prj = titled("nothing to run", "Small");
    let mut h = window(&prj, Settings::default(), SIZE);
    h.state_mut().ticked.clear();
    for dark in [false, true] {
        h.state_mut().settings.dark = dark;
        h.run_steps(3);
        for name in ["Run ticked plans", "Run plan"] {
            let button = h.get_by_label(name);
            assert!(button.accesskit_node().is_disabled(), "{name}");
            let ground = ground(&h, button.rect());
            let texts = look::tests::texts(&h.output().shapes);
            let words = texts.iter().find(|(t, _)| t.galley.text() == name);
            let found = look::tests::contrast(ground.blend(words.unwrap().1), ground);
            assert!(found >= 3.0, "{name}, dark: {dark}: {found:.2}");
        }
    }
    end(h, &prj);
}

/// What the window is used for is no switch of a panel.
#[test]
fn the_mode_that_is_on_is_underlined() {
    let _window = one_window();
    let prj = titled("mode", "Small");
    let h = window(&prj, Settings::default(), SIZE);
    let selected = h.ctx.global_style().visuals.selection.bg_fill;
    let at = |name: &str| h.get_by_label(name).rect();
    assert_eq!(ground(&h, at("Plan")), selected);
    assert_ne!(ground(&h, at("Plans")), selected);
    let lines = |button: egui::Rect| {
        let shapes = h.output().shapes.iter();
        let lines = shapes.filter(|s| match &s.shape {
            egui::Shape::LineSegment { points, stroke } => {
                stroke.color == look::LIGHT.primary && points.iter().all(|p| button.contains(*p))
            }
            _ => false,
        });
        lines.count()
    };
    assert_eq!((lines(at("Plans")), lines(at("Plan"))), (1, 0));
    end(h, &prj);
}

/// A picture beside words that say the same is left to those who see it.
#[test]
fn a_picture_that_stands_alone_has_a_name() {
    let _window = one_window();
    let pictures = |h: &Harness<'static, App>| {
        let all = h.query_all_by_role(egui::Role::Image);
        let names = all.map(|p| p.accesskit_node().label().unwrap_or_default());
        names.collect::<Vec<_>>()
    };
    let mut h = harness(App::new(Settings::default()));
    h.run_steps(4);
    assert!(pictures(&h).is_empty(), "{:?}", pictures(&h));
    drop(h);
    let prj = titled("names of pictures", "Small");
    let mut h = window(&prj, Settings::default(), SIZE);
    assert!(pictures(&h).is_empty(), "{:?}", pictures(&h));
    press(&mut h, ABOUT);
    h.run_steps(3);
    assert_eq!(pictures(&h), ["CLB Engineering Corporation"]);
    press(&mut h, ABOUT);
    h.set_size([900.0, 560.0].into());
    h.run_steps(5);
    assert_eq!(pictures(&h), ["RAS Commander Desktop"]);
    end(h, &prj);
}

#[test]
fn the_list_of_the_layers_has_a_header() {
    let _window = one_window();
    let prj = titled("layers", "Small");
    let mut h = window(&prj, Settings::default(), SIZE);
    let header = |h: &Harness<'static, App>| {
        let header = h.query_by_role_and_label(egui::Role::Label, "Layers");
        header.map(|n| n.rect())
    };
    let first = h.get_by_label("Features").rect();
    let at = header(&h).unwrap();
    assert!(at.bottom() <= first.top() && first.top() - at.bottom() < 12.0);
    // Alone it keeps its distance from the edge.
    press(&mut h, "Plan");
    h.run_steps(3);
    assert_eq!(header(&h).unwrap().left(), at.left());
    picture(&mut h, "layers alone");
    h.get_by_role_and_label(egui::Role::Button, "Layers")
        .click();
    h.run_steps(3);
    assert_eq!(header(&h), None);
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
    press(&mut h, "Dark colours");
    // This is for now, and not for the next start.
    press(&mut h, "Enlarge over the map");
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

/// Tiles tell another server where the model is, so what was turned off has to stay off.
#[test]
fn a_change_of_the_drawer_takes_back_nothing_of_another_window() {
    let _window = one_window();
    let prj = titled("two windows", "Small");
    let base = prj.parent().unwrap().to_owned();
    let saved = || settings::load_from(Some(base.clone()));
    let mut other = saved();
    other.street_map = true;
    other.save().unwrap();
    let mut h = window(&prj, saved(), SIZE);
    assert!(h.state().settings.street_map);
    other.street_map = false;
    other.dark = true;
    other.save().unwrap();

    press(&mut h, DRAWER);
    show_results(&mut h);
    drag_below(&mut h, -120.0);
    let height = h.state().settings.drawer_height;
    assert!(height.is_some());
    wait(&mut h, "saving", |_| saved().drawer_height == height);
    let now = saved();
    assert_eq!((now.street_map, now.dark), (false, true));
    assert_eq!(now.drawer.as_deref(), Some("Results"));

    // Nor does the other one take back what was chosen here.
    other.python = Some("chosen-python.exe".into());
    other.save().unwrap();
    let now = saved();
    assert_eq!(now.drawer.as_deref(), Some("Results"));
    assert_eq!(now.drawer_height, height);
    press(&mut h, "Runs");
    wait(&mut h, "saving", |_| {
        saved().drawer.as_deref() == Some("Runs")
    });
    let now = saved();
    assert_eq!((now.street_map, now.dark), (false, true));
    assert_eq!(now.python, Some("chosen-python.exe".into()));
    end(h, &prj);
}

#[test]
fn a_command_of_the_project_menu_closes_it_for_the_keyboard_too() {
    let _window = one_window();
    let prj = titled("menu keys", "Small");
    let mut h = window(&prj, Settings::default(), [900.0, 560.0]);
    h.get_by_label("Project: Small").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let there = |h: &Harness<'static, App>| {
        let item = h.get_by_label("Reload");
        item.accesskit_node().is_focused()
    };
    for _ in 0..4 {
        if !there(&h) {
            h.key_press(egui::Key::Tab);
            h.run_steps(2);
        }
    }
    assert!(there(&h), "Tab does not reach Reload");
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert!(h.state().opening.is_some(), "nothing is read again");
    assert!(h.query_by_label("Reload").is_none(), "the menu stays open");
    // The other keys work at once.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num2);
    h.run_steps(2);
    h.get_by_label("Enlarge over the map");
    wait(&mut h, "reading", |a| a.opening.is_none());
    end(h, &prj);
}

/// Whoever runs plans with HEC-RAS has to see that, and no error about an engine that isn't used.
#[test]
fn the_top_bar_names_what_runs_the_plans() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("at the top");
    app.hold_maps = true;
    let mut h = harness(app);
    wait(&mut h, "engine", |a| a.description().is_some());
    let says = |h: &mut Harness<'static, App>, word: &str| {
        for size in [[900.0, 560.0], [1366.0, 768.0]] {
            h.set_size(size.into());
            h.run_steps(4);
            let mut names = BAR;
            names[1] = word;
            in_one_line(h, &names);
        }
    };
    says(&mut h, "Engine 9.9.9, faer");
    let texts = look::tests::texts(&h.output().shapes);
    for sign in ["✔ Engine 9.9.9, faer", "○ Agent access: off"] {
        assert!(texts.iter().any(|(t, _)| t.galley.text() == sign), "{sign}");
    }
    h.state_mut().solver = Solver::GpuAmgVram;
    says(&mut h, "Engine 9.9.9, gpu-amg-vram");
    h.state_mut().hec_ras = true;
    // The version the plan was authored in, until another one is chosen.
    says(&mut h, "HEC-RAS 6.4.1");
    h.state_mut().make.release = Some("7.0.2".into());
    h.state_mut().engine = None;
    says(&mut h, "HEC-RAS 7.0.2");
    let missed = "engine was not found";
    assert!(h.query_by_label_contains(missed).is_none());
    picture(&mut h, "HEC-RAS at the top");
    h.set_size([900.0, 560.0].into());
    h.run_steps(4);
    picture(&mut h, "HEC-RAS at the top, 900 wide");
    // It opens the same window as before.
    press(&mut h, "HEC-RAS 7.0.2");
    h.get_by_label("Look again");
    h.state_mut().engine_files = false;
    h.state_mut().make.tools = Some(Job::Ready(Tools::default()));
    says(&mut h, "HEC-RAS not ready");
    h.state_mut().hec_ras = false;
    says(&mut h, "Engine not found");
    h.get_by_label_contains(missed);
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn about_can_be_read_to_its_end_whatever_the_engine_said() {
    let _window = one_window();
    let line = |n| format!("C:\\Tools\\a folder with a long name\\part {n} could not be loaded\n");
    let long: String = (1..=60).map(line).collect();
    for (size, pixels) in [
        ([1366.0, 768.0], 1.0),
        ([900.0, 560.0], 2.0),
        ([960.0, 480.0], 2.0),
    ] {
        let (mut app, dir) = with_hec_ras("about, long");
        app.hold_maps = true;
        app.about = Some(Job::Ready(Err(long.clone())));
        let mut h = sized(app, size, pixels);
        h.run_steps(3);
        press(&mut h, ABOUT);
        press(&mut h, "Include file paths");
        h.run_steps(3);
        picture(&mut h, &format!("about, long, {} high", size[1]));
        let inside = |h: &Harness<'static, App>, name: &str| {
            let rect = h.get_by_label_contains(name).rect();
            h.ctx.content_rect().contains_rect(rect)
        };
        let ends = |h: &Harness<'static, App>, end: bool, how: &str| {
            for name in ["Copy", "Include file paths"] {
                assert!(inside(h, name), "{name} at {size:?} with {how}");
            }
            assert_eq!(inside(h, "MIT licence"), end, "at {size:?} with {how}");
        };
        ends(&h, false, "nothing");
        h.key_press(egui::Key::End);
        h.run_steps(5);
        ends(&h, true, "End");
        picture(&mut h, &format!("about, long, {} high, end", size[1]));
        h.key_press(egui::Key::Home);
        h.run_steps(5);
        ends(&h, false, "Home");
        let at = h.get_by_label("Include file paths").rect().center();
        wheel(&mut h, at + egui::vec2(0.0, 80.0), -9000.0);
        ends(&h, true, "the wheel");
        drop(h);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// An engine can also say nothing about it.
#[test]
fn the_gpu_solvers_are_named_only_when_the_engine_says_they_are_there() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("about the GPU");
    app.hold_maps = true;
    let mut h = harness(app);
    wait(&mut h, "engine", |a| a.description().is_some());
    press(&mut h, ABOUT);
    let text = copied(&mut h);
    assert!(text.contains("9.9.9, without the GPU solvers"), "{text}");
    let mut silent = h.state().description().unwrap().clone();
    silent.gpu_plugin_problem = None;
    h.state_mut().about = Some(Job::Ready(Ok(silent)));
    let text = copied(&mut h);
    assert!(text.contains("9.9.9") && !text.contains("GPU"), "{text}");
    h.state_mut().engine_files = true;
    h.run_steps(3);
    assert!(h.query_by_label_contains("CUDA plugin loads").is_none());
    let mut said = h.state().description().unwrap().clone();
    said.gpu_plugin_loads = true;
    h.state_mut().about = Some(Job::Ready(Ok(said)));
    h.run_steps(3);
    h.get_by_label("The CUDA plugin loads.");
    h.state_mut().engine_files = false;
    let text = copied(&mut h);
    assert!(text.contains("9.9.9, with the GPU solvers"), "{text}");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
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
    let dark = |h: &Harness<'static, App>| {
        let switch = h.get_by_label("Dark colours");
        switch.accesskit_node().toggled()
    };
    assert_eq!(dark(&h), Some(Toggled::False));
    press(&mut h, "Dark colours");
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
    press(&mut h, "Dark colours");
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
    // With room for all of it there is nothing to scroll.
    let last = |h: &Harness<'static, App>| h.get_by_label_contains("MIT licence").rect();
    let before = last(&h);
    h.key_press(egui::Key::End);
    h.run_steps(5);
    assert_eq!(last(&h), before);
    picture(&mut h, "about, paths");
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

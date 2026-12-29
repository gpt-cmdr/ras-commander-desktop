//! Drives the real window without a screen.
//!
//! The tests that need HEC-RAS files are ignored by default. They read `RAS_GUI_TEST_PRJ` (a
//! project whose current plan the engine supports, or would with its permission),
//! `RAS_GUI_TEST_REFUSED_PRJ` (one whose plan needs a permission) and `FAST_UNSTEADY_EXE`; also
//! `RAS_GUI_TEST_MKL` and `RAS_GUI_TEST_GPU_PLUGIN` when the engine needs them. They write only
//! under those projects' `fast-unsteady-runs`:
//!
//! `cargo test -p ras-commander-fast-gui -- --ignored`

use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ras_gui_core::mapper::Raster;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

const SIZE: [f32; 2] = [1360.0, 860.0];

/// Held by each test that opens a window. The program has one window; two graphics devices in one
/// process, both saving pictures on a busy machine, sometimes crashed the test program.
fn one_window() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn open(app: &mut App, path: &Path) {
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
fn checked(app: &App) -> bool {
    app.key().is_some_and(|k| app.answers(&k).is_some())
}

/// Presses the button for the permission the selected solver needs, when it needs one.
fn allow_what_it_needs(h: &mut Harness<'static, App>) {
    let app = h.state();
    let key = app.key().unwrap();
    let answer = app.answer(&key, app.solver).unwrap().as_ref().unwrap();
    if let Some(need) = &answer.opt_in {
        let label = format!("Allow {}", need.names().join(", "));
        press(h, &label);
        wait(h, "assessment", checked);
    }
}

fn harness(app: App) -> Harness<'static, App> {
    Harness::builder().with_size(SIZE).wgpu().build_ui_state(
        |ui, app: &mut App| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx, None);
            app.ui(ui);
        },
        app,
    )
}

fn wait(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(
            start.elapsed() < Duration::from_secs(300),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    h.run_steps(4);
}

/// Fails unless the whole button is inside the window, where a user can press it.
fn press(h: &mut Harness<'static, App>, label: &str) {
    let node = h.get_all_by_label(label).next().unwrap();
    let rect = node.rect();
    assert!(
        rect.min.x >= 0.0 && rect.min.y >= 0.0 && rect.max.x <= SIZE[0] && rect.max.y <= SIZE[1],
        "{label} is out of reach at {rect:?}"
    );
    node.click();
    h.run_steps(2);
}

fn wait_for_map(h: &mut Harness<'static, App>) {
    wait(h, "map", |a| a.map_job.is_none());
    assert_eq!(h.state().error, None);
    println!("map notes: {:?}", h.state().map.notes);
    assert!(h.state().map.shown.is_some());
    assert!(!h.state().map.layer_names().is_empty());
    // RustGIS draws in the background and shows the last image, stretched, until it is done.
    settle(h);
}

fn picture(h: &mut Harness<'static, App>, name: &str) {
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
    picture(&mut h, "welcome");
    h.set_size(egui::vec2(900.0, 560.0));
    h.state_mut().error = Some("Could not open project. The plan file is missing.".into());
    h.run_steps(5);
    picture(&mut h, "error");
    press(&mut h, "Dismiss");
    assert!(h.state().error.is_none());
    // The engine's files are only the user's concern when one is missing.
    h.state_mut().engine = None;
    h.run_steps(2);
    press(&mut h, "Engine files…");
    h.run_steps(5);
    picture(&mut h, "engine");
}

#[test]
fn a_file_that_is_no_project_is_an_error_not_a_crash() {
    let mut app = App::new(Settings::default());
    open(&mut app, Path::new(file!()));
    assert!(app.project.is_none());
    assert!(app.error.is_some());
}

#[test]
fn layers_land_on_the_map_in_the_models_coordinates() {
    let mut map = Map::default();
    let layer = |name: &str, kind, csv: &str| layers::Layer {
        name: name.into(),
        kind,
        csv: csv.into(),
        features: 1,
    };
    // NAD83 / Indiana East (US survey feet), near Muncie.
    let data = || Layers {
        layers: vec![
            layer(
                "depth",
                layers::LayerKind::CellResults,
                "cell_id,max_wse,max_depth,wkt\n\
                 0,940,2,\"POLYGON((406000 1800000, 406050 1800000, 406050 1800050, 406000 1800000))\"\n\
                 1,941,3,\"POLYGON((406050 1800000, 406100 1800000, 406100 1800050, 406050 1800000))\"\n",
            ),
            layer(
                "Cross sections",
                layers::LayerKind::Lines,
                "river,wkt\n\"White\",\"MULTILINESTRING((406000 1800000, 406100 1800050))\"\n",
            ),
        ],
        ..Layers::default()
    };
    map.show("a.hdf".into(), data(), Mapper::default(), "", "m")
        .unwrap();
    assert!(!map.scale_bar_in_feet());
    let metres = map.extent();
    map.show("a.hdf".into(), data(), Mapper::default(), "", "ft")
        .unwrap();
    assert!(map.scale_bar_in_feet());
    // RustGIS counts a drawing's coordinates as metres, so feet must arrive converted.
    let feet = map.extent();
    let ratio = (feet[2] - feet[0]) / (metres[2] - metres[0]);
    assert!((ratio - 0.3048).abs() < 1e-6, "{ratio}");
    assert!(!map.placed, "an unknown coordinate system is never guessed");
    assert_eq!(map.notes.len(), 1, "{:?}", map.notes);
    assert_eq!(map.layer_names().len(), 2);
    map.show("a.hdf".into(), data(), Mapper::default(), "EPSG:2965", "ft")
        .unwrap();
    assert!(map.scale_bar_in_feet());
    assert!(map.placed);
    assert!(map.notes.is_empty(), "{:?}", map.notes);
    assert_eq!(map.layer_names().len(), 2);
    let classes = map.depth_classes();
    assert_eq!(classes.len(), 1, "only the depth layer has a legend");
    assert_eq!(classes[0].1.last().unwrap().2, 3.0);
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
    assert_eq!(app.error, None);
    let before = app.runs.len();
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    picture(&mut h, "plan");
    allow_what_it_needs(&mut h);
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
        press(&mut h, "Run plan");
    }
    h.run_steps(8);
    picture(&mut h, "running");
    wait(&mut h, "runs", |a| {
        a.running.is_none() && a.queue.is_empty()
    });
    assert_eq!(h.state().error, None);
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
        for d in rows.as_ref().unwrap() {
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
fn agent_call(url: &str, token: &str, name: &str, arguments: &str) -> serde_json::Value {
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

/// The text of a tool's answer, and whether it is an error.
fn said(result: &serde_json::Value) -> (String, bool) {
    let text = result["content"][0]["text"].as_str().unwrap().to_owned();
    (text, result["isError"] == true)
}

/// Calls a tool while the window keeps drawing, as it does for a user.
fn call(h: &mut Harness<'static, App>, name: &str, arguments: &str) -> serde_json::Value {
    let server = h.state().agent.server.as_ref().unwrap();
    let (url, token) = (server.url(), server.token().to_owned());
    let (name, arguments) = (name.to_owned(), arguments.to_owned());
    let client = std::thread::spawn(move || agent_call(&url, &token, &name, &arguments));
    let start = Instant::now();
    while !client.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(120), "no answer");
        std::thread::sleep(Duration::from_millis(10));
        h.step();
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
    h.get_by_label("Copy Claude Code command");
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
    app.set_agent_access(true, &egui::Context::default());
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
    assert!(h.state().running.is_none(), "it ran without approval");
    picture(&mut h, "approval");
    press(&mut h, "Decline");
    let (text, _) = said(&call(&mut h, "run_status", "{}"));
    assert!(text.contains("declined"), "{text}");
    assert_eq!(h.state().runs.len(), runs);

    call(&mut h, "start_run", &ask);
    wait(&mut h, "check", supported);
    press(&mut h, "Allow this run");
    assert!(h.state().running.is_some(), "approval did not start it");
    assert!(
        h.state().allowed.is_empty(),
        "the permission was for one run"
    );
    let (text, _) = said(&call(&mut h, "run_status", "{}"));
    assert!(text.contains(r#""state":"running""#), "{text}");
    // The solve itself is tested elsewhere.
    h.state().running.as_ref().unwrap().cancel();
    wait(&mut h, "cancel", |a| a.running.is_none());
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
        let png = h.state_mut().map.picture().unwrap();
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
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    picture(&mut h, "refused");
    h.set_size(egui::vec2(900.0, 560.0));
    h.run_steps(5);
    picture(&mut h, "minimum");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num2);
    h.run_steps(3);
    assert_eq!(h.state().below, None, "the shortcut closes an open panel");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num1);
    h.run_steps(3);
    assert!(!h.state().plan_panel);
    for key in [egui::Key::Num1, egui::Key::Num2] {
        h.key_press_modifiers(egui::Modifiers::COMMAND, key);
        h.run_steps(3);
    }
    assert!(h.state().plan_panel && h.state().below == Some(Tab::Runs));
    // RustGIS follows the operating system, independently of the harness theme.
    h.input_mut().system_theme = Some(egui::Theme::Dark);
    h.run_steps(5);
    picture(&mut h, "dark");
    h.set_size(SIZE.into());
    h.run_steps(5);
    assert!(h.state().able().is_empty());
    h.get_by_label("Run plan").click();
    h.run_steps(2);
    assert!(h.state().running.is_none(), "a refused plan was started");
    allow_what_it_needs(&mut h);
    let able = h.state().able();
    assert!(
        able.contains(&Solver::Mkl) && able.contains(&Solver::Faer),
        "{able:?}"
    );
    picture(&mut h, "allowed");
    press(&mut h, "Withdraw");
    wait(&mut h, "assessment", checked);
    assert!(h.state().able().is_empty());
    wait_for_map(&mut h);
    picture(&mut h, "refused-map");
}

#[test]
fn switching_projects_discards_the_previous_map_override_and_log() {
    let mut app = App::new(Settings::default());
    app.crs = "EPSG:2965".into();
    app.log.push("previous run".into());
    let path = Path::new("other.prj");
    let project = Project {
        path: path.into(),
        title: "Other".into(),
        units: "SI",
        plans: vec![],
        notes: vec![],
    };
    app.opened(path, Ok((project, vec![])), &egui::Context::default());
    assert!(app.crs.is_empty());
    assert!(app.log.is_empty());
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
    app.opened(path, Ok((project, runs)), &egui::Context::default());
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
    let on = |h: &Harness<'static, App>| -> Vec<usize> {
        let all = h.state().map.pictures.iter().enumerate();
        all.filter(|(_, p)| p.on).map(|(i, _)| i).collect()
    };
    let shown = on(&h);
    let terrains = h.state().map.pictures.iter();
    if terrains.clone().any(|p| p.raster.is_terrain()) {
        assert_eq!(shown.len(), 1, "one terrain is shown at first");
        let first = &h.state().map.pictures[shown[0]];
        assert!(first.raster.is_terrain());
        assert!(first.used || terrains.clone().all(|p| !p.used || !p.raster.is_terrain()));
        println!("shown at first: {} {:?}", first.raster.name, first.notes);
    }
    settle(&mut h);
    settle(&mut h);
    picture(&mut h, "geometry");
    assert!(h.state().map.vectors.iter().all(|v| v.on));
    let ctx = h.ctx.clone();
    for &i in &shown {
        h.state_mut().map.show_picture(i, false, &ctx);
    }
    // A terrain the user turned off stays off.
    h.state_mut().map_selected(&ctx);
    wait_for_map(&mut h);
    assert!(on(&h).is_empty());
    // Tiles arrive at any time, so pictures are compared without them.
    h.state_mut().map.set_streets(false).unwrap();
    let extent = h.state().map.extent();
    for i in 0..h.state().map.vectors.len() {
        let name = h.state().map.vectors[i].name.clone();
        let drawn = h.state_mut().map.picture().unwrap();
        h.state_mut().map.show_vector(i, false).unwrap();
        let without = h.state_mut().map.picture().unwrap();
        if drawn == without {
            println!("{name}: hidden under other layers");
        }
        h.state_mut().map.show_vector(i, true).unwrap();
    }
    for i in 0..h.state().map.pictures.len() {
        let name = h.state().map.pictures[i].raster.name.clone();
        if h.state().map.pictures[i].raster.pixels.is_err() {
            println!("{name}: {:?}", h.state().map.pictures[i].problem);
            continue;
        }
        let start = Instant::now();
        h.state_mut().map.show_picture(i, true, &ctx);
        println!("{name}: added in {:?}", start.elapsed());
        wait(&mut h, "raster", move |a| !a.map.pictures[i].busy());
        let p = &h.state().map.pictures[i];
        println!("  ready in {:?}, notes {:?}", start.elapsed(), p.notes);
        assert_eq!(p.problem, None, "{name}");
        assert!(p.on);
        if !p.raster.is_terrain() {
            let classes = h.state().map.classes(p);
            assert!(!classes.is_empty(), "{name}");
            let unknown = classes.iter().filter(|c| c.1.contains("not in the layer"));
            assert_eq!(unknown.count(), 0, "{name}: {classes:?}");
        }
        settle(&mut h);
        picture(&mut h, &format!("raster-{i}"));
        let drawn = h.state_mut().map.picture().unwrap();
        h.state_mut().map.show_picture(i, false, &ctx);
        let without = h.state_mut().map.picture().unwrap();
        assert_ne!(drawn, without, "{name} changed nothing on the map");
    }
    assert_ne!(extent, [0.0; 4]);
    // What was on stays on when the plan is shown again.
    let last = h.state().map.pictures.len() - 1;
    h.state_mut().map.show_picture(last, true, &ctx);
    h.state_mut().map_selected(&ctx);
    wait_for_map(&mut h);
    assert!(h.state().map.pictures[last].on);
    h.set_size(egui::vec2(900.0, 560.0));
    settle(&mut h);
    picture(&mut h, "small");
}

fn settle(h: &mut Harness<'static, App>) {
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(25));
        h.step();
    }
}

#[test]
fn the_terrain_of_the_geometry_is_shown_first() {
    let terrain = |name: &str, checked| Raster {
        name: name.into(),
        kind: "Terrain".into(),
        path: format!("C:/model/{name}.hdf").into(),
        checked,
        crs: None,
        style: Style::Terrain { colors: Vec::new() },
        pixels: Err("missing".into()),
        note: None,
    };
    let first = |source: &str, second_checked: bool| {
        let mut map = map::Map::default();
        let data = Layers {
            sources: vec![source.into()],
            ..Layers::default()
        };
        let mapper = Mapper {
            rasters: vec![
                terrain("A", false),
                terrain("B", second_checked),
                terrain("C", true),
            ],
            ..Mapper::default()
        };
        map.show("a.hdf".into(), data, mapper, "", "ft").unwrap();
        let i = map.default_terrain().unwrap();
        (
            map.pictures[i].raster.name.clone(),
            map.pictures[i].notes.len(),
        )
    };
    assert_eq!(first(r".\Terrain\a.hdf", true), ("A".into(), 0));
    // Without one of its own, the first that RAS Mapper shows, and a note that says so.
    assert_eq!(first("gone.hdf", true), ("B".into(), 1));
    assert_eq!(first("gone.hdf", false), ("C".into(), 1));
}

#[test]
fn the_window_closes_after_a_map_was_shown() {
    let _window = one_window();
    let mut h = harness(App::new(Settings::default()));
    let data = Layers {
        layers: vec![layers::Layer {
            name: "a".into(),
            kind: layers::LayerKind::Lines,
            csv: "row,wkt\n0,\"MULTILINESTRING((0 0, 9 9))\"\n".into(),
            features: 1,
        }],
        ..Layers::default()
    };
    let map = &mut h.state_mut().map;
    map.show("a.hdf".into(), data, Mapper::default(), "", "ft")
        .unwrap();
    h.run_steps(2);
    let root = h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT);
    root.unwrap().events.push(egui::ViewportEvent::Close);
    h.step();
    let output = &h.output().viewport_output[&egui::ViewportId::ROOT];
    assert!(
        !output
            .commands
            .contains(&egui::ViewportCommand::CancelClose),
        "the close button did nothing"
    );
}

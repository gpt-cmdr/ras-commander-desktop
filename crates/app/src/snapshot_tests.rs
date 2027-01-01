use super::tests::{agent_call, one_window, open, small_project};
use super::*;
use serde_json::{Value, json};
use std::fs;

pub(super) fn project(label: &str) -> App {
    let (file, _) = small_project(label);
    let dir = file.parent().unwrap().join("fast-unsteady-runs");
    for name in [
        "turned",
        "metric-grid",
        "two-areas",
        "shifted",
        "failure",
        "sections",
    ] {
        let folder = dir.join(name);
        fs::create_dir_all(&folder).unwrap();
        let failed = name == "failure";
        let started = if name == "turned" {
            1710000000
        } else {
            ras_gui_core::snapshots::now()
        };
        let record = json!({"schema":"test","plan":"p01","input":"M.p01.hdf","engine":"engine",
            "arguments":["--solver","mkl"],"started_unix":started,
            "report":{"producer":"ras-commander-fast-unsteady 9.9.9","engine_report":{"solver":"faer"}},
            "status":if failed{"failed"}else{"written"},
            "message":failed.then_some("Warning: Rust pow/powf used\nWarning: omitted dss_output/dss_file\nFlow did not converge at step 57 in D:\\SecretPlace\\Copies\\example."),
            "output":(!failed).then_some("output.hdf")});
        fs::write(folder.join("run.json"), record.to_string()).unwrap();
        if !failed {
            fs::copy(
                format!("../core/tests/data/{name}.hdf"),
                folder.join("output.hdf"),
            )
            .unwrap();
        } else {
            fs::write(
                folder.join("engine.log"),
                "Step 57\nWater surface did not converge\n",
            )
            .unwrap();
        }
    }
    let mut app = App::new(Settings::default());
    open(&mut app, &file);
    app.set_agent_access(true, &egui::Context::default())
        .unwrap();
    app
}

fn request(app: &App, args: Value) -> std::thread::JoinHandle<Value> {
    let server = app.agent.server.as_ref().unwrap();
    let (url, token) = (server.url(), server.token().to_owned());
    std::thread::spawn(move || agent_call(&url, &token, "snapshot", &args.to_string()))
}

fn success(reply: Value) -> Value {
    assert_eq!(reply["isError"], false, "{}", reply["content"][0]);
    serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn two_requests_without_a_frame_leave_the_view_alone() {
    let _window = one_window();
    let app = project("snapshot-frame");
    let before = (app.selected, app.map.camera(), app.map.layer_names());
    let a = request(&app, json!({"kind":"map","run":"turned"}));
    let b = request(&app, json!({"kind":"run","run":"failure"}));
    let a = success(a.join().unwrap());
    let b = success(b.join().unwrap());
    assert_ne!(a["number"], b["number"]);
    assert_eq!(
        before,
        (app.selected, app.map.camera(), app.map.layer_names())
    );
    assert_eq!(app.map.tile_sources(), 0);
    let fetched = success(
        request(&app, json!({"kind":"get","number":a["number"]}))
            .join()
            .unwrap(),
    );
    assert_eq!(a, fetched);
    let list = success(request(&app, json!({"kind":"list"})).join().unwrap());
    assert_eq!(list["items"].as_array().unwrap().len(), 2);
}

#[test]
fn depth_colour_place_and_value_agree_with_the_independent_grid() {
    let _window = one_window();
    let app = project("snapshot-grids");
    for name in ["turned", "metric-grid", "two-areas", "shifted", "failure"] {
        let reply = request(&app, json!({"kind":"run","run":name}))
            .join()
            .unwrap();
        let data = success(reply.clone());
        assert_eq!(reply["content"][1]["mimeType"], "image/png");
        let bytes = fs::read(data["picture_file"].as_str().unwrap()).unwrap();
        if let Some(dir) = std::env::var_os("RAS_GUI_TEST_PICTURES") {
            fs::write(
                PathBuf::from(&dir).join(format!("snapshot-{name}.png")),
                &bytes,
            )
            .unwrap();
            fs::write(
                PathBuf::from(dir).join(format!("snapshot-{name}.txt")),
                data["text"].as_str().unwrap(),
            )
            .unwrap();
        }
        let text = data["text"].as_str().unwrap();
        for word in [
            "Small storm",
            "p01",
            Solver::Faer.label(),
            Solver::Mkl.label(),
            "9.9.9",
        ] {
            assert!(text.contains(word), "{text}");
        }
        assert_eq!(text.contains("Out of date"), name == "turned", "{text}");
        assert!(!data.to_string().contains("SecretPlace"));
        assert!(!bytes.windows(11).any(|s| s == b"SecretPlace"));
        if name == "failure" {
            assert!(
                text.find("Flow did not converge").unwrap() < text.find("Warning: Rust").unwrap()
                    && text.contains("step 57"),
                "{text}"
            );
            continue;
        }
        assert!(text.contains("Not checked against HEC-RAS on this model"));
        if name == "two-areas" {
            assert_eq!(data["facts"]["map"]["areas"][0]["peak"][1], 0);
            assert_eq!(data["facts"]["map"]["areas"][1]["peak"][1], 19);
            assert!(text.contains("East") && text.contains("West"));
        }
        let pic = tiny_skia::Pixmap::decode_png(&bytes).unwrap();
        let expected = fs::read_to_string(format!("../core/tests/data/{name}.csv")).unwrap();
        for (i, line) in expected.lines().enumerate() {
            let v: Vec<f64> = line.split(',').map(|s| s.parse().unwrap()).collect();
            let pixel = pic.pixel(v[0] as u32, v[1] as u32).unwrap();
            for (value, want) in [pixel.red(), pixel.green(), pixel.blue()]
                .into_iter()
                .zip(&v[3..])
            {
                assert!(
                    value.abs_diff(*want as u8) <= 1,
                    "{name} cell {i}: {pixel:?} {line}"
                );
            }
            if v[2] > 0. {
                let args = json!({"kind":"map","run":name,"place":{"area":if i<20{"West"}else{"East"},"cell":i%20}});
                let detail = success(request(&app, args).join().unwrap());
                let value = detail["facts"]["map"]["value"].as_f64().unwrap();
                assert!((value - v[2]).abs() < 1e-7, "{line} {detail}");
            }
        }
    }
}

#[test]
fn unavailable_places_times_and_results_are_refused() {
    let _window = one_window();
    let app = project("snapshot-kinds");
    for args in [
        json!({"kind":"map","run":"failure"}),
        json!({"kind":"map","plan":"p04"}),
        json!({"kind":"map","run":"turned","place":{"cell":999}}),
        json!({"kind":"map","run":"two-areas","place":{"cell":5}}),
        json!({"kind":"map","run":"turned","time":"12:00"}),
        json!({"kind":"table"}),
        json!({"kind":"difference"}),
        json!({"kind":"card"}),
    ] {
        let reply = request(&app, args).join().unwrap();
        assert_eq!(reply["isError"], true, "{}", reply["content"][0]);
    }
    for args in [
        json!({"kind":"map","run":"turned","quantity":"water_surface"}),
        json!({"kind":"map","run":"turned","quantity":"velocity","place":{"face":5,"area":"West"}}),
        json!({"kind":"map","run":"metric-grid","place":{"position":[25,25]}}),
        json!({"kind":"map","run":"sections","place":{"river":"River","reach":"Upper","station":"100"}}),
    ] {
        success(request(&app, args).join().unwrap());
    }
}

fn run_and_fetch(app: &mut App, ctx: &egui::Context, engine: Engine) {
    let p = app.project.as_ref().unwrap();
    let dir = p.dir().to_owned();
    let row = &p.plans[1];
    let Input::Ready {
        path, companions, ..
    } = &row.input
    else {
        panic!("no input")
    };
    let req = Request {
        engine,
        input: path.clone(),
        companions: companions.clone(),
        runs_dir: p.runs_dir(),
        notes: app.settings.attempts(),
        plan: row.number.clone(),
        choice: Choice::default(),
        threads: 1,
        progress: true,
        reports: None,
        looked_at: None,
        approved: None,
    };
    super::tests::does(&dir, "02", "snapshot");
    let before = (app.selected, app.map.camera(), app.map.layer_names());
    app.enqueue([req], &[], &native::Texts::default(), false, ctx);
    let map = request(app, json!({"kind":"map","run":"turned"}));
    let run = request(app, json!({"kind":"run","plan":"p02"}));
    assert_eq!(success(map.join().unwrap())["facts"]["run"], "turned");
    assert_eq!(
        success(run.join().unwrap())["facts"]["outcome"],
        "The run is in progress."
    );
    let start = Instant::now();
    loop {
        let folder = fs::read_dir(dir.join("fast-unsteady-runs"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.join("results.partial").exists());
        if let Some(path) = folder {
            fs::write(path.join("go"), "finish").unwrap();
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(25),
            "the stand-in did not start"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    while !app.running[0].run.is_done() {
        assert!(start.elapsed() < Duration::from_secs(45));
        std::thread::sleep(Duration::from_millis(50));
    }
    let list = success(request(app, json!({"kind":"list"})).join().unwrap());
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 3, "{list}");
    let latest = success(
        request(app, json!({"kind":"get","number":items[0]["number"]}))
            .join()
            .unwrap(),
    );
    assert_eq!(latest["facts"]["plan"], "p02");
    assert_eq!(latest["facts"]["map"]["count"], 16);
    assert_eq!(
        before,
        (app.selected, app.map.camera(), app.map.layer_names())
    );
}

#[test]
fn a_finished_job_is_available_without_polling_the_window() {
    let _window = one_window();
    let mut app = project("snapshot-finished");
    let (_, engine) = small_project("snapshot-engine");
    run_and_fetch(&mut app, &egui::Context::default(), engine);
}

#[cfg(windows)]
#[test]
fn minimised_from_the_first_call_through_the_automatic_picture() {
    use winit::platform::windows::EventLoopBuilderExtWindows as _;
    let _window = one_window();
    struct Probe {
        app: App,
        engine: Option<Engine>,
        start: Instant,
        frames: usize,
    }
    impl eframe::App for Probe {
        fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
            assert!(self.start.elapsed() < Duration::from_secs(90));
            if self.engine.is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if ctx.input(|i| i.viewport().minimized == Some(true)) {
                // Deliberately do not call App::logic or App::ui while the requests run.
                run_and_fetch(&mut self.app, ctx, self.engine.take().unwrap());
                assert!(ctx.input(|i| i.viewport().minimized == Some(true)));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
            self.frames += 1;
            if self.frames == 3 {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
    }
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(|b| {
            b.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Snapshot test",
        options,
        Box::new(|_| {
            let (_, engine) = small_project("snapshot-mini-engine");
            Ok(Box::new(Probe {
                app: project("snapshot-mini"),
                engine: Some(engine),
                start: Instant::now(),
                frames: 0,
            }))
        }),
    )
    .unwrap();
}

#[test]
fn a_second_window_can_answer_and_take_over_without_reusing_a_number() {
    let _window = one_window();
    let first = project("snapshot-read-only");
    let p = first.project.as_ref().unwrap();
    let ask = |app: &App| {
        success(
            request(app, json!({"kind":"run","run":"turned"}))
                .join()
                .unwrap(),
        )
    };
    let old = ask(&first);
    let mut second = App::new(Settings::default());
    open(&mut second, &p.path);
    second
        .set_agent_access(true, &egui::Context::default())
        .unwrap();
    let changed_first = ask(&first);
    let unsaved = ask(&second);
    assert_ne!(unsaved["number"], changed_first["number"]);
    assert!(unsaved["text"].as_str().unwrap().contains("not saved"));
    assert!(unsaved["picture_file"].is_null() && unsaved["text_file"].is_null());
    let result = p.runs_dir().join("turned/output.hdf");
    fs::copy("../core/tests/data/shifted.hdf", result).unwrap();
    let changed = ask(&first);
    assert_ne!(old["number"], changed["number"]);
    assert_ne!(old["facts"]["map"]["at"], changed["facts"]["map"]["at"]);
    assert!(
        !changed["text"]
            .as_str()
            .unwrap()
            .contains("results file has changed")
    );
    let before = success(
        request(&first, json!({"kind":"list","before":changed["number"]}))
            .join()
            .unwrap(),
    );
    assert_eq!(before["items"].as_array().unwrap().len(), 2);
    assert_eq!(before["items"][1]["number"], old["number"]);
    assert_eq!(first.agent.snapshots.state()["count"], 3);
    drop(first);
    let next = ask(&second);
    assert_eq!(next["number"], 4, "{next}");
    assert!(next["text_file"].is_string());
}

#[test]
fn a_million_cells_after_the_results_are_read() {
    use ras_gui_core::{
        layers::{Column, Shapes},
        snapshots::{Facts, Map},
    };
    let mut map = Map::read(
        std::path::Path::new("../core/tests/data/metric-grid.hdf"),
        &Default::default(),
    )
    .unwrap();
    let mut mesh = Shapes::default();
    let mut depth = Vec::with_capacity(1_000_000);
    for row in 0..1000 {
        for col in 0..1000 {
            let (x, y) = (col as f64, row as f64);
            mesh.push([[[x, y], [x, y + 1.], [x + 1., y + 1.], [x + 1., y], [x, y]]]);
            depth.push(Some((x + y) / 500.));
        }
    }
    map.layer.shapes = mesh;
    map.layer.columns[map.field].1 = Column::Number(depth);
    map.facts.centre = [500., 500.];
    map.facts.scale = 0.6;
    map.facts.peak = 3.996;
    map.facts.low = 0.;
    map.facts.at = "cell 999999".into();
    map.facts.count = 1_000_000;
    map.facts.dry = 0;
    map.marker.clear();
    map.dry = vec![false; 1_000_000];
    let start = Instant::now();
    map.pixels = Map::raster(&map.layer, map.facts.centre, map.facts.scale);
    let png = snapshot_picture::draw(&mut Facts::default(), Some(&mut map)).unwrap();
    let elapsed = start.elapsed();
    let output = tiny_skia::Pixmap::decode_png(&png).unwrap();
    assert_ne!(output.pixel(150, 870), output.pixel(650, 370));
    if let Some(dir) = std::env::var_os("RAS_GUI_TEST_PICTURES") {
        fs::write(
            PathBuf::from(dir).join("million.txt"),
            format!("Drawing and encoding 1,000,000 cells took {elapsed:?}."),
        )
        .unwrap();
    }
}

#[test]
fn hec_ras_keeps_the_question_and_the_failure_without_an_agent() {
    let _window = one_window();
    let (mut app, dir) = super::tests::with_hec_ras("snapshot-question");
    let prj = dir.join("M.prj");
    let plans = fs::read_to_string(&prj).unwrap();
    fs::write(&prj, plans + "Plan File=p08\n").unwrap();
    let plan = fs::read_to_string(dir.join("M.p04")).unwrap();
    fs::write(dir.join("M.p08"), plan.replace("04", "08")).unwrap();
    open(&mut app, &prj);
    let ctx = egui::Context::default();
    let index = app
        .project
        .as_ref()
        .unwrap()
        .plans
        .iter()
        .position(|p| p.number == "p08")
        .unwrap();
    app.run_in_hec_ras(&[index], &ctx);
    let start = Instant::now();
    while app.make.working() {
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(20));
        app.poll(&ctx);
    }
    assert!(app.agent.server.is_none());
    app.set_agent_access(true, &ctx).unwrap();
    let list = success(request(&app, json!({"kind":"list"})).join().unwrap());
    assert_eq!(list["items"].as_array().unwrap().len(), 2, "{list}");
    let get = |n| {
        success(
            request(&app, json!({"kind":"get","number":n}))
                .join()
                .unwrap(),
        )
    };
    let waiting = get(1);
    assert_eq!(waiting["facts"]["solver"], "HEC-RAS");
    assert!(waiting["text"].as_str().unwrap().contains("Which one?"));
    let end = get(2);
    assert_eq!(end["facts"]["outcome"], "The run failed.", "{end}");
    assert_eq!(end["facts"]["plan"], "p08");
    drop(app);
    crate::tests::remove(dir);
}

#[test]
fn a_settled_record_reaches_the_snapshot_worker() {
    let _window = one_window();
    let mut app = project("snapshot-settled");
    let mut settled = app
        .runs
        .iter()
        .find(|r| r.folder.ends_with("failure"))
        .unwrap()
        .clone();
    settled.message = Some("The solver failed at step 57.".into());
    app.settling = Some(Job::Ready(vec![settled]));
    app.poll(&egui::Context::default());
    let data = success(
        request(&app, json!({"kind":"run","run":"failure"}))
            .join()
            .unwrap(),
    );
    assert_eq!(data["facts"]["reason"], "The solver failed at step 57.");
    assert_eq!(app.agent.snapshots.state()["count"], 1);
}
#[test]
fn the_latest_hec_ras_output_is_not_compared_to_the_first_snapshot() {
    let _window = one_window();
    let (prj, _) = small_project("snapshot-new-native");
    let result = prj.with_extension("p04.hdf");
    let mut app = App::new(Settings::default());
    for name in ["turned", "shifted"] {
        fs::copy(format!("../core/tests/data/{name}.hdf"), &result).unwrap();
        fs::File::options()
            .write(true)
            .open(&result)
            .unwrap()
            .set_modified(std::time::SystemTime::now())
            .unwrap();
        open(&mut app, &prj);
        app.set_agent_access(true, &egui::Context::default())
            .unwrap();
        let data = success(
            request(&app, json!({"kind":"map","plan":"p04"}))
                .join()
                .unwrap(),
        );
        assert!(
            !data["text"].as_str().unwrap().contains("Out of date"),
            "{data}"
        );
    }
}

#[test]
fn the_marker_keeps_the_section_colour_and_missing_is_not_grey() {
    use ras_gui_core::snapshots::{Facts, Map, Request};
    for (file, args, label) in [
        ("sections", json!({}), "section-peak"),
        (
            "sections",
            json!({"place":{"river":"River","reach":"Upper","station":"100"}}),
            "section-focus",
        ),
        ("missing", json!({}), "dry-and-missing"),
        ("metric-grid", json!({"place":{"cell":19}}), "visible-edge"),
        (
            "turned",
            json!({"quantity":"velocity","place":{"face":5}}),
            "velocity-face",
        ),
    ] {
        let path = PathBuf::from(format!("../core/tests/data/{file}.hdf"));
        let mut map = Map::read(&path, &Request::parse(args).unwrap()).unwrap();
        let mut f = Facts {
            plan: "p01".into(),
            project: "Small".into(),
            title: "Rain".into(),
            run: label.into(),
            solver: Solver::Faer.label().into(),
            version: "0.7.0".into(),
            number: Some(4),
            started: "2026-01-01 15:00 UTC".into(),
            made: "2026-01-01 16:00 UTC".into(),
            notes: vec!["Not checked against HEC-RAS on this model".into()],
            ..Default::default()
        };
        if file == "missing" {
            f.title = "Rain 東京".into();
            f.notes
                .insert(0, "Cross sections are left out of the cell map.".into());
            f.notes.extend(vec!["For testing only, not shown to match HEC-RAS. A structure in this plan breaches.".into();8]);
        }
        let png = snapshot_picture::draw(&mut f, Some(&mut map)).unwrap();
        let pic = tiny_skia::Pixmap::decode_png(&png).unwrap();
        let has = |ink: [u8; 4]| pic.data().as_chunks::<4>().0.contains(&ink);
        if file == "missing" {
            assert!(has([242, 149, 190, 255]) && has([226, 232, 236, 255]));
            assert!(
                !f.text()
                    .contains("Some letters can't be shown here. The text has them.")
            );
        }
        if file == "sections" {
            assert!(has([255, 195, 43, 255]));
            let y = if label == "section-focus" { 620 } else { 444 };
            assert_ne!(pic.pixel(400, y).unwrap(), pic.pixel(400, y + 5).unwrap());
            assert_ne!(pic.pixel(400, y).unwrap(), pic.pixel(400, y + 20).unwrap());
        }
        if let Some(dir) = std::env::var_os("RAS_GUI_TEST_PICTURES") {
            let file = PathBuf::from(dir).join(format!("snapshot-{label}"));
            fs::write(file.with_extension("png"), png).unwrap();
            fs::write(file.with_extension("txt"), f.text()).unwrap();
        }
    }
}

#[test]
fn no_empty_quotes_when_only_the_log_explains_a_failure() {
    let mut facts = ras_gui_core::snapshots::Facts {
        outcome: "The run failed.".into(),
        lines: vec!["Step 57".into()],
        ..Default::default()
    };
    let png = snapshot_picture::draw(&mut facts, None).unwrap();
    let pic = tiny_skia::Pixmap::decode_png(&png).unwrap();
    assert!((262..298).all(|y| (36..96).all(|x| pic.pixel(x, y).unwrap().red() == 255)));
}

#[test]
fn a_failure_leads_with_the_last_error() {
    let _window = one_window();
    let app = project("snapshot-error-first");
    let data = success(
        request(&app, json!({"kind":"run","run":"failure"}))
            .join()
            .unwrap(),
    );
    let reason = data["facts"]["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("Flow did not converge at step 57"),
        "{reason}"
    );
    let text = data["text"].as_str().unwrap();
    assert!(text.find("Flow did not converge").unwrap() < text.find("Warning: Rust").unwrap());
}

//! Runs, their results and the plans they belong to.

use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ras_gui_core::commands::{Command, StartRun};
use ras_gui_core::layers::Layers;
use ras_gui_core::mapper::Mapper;
use ras_gui_core::native::{Texts, Tools};
use ras_gui_core::turns;
use rustgis_engine::geom::Extent;
use serde_json::json;
use std::sync::Arc;
use std::sync::mpsc::Sender;

/// Writes an earlier run of a plan, whose input was written at `read`, and returns its results.
pub(super) fn earlier(prj: &Path, plan: &str, name: &str, status: &str, read: u64) -> PathBuf {
    let dir = prj.parent().unwrap();
    let folder = dir.join("fast-unsteady-runs").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let results = folder.join(format!("M.{plan}.hdf"));
    std::fs::write(&results, "results").unwrap();
    let record = json!({
        "schema": "ras-fast-gui-run/v1", "plan": plan, "engine": "engine",
        "input": dir.join(format!("M.{plan}.tmp.hdf")), "input_written_ms": read,
        "output": (status == "written").then_some(&results), "status": status,
        "message": "It was refused.", "arguments": ["--solver", "faer"], "started_unix": 1,
        "wall_seconds": 1.0, "report": {}
    });
    std::fs::write(folder.join("run.json"), record.to_string()).unwrap();
    results
}

/// When a plan's input was written.
pub(super) fn input_of(prj: &Path, plan: &str) -> u64 {
    engine::written_ms(&prj.with_file_name(format!("M.{plan}.tmp.hdf"))).unwrap()
}

type Drawn = Result<Prepared, String>;

/// Stands in for the reading of the file that the map is about to show.
fn hold_map(app: &mut App) -> Sender<Drawn> {
    let (send, receive) = channel();
    app.map_job.as_mut().expect("nothing is read for the map").1 = Job::Working(receive);
    send
}

fn drawn(app: &App) -> Drawn {
    drawn_from(reading(app))
}

fn drawn_from(file: &Path) -> Drawn {
    let line = line_layer("Cross sections", &[[0.0, 0.0], [100.0, 50.0]]);
    drawn_with(file, vec![line])
}

fn drawn_with(file: &Path, layers: Vec<layers::Layer>) -> Drawn {
    let layers = Layers {
        layers,
        ..Layers::default()
    };
    let mapper = Mapper::default();
    map::make(file, Some(layers), mapper, wish("", "ft"))
}

fn reading(app: &App) -> &Path {
    &app.map_job.as_ref().unwrap().0
}

pub(super) fn choose(h: &mut Harness<'static, App>, plan: usize) {
    let ctx = h.ctx.clone();
    h.state_mut().select(plan, &ctx);
}

fn check_comparison_note(in_results: bool) {
    let _window = one_window();
    let (prj, _) = small_project("comparison-notes");
    let output = earlier(&prj, "p01", "p01-faer", "written", input_of(&prj, "p01"));
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/data");
    let placeholder = data.join("mesh-2d-placeholder.hdf");
    let comparison = results::compare(&placeholder, &data.join("mesh-2d-no-xs.hdf")).unwrap();
    let note = "2 cross sections in the results are not in this model, so they are left out.";
    let mut app = App::new(Settings::default());
    app.engine = None;
    open(&mut app, &prj);
    assert!(app.project.is_some(), "{:?}", app.error());
    app.compared
        .insert(output.clone(), Job::Ready(Ok(comparison.clone())));
    app.viewed = Some(Viewed {
        path: output,
        summary: Job::Ready(Ok(Summary::default())),
        reference: Some(("reference".into(), placeholder)),
        comparison: Some(Job::Ready(Ok(comparison))),
    });
    app.below = Some(Tab::Results);
    assert!(!app.runs.is_empty(), "no runs: {:?}", app.error());
    assert!(matches!(
        app.verdict(&app.runs[0].output.clone().unwrap()),
        plans::Verdict::Matches(..)
    ));
    let mut h = harness(app);
    h.run_steps(5);
    if in_results {
        h.get_by_label(note);
    } else {
        h.state_mut().below = None;
        h.run_steps(5);
        h.get_by_label("Small storm Matches").hover();
        h.run_steps(20);
        h.get_by_label_contains(note);
    }
    drop(h);
    remove(prj.parent().unwrap());
}

/// The project's text says feet. What its result files say counts: 0.005 ft is a match, 0.005 m not.
#[test]
fn a_difference_is_judged_in_the_unit_of_the_files() {
    let (prj, _) = small_project("other-unit");
    let output = earlier(&prj, "p01", "p01-faer", "written", input_of(&prj, "p01"));
    let mut app = App::new(Settings::default());
    app.engine = None;
    open(&mut app, &prj);
    assert_eq!(app.project.as_ref().unwrap().length_unit(), "ft");
    let row = results::Difference {
        name: "Area".into(),
        elements: 3,
        identical: 2,
        largest: 0.005,
        at: "cell 1".into(),
    };
    for (unit, matches) in [("ft", true), ("m", false)] {
        let comparison = results::Comparison {
            unit,
            rows: vec![row.clone()],
            notes: Vec::new(),
        };
        app.compared
            .insert(output.clone(), Job::Ready(Ok(comparison)));
        let verdict = app.verdict(&output);
        assert_eq!(matches!(verdict, plans::Verdict::Matches(..)), matches);
        assert_eq!(matches!(verdict, plans::Verdict::Differs(..)), !matches);
    }
    remove(prj.parent().unwrap());
}

#[test]
fn comparison_note_appears_in_results() {
    check_comparison_note(true);
}

#[test]
fn comparison_note_appears_in_plan_verdict() {
    check_comparison_note(false);
}

#[test]
fn the_map_and_the_results_say_whose_they_are() {
    let _window = one_window();
    let (prj, _) = small_project("whose");
    let of_p01 = earlier(&prj, "p01", "p01-faer", "written", input_of(&prj, "p01"));
    let mut app = App::new(Settings::default());
    app.engine = None;
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.state_mut().notices.clear();
    h.state_mut().below = Some(Tab::Runs);
    h.run_steps(3);
    assert_eq!(h.state().plan().unwrap().number, "p02");

    // The run is of another plan than the selected one, which is selected with it.
    h.state_mut().hold_maps = true;
    press(&mut h, "Show on map");
    assert_eq!(h.state().plan().unwrap().number, "p01");
    assert_eq!(reading(h.state()), of_p01);
    let send = hold_map(h.state_mut());
    send.send(drawn(h.state())).unwrap();
    wait_for_map(&mut h);
    h.get_by_label("Small storm: p01-faer");
    press(&mut h, "View results");
    h.run_steps(3);
    assert_eq!(h.get_all_by_label("Small storm: p01-faer").count(), 2);
    picture(&mut h, "a run on the map");

    // Until the next plan is read, the map is still that of the plan before, and says so.
    choose(&mut h, 2);
    let send = hold_map(h.state_mut());
    h.run_steps(3);
    assert!(h.state().viewed.is_none());
    assert!(h.state().of_another_plan(&of_p01));
    h.get_by_label("Small storm: p01-faer");
    picture(&mut h, "the map before is veiled");
    // What the first of two quick changes reads never arrives.
    choose(&mut h, 1);
    assert!(send.send(drawn(h.state())).is_err());

    // A plan that cannot be drawn does not keep the map of the one before.
    let send = hold_map(h.state_mut());
    send.send(Err("No layers.".into())).unwrap_or_default();
    h.run_steps(3);
    assert_eq!(h.state().map.shown, None);
    h.get_by_label("This plan could not be drawn: No layers.");
    assert_eq!(h.state().error(), Some("No layers."));
    // That is about this plan only.
    choose(&mut h, 3);
    h.run_steps(3);
    assert_eq!(h.state().error(), None);
    h.get_by_label("There is no map for this plan yet.");
    remove(prj.parent().unwrap());
}

#[test]
fn an_agent_gets_the_map_it_asked_for_or_none() {
    let _window = one_window();
    let (prj, _) = small_project("agentmap");
    let of_p01 = earlier(&prj, "p01", "p01-faer", "written", input_of(&prj, "p01"));
    let mut app = App::new(Settings::default());
    app.engine = None;
    open(&mut app, &prj);
    app.set_agent_access(true, &egui::Context::default())
        .unwrap();
    let mut h = harness(app);
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.state_mut().hold_maps = true;
    let run = r#"{"run":"p01-faer"}"#;
    let ask = |h: &mut Harness<'static, App>| {
        let mut done = false;
        let answer = call_while(h, "view_map", run, |h| {
            if !done && h.state().map_job.is_some() {
                done = true;
                assert_eq!(h.state().plan().unwrap().number, "p01");
                assert_eq!(reading(h.state()), of_p01);
                let send = hold_map(h.state_mut());
                send.send(drawn(h.state())).unwrap();
            }
        });
        assert!(done);
        answer
    };
    let answer = ask(&mut h);
    let (text, error) = said(&answer);
    let shown: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(!error, "{text}");
    assert_eq!(
        (&shown["plan"], &shown["is"]),
        (&json!("p01"), &json!("p01-faer"))
    );
    // Its picture shows the whole model, wherever the user is on the map, and they stay there.
    let whole = answer["content"][1]["data"].clone();
    assert!(whole.as_str().unwrap().len() > 1000);
    h.run_steps(10);
    let before = h.state().map.camera();
    let [west, south, east, north] = h.state().map.extent();
    let near = Extent {
        min_x: west,
        min_y: south,
        max_x: west + (east - west) / 9.0,
        max_y: south + (north - south) / 9.0,
    };
    h.state_mut().map.zoom(near).unwrap();
    let there = h.state().map.camera();
    assert_ne!(there, before);
    let again = ask(&mut h);
    assert_eq!(again["content"][1]["data"], whole);
    h.run_steps(10);
    assert_eq!(h.state().map.camera(), there);
    // Also when the file is read again before the map has settled from the time before.
    for _ in 0..3 {
        let map = &mut h.state_mut().map;
        map.show(of_p01.clone(), drawn_from(&of_p01).unwrap())
            .unwrap();
        h.step();
    }
    h.run_steps(10);
    assert_eq!(h.state().map.camera(), there);

    // The user goes to a plan with nothing to draw before the map is there.
    let mut done = false;
    let answer = call_while(&mut h, "view_map", run, |h| {
        if !done && h.state().map_job.is_some() {
            done = true;
            h.state_mut().hold_maps = false;
            choose(h, 3);
        }
    });
    let (text, error) = said(&answer);
    assert!(error && text.contains("something else"), "{text}");
    drop(h);
    remove(prj.parent().unwrap());
}

#[test]
fn an_agent_is_told_why_it_gets_no_picture() {
    let _window = one_window();
    let (prj, _) = small_project("agentnomap");
    let of_p01 = earlier(&prj, "p01", "p01-faer", "written", input_of(&prj, "p01"));
    let mut app = App::new(Settings::default());
    app.engine = None;
    open(&mut app, &prj);
    app.set_agent_access(true, &egui::Context::default())
        .unwrap();
    let mut h = harness(app);
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.state_mut().hold_maps = true;
    let run = r#"{"run":"p01-faer"}"#;
    let server = h.state().agent.server.as_ref().unwrap();
    let (url, token) = (server.url(), server.token().to_owned());

    // A second one asks before the first has its picture.
    let first = std::thread::spawn(move || agent_call(&url, &token, "view_map", run));
    wait(&mut h, "the first request", |a| a.map_job.is_some());
    let mut sent = false;
    let answer = call_while(&mut h, "view_map", run, |h| {
        if !sent && first.is_finished() {
            sent = true;
            let send = hold_map(h.state_mut());
            send.send(drawn(h.state())).unwrap();
        }
    });
    let (text, error) = said(&first.join().unwrap());
    assert!(
        error && text.contains("another map was asked for"),
        "{text}"
    );
    let (text, error) = said(&answer);
    assert!(!error, "{text}");
    let shown: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(shown["layers"], json!(["Cross sections"]));

    // One picture is drawn at a time, and a drawing that breaks down is no silence.
    let show = |h: &mut Harness<'static, App>| {
        let send = hold_map(h.state_mut());
        send.send(drawn_from(&of_p01)).unwrap();
    };
    let busy = h.state().agent.drawing.clone();
    wait(&mut h, "the picture", |a| {
        !a.agent.drawing.load(Ordering::Relaxed)
    });
    busy.store(true, Ordering::Relaxed);
    let (mut sent, mut frames) = (false, 0);
    let answer = call_while(&mut h, "view_map", run, |h| {
        if !sent && h.state().map_job.is_some() {
            sent = true;
            show(h);
        }
        if sent && h.state().map_job.is_none() {
            frames += 1;
            if frames == 30 {
                busy.store(false, Ordering::Relaxed);
            }
        }
    });
    assert!(frames >= 30 && !said(&answer).1, "{frames}");
    assert!(
        agent::drawn(|| panic!("on purpose"))
            .unwrap_err()
            .contains("broke down")
    );

    // Nothing of the run shows: a picture of the empty map would pass for the run's.
    let ask = |h: &mut Harness<'static, App>, layers: &dyn Fn() -> Vec<layers::Layer>| {
        let mut sent = false;
        let answer = call_while(h, "view_map", run, |h| {
            if !sent && h.state().map_job.is_some() {
                sent = true;
                let send = hold_map(h.state_mut());
                send.send(drawn_with(&of_p01, layers())).unwrap();
            }
        });
        said(&answer)
    };
    let line = || vec![line_layer("Cross sections", &[[0.0, 0.0], [100.0, 50.0]])];
    let i = h.state().map.row("Cross sections");
    h.state_mut().map.turn(i, false);
    let (text, error) = ask(&mut h, &line);
    assert!(error && text.contains("switched off"), "{text}");
    h.state_mut().map.turn(i, true);
    h.state_mut().map.see_through(i, 100);
    let (text, error) = ask(&mut h, &line);
    assert!(error && text.contains("can be seen"), "{text}");
    h.state_mut().map.see_through(i, 99);
    let (text, error) = ask(&mut h, &line);
    assert!(!error, "{text}");
    // Cells that are too fine to be drawn with the whole model in view.
    let cells = |side: f64, columns: Vec<(String, layers::Column)>| {
        let mut shapes = layers::Shapes::default();
        for i in 0..1000 {
            let at = f64::from(i);
            shapes.push([[
                [at, at],
                [at + side, at],
                [at + side, at + side],
                [at, at + side],
            ]]);
        }
        vec![layers::Layer {
            name: "Cell Faces".into(),
            kind: layers::LayerKind::Cells,
            columns,
            shapes,
        }]
    };
    let (text, error) = ask(&mut h, &|| cells(0.1, vec![]));
    assert!(error && text.contains("can be seen"), "{text}");
    let i = h.state().map.row("Cell Faces");
    assert!(h.state().map.too_small(i));
    h.state_mut().map.turn(i, false);
    let depths = || {
        let depths = layers::Column::Number(vec![Some(2.0); 1000]);
        cells(1.0, vec![("max_depth".into(), depths)])
    };
    let (text, error) = ask(&mut h, &depths);
    assert!(!error, "{text}");
    let shown: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(shown["layers"], json!(["Depth (Max)"]));
    assert_eq!(shown["drawn_around_it"], json!([]));
    assert_eq!(shown["left_out"], json!([]));
    assert_eq!(shown["layer_notes"], json!([]));
    assert_eq!(shown["max_depth_classes"][0]["layer"], "Depth (Max)");
    drop(h);
    remove(prj.parent().unwrap());
}

#[test]
fn an_agent_is_told_why_a_solver_does_not_fit_a_plan() {
    let _window = one_window();
    let (prj, engine) = small_project("agentsolvers");
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    app.set_agent_access(true, &egui::Context::default())
        .unwrap();
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let (state, _) = said(&call_while(&mut h, "project_state", "{}", |_| ()));
    let state: serde_json::Value = serde_json::from_str(&state).unwrap();
    let of = |name: &str| {
        let mut all = state["solvers"].as_array().unwrap().iter();
        all.find(|s| s["solver"] == name).unwrap()
    };
    assert_eq!(of("faer")["can_run"], true);
    assert_eq!(of("amg")["can_run"], false);
    assert_eq!(of("amg")["refuses"], json!(["Only for 2D flow areas"]));
    drop(h);
    remove(prj.parent().unwrap());
}

#[test]
fn a_run_of_an_earlier_input_is_not_the_answer_for_the_present_one() {
    let _window = one_window();
    let (prj, _) = small_project("ages");
    let hour = 3_600_000;
    // Before the plan was edited, after that but of other files, and a refusal of other files.
    earlier(&prj, "p01", "p01-faer", "written", 1);
    let later = input_of(&prj, "p02") + hour;
    let of_p02 = earlier(&prj, "p02", "p02-faer", "written", later);
    earlier(&prj, "p03", "p03-faer", "refused", 1);
    let mut app = App::new(Settings::default());
    app.engine = None;
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.state_mut().notices.clear();
    h.state_mut().below = Some(Tab::Runs);
    h.run_steps(3);
    let row = |h: &Harness<'static, App>, title: &str, word: &str| {
        let rows = h.query_all_by_label_contains(title);
        let texts: Vec<_> = rows.filter_map(|r| r.accesskit_node().label()).collect();
        assert!(texts.iter().any(|t| t.ends_with(word)), "{texts:?}");
    };
    row(&h, "Small storm", "Edited since run");
    row(&h, "Large storm", "Done");
    row(&h, "Large storm after", "Prepared");
    let edited = "The plan was edited after this run";
    assert_eq!(
        h.query_all_by_label_contains(edited).count(),
        2,
        "p01 and p03"
    );
    assert!(
        h.query_all_by_label_contains("made again after this run")
            .count()
            > 1
    );
    picture(&mut h, "earlier runs");

    // Results that could not be compared are no plain success.
    let why = "2D flow area A has 9 cells in one and 8 in the other";
    let job = Job::Ready(Err(why.to_owned()));
    h.state_mut().compared.insert(of_p02, job);
    h.run_steps(3);
    row(&h, "Large storm", "Done, not compared");
    assert!(h.query_by_label_contains(why).is_some());
    remove(prj.parent().unwrap());
}

#[test]
fn a_run_reads_the_input_that_was_looked_at() {
    let _window = one_window();
    let (prj, engine) = small_project("lookedat");
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let app = h.state_mut();
    let mut key = app.key().unwrap();
    assert!(
        app.request(app.selected, app.solver, 1, false, &key, None)
            .is_some()
    );
    key.input = prj.with_file_name("M.p02.earlier.hdf");
    assert!(
        app.request(app.selected, app.solver, 1, false, &key, None)
            .is_none()
    );
    drop(h);
    remove(prj.parent().unwrap());
}

#[test]
fn a_few_looks_go_at_once_and_none_for_plans_gone_past() {
    let _window = one_window();
    let (prj, engine) = small_project("looks");
    let noting = prj.with_file_name(format!("noting{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&engine.exe, &noting).unwrap();
    let looks = || std::fs::read_to_string(prj.with_file_name("looks.txt")).unwrap_or_default();
    // Others look at plans, as many as may.
    let count = Arc::new(());
    let held = || turns::LOOKS.turn(false, &Arc::downgrade(&count)).unwrap();
    let mut held: Vec<_> = (0..turns::LOOKS.at_once).map(|_| held()).collect();

    let mut app = App::new(Settings::default());
    app.engine = Some(Engine::new(noting));
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "engine", |a| a.description().is_some());
    for plan in [0, 2, 1] {
        choose(&mut h, plan);
        // Poll once to give up the previous look, with all the turns still held.
        h.step();
        let app = h.state();
        assert!(app.checks.contains_key(&app.key().unwrap()));
        assert_eq!(app.checks.len(), 1, "a plan gone past still waits");
    }
    h.state_mut().ticked = ["p01".to_owned()].into();
    // What the map says moves the button.
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.run_steps(2);
    press(&mut h, "Run 1 ticked plan");
    assert!(h.state().before.is_some(), "the run was not asked for");
    // The look for the run gets in line on a thread of its own, late on a busy computer.
    wait(&mut h, "the look in line", |_| turns::LOOKS.first() > 0);
    assert_eq!(looks(), "", "more looks go than may");
    held.pop();
    wait(&mut h, "looks and the run", |a| {
        checked(a) && a.before.is_none() && !a.busy()
    });
    let app = h.state();
    let key = app.key().unwrap();
    assert_eq!(key.input, prj.with_file_name("M.p02.tmp.hdf"));
    for (solver, said) in app.answers(&key).unwrap() {
        assert!(said.is_ok(), "{solver:?}: {said:?}");
    }
    // Every writer must be done before the log is read.
    super::early_tests::looked(&mut h);
    let looks = looks();
    // The one before a run goes first, and a 2D solver is not asked about a 1D plan.
    let of_prepared = looks.lines().filter(|l| !l.ends_with(" early"));
    let looks: Vec<&str> = of_prepared.collect();
    assert_eq!(looks, ["M.p01.tmp.hdf faer", "M.p02.tmp.hdf faer"]);
    drop(h);
    remove(prj.parent().unwrap());
}

#[test]
fn the_list_says_what_the_engine_said_and_nothing_before_that() {
    let _window = one_window();
    let (prj, engine) = small_project("said");
    let dir = prj.parent().unwrap().to_owned();
    does(&dir, "01", "refuse");
    does(&dir, "03", "breach");
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.run_steps(3);
    h.get_by_label("Large storm Ready");
    h.get_by_label("Small storm Prepared");
    h.get_by_label("Large storm after Prepared");
    assert!(h.state().looks.is_empty(), "nobody has asked about others");
    picture(&mut h, "nobody has asked");

    press(&mut h, "All");
    press(&mut h, "Tick Never computed");
    let known = |a: &App| a.looks.values().filter(|l| l.job.ready().is_some()).count();
    wait(&mut h, "looks at the ticked plans", |a| known(a) == 2);
    h.run_steps(3);
    h.get_by_label("Small storm Can't run");
    h.get_by_label("Large storm Ready");
    h.get_by_label("Large storm after Needs permission");
    picture(&mut h, "what the engine said");
    // HEC-RAS needs nobody's word for it.
    h.state_mut().hec_ras = true;
    h.run_steps(3);
    h.get_by_label("Small storm Ready");
    h.state_mut().hec_ras = false;

    // What was found before a run stays known when nothing is run.
    h.state_mut().looks.clear();
    press(&mut h, "Run 3 ticked plans");
    wait(&mut h, "question", |a| a.question().is_some());
    press(&mut h, "Cancel");
    h.run_steps(3);
    h.get_by_label("Small storm Can't run");
    drop(h);
    remove(&dir);
}

/// The small project with more prepared plans than may be looked at at once, and how many more.
pub(super) fn many_plans(name: &str) -> (PathBuf, Engine, usize) {
    let (prj, engine) = small_project(name);
    let dir = prj.parent().unwrap().to_owned();
    let mut listed = std::fs::read_to_string(&prj).unwrap();
    let plan = std::fs::read_to_string(dir.join("M.p02")).unwrap();
    let more = 4 + turns::LOOKS.at_once;
    for n in (11..11 + more).map(|n| n.to_string()) {
        listed += &format!("Plan File=p{n}\n");
        std::fs::write(dir.join(format!("M.p{n}")), &plan).unwrap();
        std::fs::write(dir.join(format!("M.b{n}")), prepared::boundary(&n)).unwrap();
        does(&dir, &n, "ok");
    }
    std::fs::write(&prj, listed).unwrap();
    (prj, engine, more)
}

#[test]
fn of_many_ticked_plans_a_few_are_looked_at_at_once() {
    let _window = one_window();
    let (prj, engine, more) = many_plans("many-looks");
    let dir = prj.parent().unwrap().to_owned();
    let line = &turns::LOOKS;
    let count = Arc::new(());
    let held = (0..line.at_once).map(|_| line.turn(false, &Arc::downgrade(&count)).unwrap());
    let held: Vec<_> = held.collect();
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "engine", |a| a.description().is_some());
    press(&mut h, "All");
    h.run_steps(5);
    assert_eq!(
        h.state().looks.len(),
        line.at_once,
        "threads that only wait"
    );
    drop(held);
    // One after the other all get their turn. The selected plan has a look of its own.
    let known = |a: &App| a.looks.values().filter(|l| l.job.ready().is_some()).count();
    wait(&mut h, "all looks", |a| known(a) == 2 + more);
    drop(h);
    remove(&dir);
}

#[test]
fn a_map_nobody_waits_for_any_more_is_not_read() {
    let _window = one_window();
    let (prj, _) = small_project("maps");
    let line = &turns::MAPS;
    let count = Arc::new(());
    let held = (0..line.at_once).map(|_| line.turn(false, &Arc::downgrade(&count)).unwrap());
    let held: Vec<_> = held.collect();
    let mut app = App::new(Settings::default());
    app.engine = None;
    open(&mut app, &prj);
    let mut h = harness(app);
    choose(&mut h, 0);
    h.run_steps(2);
    let past = Arc::downgrade(&h.state().map_wanted);
    assert_eq!(past.strong_count(), 1);
    choose(&mut h, 2);
    h.run_steps(2);
    assert_eq!(past.strong_count(), 0, "a plan gone past is still read");
    assert!(h.state().map_job.is_some(), "more are read than may");
    drop(held);
    wait(&mut h, "map", |a| a.map_job.is_none());
    drop(h);
    remove(prj.parent().unwrap());
}

/// The buttons on the plan's page that stand out and can be pressed.
pub(super) fn leading(h: &mut Harness<'static, App>) -> Vec<String> {
    h.run_steps(3);
    let names = [
        "Run, Compute",
        "Run again, Compute",
        "Run again, Pre-compute",
        "Run anyway, Compute",
        "Run with all 2 solvers",
        "Run, Pre-compute",
        "Run anyway, Pre-compute",
        "Use HEC-RAS",
        "Run as 7.0.2",
        "Look for HEC-RAS again",
    ];
    // What is drawn in the colour of the button that leads on.
    let shapes = h.output().shapes.iter();
    let filled: Vec<egui::Rect> = shapes
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == look::LIGHT.primary => Some(r.rect),
            _ => None,
        })
        .collect();
    let leads = |name: &&str| {
        let mut all = h.query_all_by_label(name).map(|b| b.rect());
        all.any(|b| filled.iter().any(|f| f.center().distance(b.center()) < 1.0))
    };
    names.into_iter().filter(leads).map(String::from).collect()
}

/// Two blue buttons, or a blue one that leads nowhere, were on some of these pages.
#[test]
fn at_most_one_button_stands_out_on_a_plans_page() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("one-button");
    does(&dir, "01", "refuse");
    does(&dir, "03", "refuse");
    for name in ["M.p03.tmp.hdf", "M.b03", "M.x02"] {
        let mut bytes = std::fs::read(dir.join(name)).unwrap();
        let at = bytes.windows(7).position(|w| w == b"RAS 6.6").unwrap();
        bytes[at..at + 7].copy_from_slice(b"RAS 6.1");
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    let missing = Tools {
        python_too_slow: true,
        releases: h
            .state()
            .make
            .tools
            .as_ref()
            .unwrap()
            .ready()
            .unwrap()
            .releases
            .clone(),
        ..Tools::default()
    };
    let found = h.state_mut().make.tools.take();
    let mut found = found.map(|j| j.ready().unwrap().clone()).unwrap();
    // The Rust pre-compute program can lie beside the tests.
    found.precompute = None;
    // Which plan, whether HEC-RAS is chosen, and what leads on with HEC-RAS here and without it.
    for (plan, hec_ras, here, without) in [
        (0, false, &["Use HEC-RAS"][..], &[][..]),
        (0, true, &["Run, Compute"], &[]),
        (1, false, &["Run, Compute"], &["Run, Compute"]),
        (1, true, &["Run, Compute"], &[]),
        (2, false, &["Run, Compute"], &["Run, Compute"]),
        (3, false, &["Run, Pre-compute"], &[]),
        (3, true, &["Run, Compute"], &[]),
    ] {
        for (tools, leads) in [(&found, here), (&missing, without)] {
            h.state_mut().make.tools = Some(Job::Ready(tools.clone()));
            h.state_mut().hec_ras = hec_ras;
            choose(&mut h, plan);
            if plan != 3 {
                wait(&mut h, "assessment", checked);
            }
            let said = format!("plan {plan}, HEC-RAS chosen {hec_ras}, {:?}", tools.python);
            assert_eq!(leading(&mut h), leads, "{said}");
            let again = h.query_all_by_label("Look for HEC-RAS again").count();
            assert!(again <= 1, "{again} buttons to look again: {said}");
        }
    }
    // A risk is the person's decision, which is asked for before the run.
    does(&dir, "02", "breach");
    read_again(&mut h);
    choose(&mut h, 1);
    h.state_mut().hec_ras = false;
    wait(&mut h, "assessment", checked);
    h.get_by_label("Large storm Needs permission");
    assert_eq!(leading(&mut h), ["Run, Compute"]);
    drop(h);
    remove(dir);
}

#[test]
fn engine_072_limits_leave_the_list_in_place() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("limits");
    let mut h = super::small_window_tests::sized(app, [900.0, 560.0], 2.0);
    choose(&mut h, 0);
    wait(&mut h, "assessment", checked);
    let row = |h: &Harness<'_, App>| h.get_by_label("Tick Large storm after").rect();
    let before = row(&h);
    let app = h.state_mut();
    let key = app.key().unwrap();
    let mut answer = app.answer(&key, app.solver).unwrap().clone().unwrap();
    answer.max_threads = Some(1);
    app.keep(key, app.solver, checks::Look::done(Ok(answer), usize::MAX));
    let one = "This plan runs on one thread with this solver.";
    h.run_steps(5);
    assert_eq!(row(&h), before);
    assert!(h.query_by_label_contains(one).is_none());
    chosen(&mut h, Chosen::Threads(2));
    h.run_steps(5);
    assert_eq!(row(&h), before);
    h.get_by_label(one);
    // Thirty plans sharing the same prepared input and the same limit.
    let app = h.state_mut();
    let plans = &mut Arc::make_mut(app.project.as_mut().unwrap()).plans;
    for i in 10..39 {
        let mut plan = plans[0].clone();
        plan.number = format!("p{i}");
        app.ticked.insert(plan.number.clone());
        plans.push(plan);
    }
    h.run_steps(5);
    let field = h.get_by_label("Threads each").rect();
    h.get_by_label("Threads each").hover();
    h.run_steps(35);
    let tip = h.get_by_label("One thread: p01, p10 and 28 more").rect();
    assert!(h.ctx.content_rect().contains_rect(tip) && !field.intersects(tip));
    picture(&mut h, "thread limits by plan");
    chosen(&mut h, Chosen::HecRas);
    h.run_steps(6);
    assert!(h.query_by_label(one).is_none());
    drop(h);
    remove(dir);
}

#[test]
fn engine_072_agent_shows_requested_threads_and_the_limit() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("agent-limits");
    does(&dir, "02", "one thread");
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let ask = Command::StartRun(StartRun {
        plan: Some("p02".into()),
        threads: Some(8),
        ..Default::default()
    });
    let ctx = h.ctx.clone();
    h.state_mut().perform(ask, &ctx).unwrap();
    h.run_steps(6);
    h.get_by_label("Solver: Pure Rust, threads: 8");
    h.get_by_label("This plan runs on one thread with this solver.");
    picture(&mut h, "agent thread limit");
    press(&mut h, "Allow this run");
    wait(&mut h, "run", |a| !a.runs.is_empty());
    assert!(
        h.state().runs[0]
            .arguments
            .windows(2)
            .any(|a| a == ["--threads", "8"])
    );
    drop(h);
    remove(dir);
}

#[test]
fn a_refusal_is_said_in_words_with_what_to_do_about_it() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("words");
    does(&dir, "01", "refuse");
    does(&dir, "02", "breach");
    does(&dir, "03", "refuse");
    // An old HEC-RAS wrote the files of the third, which shares none with the others.
    for name in ["M.p03.tmp.hdf", "M.b03", "M.x02"] {
        let mut bytes = std::fs::read(dir.join(name)).unwrap();
        let at = bytes.windows(7).position(|w| w == b"RAS 6.6").unwrap();
        bytes[at..at + 7].copy_from_slice(b"RAS 6.1");
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);

    choose(&mut h, 1);
    wait(&mut h, "assessment", checked);
    h.get_by_label("Large storm Needs permission");
    let key = |h: &Harness<'static, App>| h.query_all_by_label_contains("plan.breach").count();
    assert_eq!(key(&h), 0, "the engine's key is in the main text");
    press(&mut h, "Why?");
    h.run_steps(20);
    h.get_by_label("• A structure in this plan breaches.");
    assert_eq!(key(&h), 1);
    picture(&mut h, "a permission in words");

    choose(&mut h, 0);
    wait(&mut h, "assessment", checked);
    h.get_by_label("Small storm Can't run");
    h.get_by_label("HEC-RAS can run it.");
    picture(&mut h, "a refusal in words");
    press(&mut h, "Use HEC-RAS");
    assert!(h.state().hec_ras);
    h.state_mut().hec_ras = false;

    choose(&mut h, 2);
    wait(&mut h, "assessment", checked);
    h.get_by_label("Large storm after Preprocessed with 6.1");
    press(&mut h, "Run, Compute");
    wait(&mut h, "question", |a| a.question().is_some());
    h.get_by_label("p03: preprocessed with 6.1");
    press(&mut h, "Run 1 plan");
    wait(&mut h, "the run", |a| !a.runs.is_empty() && !a.busy());
    assert_eq!(h.state().runs[0].status, Status::Written);
    let old = std::fs::read(dir.join("M.p03.tmp.hdf")).unwrap();
    assert!(
        old.windows(7).any(|w| w == b"RAS 6.1"),
        "the old file is gone"
    );
    drop(h);
    remove(&dir);
}

#[test]
fn plans_are_prepared_without_hec_ras_or_it_says_what_is_needed() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("rust");
    let rust = dir.join("fast-precompute.exe");
    std::fs::copy(&app.engine.as_ref().unwrap().exe, &rust).unwrap();
    app.make.tools = Some(Job::Ready(Tools {
        precompute: Some(rust),
        ..Tools::default()
    }));
    let mut h = harness(app);
    choose(&mut h, 3);
    super::early_tests::looked(&mut h);
    assert!(
        !h.state()
            .rust_first(h.state().plan().unwrap(), native::Task::Prepare, None)
    );
    chosen(&mut h, Chosen::SolveAs(Some(Version::V70)));
    h.run_steps(4);
    let create = |h: &mut Harness<'static, App>, plan: usize| {
        choose(h, plan);
        h.run_steps(3);
        h.get_all_by_label("Run, Pre-compute")
            .next()
            .unwrap()
            .click();
        h.run_steps(2);
        wait(h, "files", |a| !a.make.working());
    };
    create(&mut h, 3);
    let app = h.state();
    assert_eq!(app.make.failed.get("p04"), None);
    assert!(matches!(app.plan().unwrap().input, Input::Ready { .. }));
    // The program does not take the next one.
    create(&mut h, 4);
    let why = &h.state().make.failed["p05"];
    assert!(
        why.contains("needs HEC-RAS")
            && why.contains("not installed")
            && why.contains("not qualified"),
        "{why}"
    );
    let beside = std::fs::read_dir(dir.parent().unwrap()).unwrap().flatten();
    let own = format!(".pre-compute-of-M-{}-", std::process::id());
    let left = beside.filter(|e| e.file_name().to_string_lossy().starts_with(&own));
    assert_eq!(left.count(), 0);
    h.run_steps(3);
    picture(&mut h, "not without HEC-RAS");
    let again = "Look for HEC-RAS again";
    h.get_all_by_label(again).next().unwrap().click();
    h.run_steps(2);
    wait(&mut h, "HEC-RAS", |a| {
        let tools = a.make.tools.as_ref().and_then(Job::ready);
        tools.is_some_and(|t| t.precompute.is_none())
    });
    drop(h);
    remove(&dir);
}

#[test]
fn files_a_plan_names_and_lacks_are_said_before_anything_is_copied() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("lacking");
    let plan = std::fs::read_to_string(dir.join("M.p05")).unwrap();
    std::fs::write(dir.join("M.p05"), plan.replace("u01", "u02")).unwrap();
    let flow = "Flow Title=After\nUse Restart=-1\nRestart Filename=start.rst\n";
    std::fs::write(dir.join("M.u02"), flow).unwrap();
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    choose(&mut h, 4);
    h.run_steps(3);
    h.get_by_label("Missing: start.rst, details of pre-compute");
    assert!(h.query_by_label("Run, Pre-compute").is_none());
    assert!(h.query_all_by_label("Run anyway, Pre-compute").count() > 0);
    h.get_all_by_label_contains("Missing: start.rst")
        .next()
        .unwrap();
    picture(&mut h, "files that are not there");
    super::early_tests::looked(&mut h);
    prepare_ticked(&mut h, &["p04", "p05", "p06"], 2);
    wait(&mut h, "the first", |a| a.make.stage("p06") == Some(true));
    assert_eq!(h.state().make.stage("p05"), None);
    h.state_mut().make.stop();
    wait(&mut h, "stop", |a| !a.make.working());
    drop(h);
    remove(&dir);
}

#[test]
fn hec_ras_does_not_compute_a_plan_that_lacks_files_unless_asked_to() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("lacking-native");
    // The engine has its input, HEC-RAS lacks a file.
    let plan = std::fs::read_to_string(dir.join("M.p01")).unwrap();
    std::fs::write(dir.join("M.p01"), plan.replace("u01", "u02")).unwrap();
    let flow = "Flow Title=After\nUse Restart=-1\nRestart Filename=start.rst\n";
    std::fs::write(dir.join("M.u02"), flow).unwrap();
    open(&mut app, &dir.join("M.prj"));
    app.ticked = ["p01", "p04"].map(Into::into).into();
    let mut h = harness(app);
    choose(&mut h, 0);
    h.run_steps(3);
    let row = |h: &Harness<'static, App>| h.state().plan().unwrap().clone();
    assert!(h.state().can_tick(&row(&h)));
    h.get_by_label("Run 2 ticked plans");
    h.state_mut().hec_ras = true;
    h.run_steps(3);
    assert!(h.state().can_tick(&row(&h)));
    h.get_by_label("Run 1 ticked plan");
    h.get_by_label("1 plan left out: Missing: start.rst");
    assert!(h.query_by_label("Run, Compute").is_none());
    picture(&mut h, "steps left out");
    press(&mut h, "Run anyway, Compute");
    wait(&mut h, "HEC-RAS", |a| {
        !a.make.working() && a.plan().unwrap().native_results.is_some()
    });
    drop(h);
    remove(&dir);
}

#[test]
fn a_plan_is_worked_on_in_one_place_at_a_time() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("one-place");
    does(&dir, "02", "never ends");
    let mut h = harness(app);
    let ctx = egui::Context::default();
    wait(&mut h, "assessment", checked);
    // HEC-RAS never ends with plan 06, so plan 01 waits.
    h.state_mut().run_in_hec_ras(&[5], &ctx);
    h.state_mut().run_in_hec_ras(&[0], &ctx);
    let ask = || {
        Command::StartRun(StartRun {
            plan: Some("p01".into()),
            ..StartRun::default()
        })
    };
    choose(&mut h, 0);
    h.run_steps(3);
    let enabled = |h: &Harness<'static, App>, label: &str| {
        !h.get_by_label(label).accesskit_node().is_disabled()
    };
    assert!(!enabled(&h, "Run, Compute"));
    let why = h.state_mut().perform(ask(), &ctx).err().unwrap();
    assert!(why.contains("p01 already waits for HEC-RAS"), "{why}");
    // Another plan can run meanwhile.
    choose(&mut h, 1);
    h.run_steps(3);
    assert!(enabled(&h, "Run, Compute"));
    choose(&mut h, 5);
    let p06 = h.state().plan().unwrap().clone();
    let why = h.state().not_now(&[&p06]).unwrap();
    assert_eq!(why, "HEC-RAS is working on p06");
    h.state_mut().make.stop();
    wait(&mut h, "stop", |a| !a.make.working());

    // An agent asked for the run before HEC-RAS got the plan. A yes has to wait then.
    choose(&mut h, 0);
    h.state_mut().perform(ask(), &ctx).unwrap();
    h.state_mut().run_in_hec_ras(&[5], &ctx);
    h.state_mut().run_in_hec_ras(&[0], &ctx);
    h.run_steps(3);
    h.get_by_label("p01 already waits for HEC-RAS");
    assert!(!enabled(&h, "Allow this run"));
    picture(&mut h, "not while HEC-RAS has it");
    h.state_mut().make.stop();
    wait(&mut h, "stop again", |a| !a.make.working());
    // The project was read again, and so is asked about again.
    wait(&mut h, "assessment", checked);
    h.run_steps(3);
    assert!(enabled(&h, "Allow this run"));

    // An agent can ask while another plan runs, as a person can start one.
    press(&mut h, "Decline");
    choose(&mut h, 1);
    wait(&mut h, "assessment", checked);
    press(&mut h, "Run, Compute");
    wait(&mut h, "p02", |a| !a.running.is_empty());
    let status = |h: &mut Harness<'static, App>| {
        let command = Command::RunStatus { run: None };
        let status = h.state_mut().perform(command, &ctx).unwrap().value;
        assert_eq!(status["runs"][0]["plan"], "p02");
        (status["state"].clone(), status["declined"].clone())
    };
    h.state_mut().perform(ask(), &ctx).unwrap();
    assert_eq!(status(&mut h), (json!("awaiting_approval"), json!(false)));
    h.run_steps(3);
    press(&mut h, "Decline");
    assert_eq!(status(&mut h), (json!("running"), json!(true)));
    h.state().running[0].run.cancel();
    wait(&mut h, "cancel", |a| a.running.is_empty());
    drop(h);
    remove(&dir);
}

#[test]
fn a_plan_with_half_its_files_is_not_offered_as_ready() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("half");
    // As left by a copy that was stopped, and by files of another plan.
    let hdf = dir.join("M.p01.tmp.hdf");
    let bytes = std::fs::read(&hdf).unwrap();
    std::fs::write(&hdf, &bytes[..bytes.len() / 2]).unwrap();
    std::fs::write(dir.join("M.b02"), prepared::boundary("03")).unwrap();
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    let plans = &h.state().project.as_ref().unwrap().plans;
    let ready: Vec<&str> = plans
        .iter()
        .filter(|p| matches!(p.input, Input::Ready { .. }))
        .map(|p| p.number.as_str())
        .collect();
    assert_eq!(ready, ["p03"]);
    choose(&mut h, 0);
    // The map does not try what is known to be cut off, and says nothing of it.
    assert_ne!(h.state().map_source(), Some(hdf));
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.run_steps(3);
    h.get_by_label_contains("M.p01.tmp.hdf is cut off");
    h.get_by_label("Not prepared");
    picture(&mut h, "half the files");
    choose(&mut h, 1);
    h.run_steps(3);
    h.get_by_label_contains("M.p02.tmp.hdf and M.b02 are not from the same preparation");

    // HEC-RAS was stopped while it computed. The geometry is drawn, and what is wrong said once.
    std::fs::remove_file(dir.join("M.p01.tmp.hdf")).unwrap();
    std::fs::write(dir.join("M.p01.hdf"), &bytes[..bytes.len() / 2]).unwrap();
    std::fs::write(dir.join("M.g01.hdf"), &bytes).unwrap();
    open(h.state_mut(), &dir.join("M.prj"));
    choose(&mut h, 0);
    assert_eq!(h.state().map_source(), Some(dir.join("M.g01.hdf")));
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.run_steps(3);
    let cut = "M.p01.hdf is cut off or still being written";
    h.get_by_label_contains(cut);
    h.get_by_label("Not prepared");
    assert!(h.query_by_label("View HEC-RAS results").is_none());
    picture(&mut h, "half the results");

    // The same for a plan that was prepared again since.
    std::fs::write(dir.join("M.p01.tmp.hdf"), &bytes).unwrap();
    open(h.state_mut(), &dir.join("M.prj"));
    choose(&mut h, 0);
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.run_steps(3);
    assert!(matches!(
        h.state().plan().unwrap().input,
        Input::Ready { .. }
    ));
    h.get_by_label_contains(cut);
    let state = h
        .state_mut()
        .perform(Command::ProjectState, &egui::Context::default());
    let plan = &state.unwrap().value["plans"][0];
    assert_eq!(plan["hec_ras_results"], json!(null));
    assert_eq!(plan["newer_hec_ras_results_not_used_because"], cut);
    picture(&mut h, "prepared with half the results");

    // Results that HEC-RAS computed before are there still, one of them cut off too.
    let own = dir.join("fast-unsteady-runs").join("hec-ras");
    let written = std::fs::metadata(dir.join("M.p01.hdf"))
        .unwrap()
        .modified()
        .unwrap();
    for (folder, size, hours) in [("M.p01-1", bytes.len(), 2), ("M.p01-2", 1000, 1)] {
        std::fs::create_dir_all(own.join(folder)).unwrap();
        let file = own.join(folder).join("M.p01.hdf");
        std::fs::write(&file, &bytes[..size]).unwrap();
        let file = std::fs::File::options().write(true).open(file).unwrap();
        file.set_modified(written - Duration::from_secs(3600 * hours))
            .unwrap();
    }
    for prepared in [true, false] {
        if !prepared {
            std::fs::remove_file(dir.join("M.p01.tmp.hdf")).unwrap();
        }
        open(h.state_mut(), &dir.join("M.prj"));
        choose(&mut h, 0);
        wait(&mut h, "map", |a| a.map_job.is_none());
        h.run_steps(3);
        let plan = h.state().plan().unwrap();
        assert_eq!(
            plan.native_results,
            Some(own.join("M.p01-1").join("M.p01.hdf"))
        );
        assert_eq!(plan.results_not_read, [cut]);
        // The run whose results are cut off is listed, but not offered as one with results.
        let others = h.state().other_hec_ras_results(h.state().plan().unwrap());
        assert!(others.is_empty(), "{others:?}");
        let state = h
            .state_mut()
            .perform(Command::ProjectState, &egui::Context::default());
        let runs = state.unwrap().value["hec_ras_runs"].clone();
        let runs = runs.as_array().unwrap().iter();
        let runs: Vec<_> = runs
            .map(|r| (r["has_results"].clone(), r["message"].clone()))
            .collect();
        let whole = (json!(true), json!(null));
        assert_eq!(runs, [(json!(false), json!(cut)), whole]);
        let said = h.get_by_label_contains(cut).accesskit_node().value();
        let said = said.unwrap_or_default();
        assert_eq!(said.matches(cut).count(), 1, "{said}");
        h.get_by_label_contains("Older results of HEC-RAS are used instead.");
        h.get_by_label("View HEC-RAS results");
    }
    picture(&mut h, "older results instead");
    drop(h);
    remove(&dir);
}

#[test]
fn a_run_without_a_record_does_not_stop_the_others() {
    let _window = one_window();
    let (prj, engine) = small_project("unsaved");
    does(prj.parent().unwrap(), "01", "no record");
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    app.at_once = 1;
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    h.state_mut().ticked = ["p01", "p02", "p03"].map(Into::into).into();
    h.run_steps(2);
    press(&mut h, "Run 3 ticked plans");
    wait(&mut h, "runs", |a| a.before.is_none() && !a.busy());
    let ran = |plan: &str| {
        let mut runs = h.state().runs.iter();
        runs.any(|r| r.plan == plan && r.status == Status::Written)
    };
    assert!(ran("p01") && ran("p02") && ran("p03"));
    let error = h.state().error().unwrap();
    assert!(error.contains("p01") && error.contains("record"), "{error}");
    h.state_mut().below = Some(Tab::Runs);
    h.run_steps(3);
    // Once as an error and once with the run.
    let said = h.query_all_by_label_contains("The record of this run could not be saved");
    assert_eq!(said.count(), 2);
    picture(&mut h, "a run without a record");
    drop(h);
    remove(prj.parent().unwrap());
}

#[test]
fn what_was_about_the_old_files_is_refreshed_and_nothing_starts_by_itself() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("refresh");
    does(&dir, "02", "breach");
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    choose(&mut h, 1);
    wait(&mut h, "assessment", checked);
    press(&mut h, "Run, Compute");
    wait(&mut h, "question", |a| a.question().is_some());
    press(&mut h, "Run 1 plan");
    wait(&mut h, "run", |a| a.before.is_none() && !a.busy());
    let run = h.state().runs[0].output.clone().unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().view_results(run.clone(), &ctx);
    h.state_mut().below = None;
    assert!(h.state().viewed.as_ref().unwrap().reference.is_none());

    // HEC-RAS computes the plan, and with it writes what the engine reads.
    let old = h.state().input().unwrap();
    h.state_mut().run_in_hec_ras(&[1], &ctx);
    wait(&mut h, "HEC-RAS", |a| !a.make.working());
    let app = h.state();
    let new = app.input().unwrap();
    assert_ne!(new, old);
    assert!(app.checks.keys().all(|k| k.input != old));
    let reference = app.viewed.as_ref().unwrap().reference.as_ref();
    let native = app.plan().unwrap().native_results.as_ref();
    assert_eq!(reference.map(|(_, file)| file), native);
    assert_eq!(app.below, None, "a panel opened by itself");
    let compared = app.compared.contains_key(&run) || !app.to_compare.is_empty();
    assert!(compared, "the run is not compared with the new results");

    // A question about files that are made anew meanwhile is about the new ones.
    does(&dir, "03", "breach");
    open(h.state_mut(), &dir.join("M.prj"));
    h.state_mut().ticked = ["p03".to_owned()].into();
    h.run_steps(2);
    press(&mut h, "Run 1 ticked plan");
    wait(&mut h, "question", |a| a.question().is_some());
    h.state_mut().run_in_hec_ras(&[2], &ctx);
    wait(&mut h, "HEC-RAS", |a| !a.make.working());
    wait(&mut h, "question", |a| a.question().is_some());
    h.get_by_label("p03: ready with the Pure Rust solver as 6.6");
    assert_eq!(h.state().runs[0].plan, "p02", "it ran without a yes");
    press(&mut h, "Run 1 plan");
    wait(&mut h, "run", |a| a.before.is_none() && !a.busy());
    let ran = &h.state().runs[0];
    assert_eq!((&*ran.plan, ran.status), ("p03", Status::Written));
    assert_ne!(ran.input, dir.join("M.p03.tmp.hdf"));
    drop(h);
    remove(&dir);
}

#[test]
fn an_older_whole_input_is_used_and_said_to_be_older() {
    let _window = one_window();
    let (prj, engine) = small_project("older-input");
    let newest = prj.with_file_name("M.p01.tmp.hdf");
    let whole = std::fs::read(&newest).unwrap();
    std::fs::write(prj.with_file_name("M.p01.hdf"), &whole).unwrap();
    std::fs::write(&newest, &whole[..1000]).unwrap();
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    let state = app.perform(Command::ProjectState, &egui::Context::default());
    let plan = &state.unwrap().value["plans"][0];
    let used = plan["input"].as_str().unwrap();
    assert!(used.ends_with("M.p01.hdf"), "{used}");
    let why = "M.p01.tmp.hdf is cut off or still being written";
    assert_eq!(plan["newer_input_not_used_because"], why);
    assert_eq!(plan["edited_since_input"], json!([]));
    let mut h = harness(app);
    choose(&mut h, 0);
    h.run_steps(5);
    h.get_by_label(&format!("{why}. M.p01.hdf is used instead."));
    drop(h);
    remove(prj.parent().unwrap());
}

#[test]
fn closing_lets_go_of_agents_and_maps() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("close-calls");
    app.map_job = None;
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let ctx = h.ctx.clone();
    let run = ras_gui_core::commands::Command::StartRun(Default::default());
    h.state_mut().perform(run, &ctx).unwrap();
    h.state_mut().map_wanted = Arc::new(());
    let map = Arc::downgrade(&h.state().map_wanted);
    assert!(h.state().agent.ask.is_some());
    // The notice says what is still being stopped.
    let plan = h.state().project.as_ref().unwrap().plans[3].clone();
    for (task, what) in [
        (native::Task::Prepare, "Pre-compute"),
        (native::Task::Compute, "HEC-RAS"),
    ] {
        let app = h.state_mut();
        app.order(&[&plan], task, None, &Texts::default(), false, &ctx);
        let work = Stopping::Work(app.make.work.take().unwrap());
        let copy = ", and clearing away the copy of the project";
        assert_eq!(work.what(), format!("{what}{copy}"));
        let Stopping::Work(work) = work else {
            unreachable!()
        };
        work.cancel();
    }
    h.state_mut().stop_and_close(&ctx);
    assert!(h.state().agent.ask.is_none() && map.strong_count() == 0);
    drop(h);
    remove(&dir);
}

#[test]
fn interrupted_runs_are_never_results() {
    let _window = one_window();
    let (prj, engine) = small_project("interrupted");
    earlier(&prj, "p01", "interrupted", "running", input_of(&prj, "p01"));
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    assert!(app.running.is_empty());
    assert_eq!(app.runs[0].status, Status::Unknown);
    assert!(app.runs[0].output.is_none());
    let status = app
        .perform(Command::RunStatus { run: None }, &egui::Context::default())
        .unwrap()
        .value;
    assert_eq!(status["state"], "unknown");
    assert_eq!(status["latest"]["has_results"], false);
    app.below = Some(Tab::Runs);
    let mut h = harness(app);
    h.run_steps(3);
    assert!(
        h.query_all_by_label_contains("How it ended isn't known")
            .next()
            .is_some()
    );
    assert!(h.query_by_label("1.0 s in total").is_none());
    picture(&mut h, "interrupted run");
}

#[cfg(windows)]
#[test]
fn start_in_another_process() {
    let Some(root) = std::env::var_os("DESKTOP_RUN_TEST") else {
        return;
    };
    let dir = PathBuf::from(root);
    let exe = std::env::current_exe().unwrap();
    let req = Request {
        engine: Engine::new(
            exe.parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("examples/fake_engine.exe"),
        ),
        input: dir.join("M.p02.tmp.hdf"),
        companions: Default::default(),
        runs_dir: dir.join("fast-unsteady-runs"),
        notes: dir.join("settings/attempts"),
        plan: "p02".into(),
        choice: Choice {
            solver: Solver::Faer,
            version: None,
            opt_in: OptIn::default(),
            follow_ras: false,
        },
        threads: 1,
        progress: false,
        reports: None,
        looked_at: None,
        approved: None,
    };
    engine::run(&req, &std::sync::atomic::AtomicBool::new(false), |_| {});
}
#[cfg(windows)]
#[test]
fn reopen_a_running_plan() {
    takeover(false);
}
#[cfg(windows)]
#[test]
fn another_window_finished() {
    takeover(true);
}
/// A window that runs plan p02 until a file `go` is in the run's folder, the project and the engine.
#[cfg(windows)]
pub(super) fn elsewhere(name: &str) -> (std::process::Child, PathBuf, Engine) {
    let (prj, engine) = small_project(name);
    let dir = prj.parent().unwrap();
    does(dir, "02", "hold");
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "runs_tests::start_in_another_process"])
        .env("DESKTOP_RUN_TEST", dir)
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    loop {
        if std::fs::read_dir(dir.join("fast-unsteady-runs"))
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| e.path().join("engine.log").exists())
        {
            break;
        }
        assert!(start.elapsed().as_secs() < 20);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    (child, prj, engine)
}
#[cfg(windows)]
fn takeover(finish: bool) {
    let _window = one_window();
    let (mut child, prj, engine) = elsewhere(if finish { "elsewhere" } else { "return" });
    let dir = prj.parent().unwrap();
    let mut second = App::new(Settings {
        file: Some(dir.join("settings/settings.json")),
        ..Settings::default()
    });
    second.engine = Some(engine.clone());
    open(&mut second, &prj);
    assert!(second.running.is_empty());
    assert!(second.not_now(&[second.plan().unwrap()]).is_some());
    second.below = Some(Tab::Runs);
    let mut h = harness(second);
    h.run_steps(4);
    assert!(h.query_by_label(SETTLE).is_none() && h.query_by_label("Stop").is_none());
    assert!(
        h.query_all_by_label_contains("another window")
            .next()
            .is_some()
    );
    if finish {
        let folder = h.state().runs[0].folder.clone();
        std::fs::write(folder.join("go"), "").unwrap();
        assert!(child.wait().unwrap().success());
        let start = std::time::Instant::now();
        wait(&mut h, "result from other window", |a| {
            assert!(start.elapsed().as_secs() < 60);
            a.runs.first().is_some_and(|r| r.status == Status::Written)
        });
        assert!(h.state().runs[0].output.as_ref().unwrap().is_file());
        picture(&mut h, "finished in another window");
        return;
    }
    picture(&mut h, "run in another window");
    child.kill().unwrap();
    child.wait().unwrap();
    let start = std::time::Instant::now();
    wait(&mut h, "automatic takeover", |a| {
        assert!(start.elapsed().as_secs() < 60, "no automatic takeover");
        !a.running.is_empty()
    });
    let app = h.state_mut();
    assert_eq!(app.running.len(), 1);
    assert!(
        app.not_now(&[app.plan().unwrap()])
            .unwrap()
            .contains("running")
    );
    let status = app
        .perform(Command::RunStatus { run: None }, &egui::Context::default())
        .unwrap()
        .value;
    assert_eq!(status["state"], "running");
    assert_eq!(status["runs"][0]["has_results"], false);
    h.run_steps(4);
    picture(&mut h, "reopened running plan");
    press(&mut h, "Stop");
    wait(&mut h, "stop", |a| !a.busy());
    assert_eq!(h.state().runs[0].status, Status::Cancelled);
}

const SETTLE: &str = "It isn't running any more";

fn unresolved_run(prj: &Path, plan: &str) -> PathBuf {
    let file = earlier(prj, plan, "other", "running", 1).with_file_name("run.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    v["attempt"] = json!("a".repeat(32));
    v["computer"] = json!("elsewhere");
    v["later"] = json!(42);
    std::fs::write(&file, v.to_string()).unwrap();
    file
}

#[test]
fn only_the_person_can_free_an_unresolved_plan() {
    let _window = one_window();
    let (prj, engine) = small_project("settle");
    let file = unresolved_run(&prj, "p02");
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    app.below = Some(Tab::Runs);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    h.run_steps(3);
    assert!(h.state().not_now(&[h.state().plan().unwrap()]).is_some());
    assert!(
        h.get_by_label("Run again, Compute")
            .accesskit_node()
            .is_disabled()
    );
    let ask = Command::StartRun(StartRun {
        plan: Some("p02".into()),
        ..Default::default()
    });
    let err = h
        .state_mut()
        .perform(ask, &egui::Context::default())
        .err()
        .unwrap();
    assert!(err.contains(SETTLE), "{err}");
    assert!(
        h.query_by_label_contains("Run it again for results")
            .is_none()
    );
    assert!(h.query_by_label_contains("Under Runs, choose").is_some());
    picture(&mut h, "unresolved plan");
    press(&mut h, SETTLE);
    wait(&mut h, "settled", |a| !a.runs[0].unresolved());
    assert!(h.state().not_now(&[h.state().plan().unwrap()]).is_none());
    assert!(h.state().runs[0].output.is_none());
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert_eq!(v["status"], "unknown");
    assert_eq!(v["later"], 42);
    assert!(v["settled_by_person_unix"].is_u64());
}

#[test]
fn prepare_all_checks_each_plan() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("prepare-unresolved");
    let path = dir.join("M.prj");
    unresolved_run(&path, "p06");
    open(&mut app, &path);
    let mut h = harness(app);
    choose(&mut h, 4);
    super::early_tests::looked(&mut h);
    h.run_steps(3);
    h.state_mut().ticked = ["p04", "p05", "p06"].map(String::from).into();
    h.run_steps(4);
    press(&mut h, "Steps");
    h.get_by_label_contains("Pre-compute: 2 plans");
    h.get_all_by_label_contains("1 plan left out")
        .next()
        .unwrap();
}

#[test]
fn read_only_confirmation_survives_reload() {
    let _window = one_window();
    let (prj, engine) = small_project("settle-session");
    let file = unresolved_run(&prj, "p02");
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    app.below = Some(Tab::Runs);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    h.run_steps(3);
    let old = std::fs::metadata(&file).unwrap().permissions();
    let mut ro = old.clone();
    ro.set_readonly(true);
    std::fs::set_permissions(&file, ro).unwrap();
    press(&mut h, SETTLE);
    wait(&mut h, "confirmed", |a| !a.runs[0].unresolved());
    std::fs::set_permissions(&file, old).unwrap();
    open(h.state_mut(), &prj);
    assert!(!h.state().runs[0].unresolved());
    assert!(
        h.state().runs[0]
            .unsaved
            .as_deref()
            .unwrap()
            .contains("this session")
    );
}

/// Two plans were asked to be run with the solver, one after the other. Meanwhile HEC-RAS saves which
/// plan is open in it. The files that the solver reads stay as they are.
#[test]
fn a_waiting_run_starts_although_another_plan_was_opened_in_hec_ras() {
    let _window = one_window();
    let (prj, engine) = small_project("rev-c1");
    let dir = prj.parent().unwrap().to_owned();
    does(&dir, "01", "hold");
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    app.at_once = 1;
    app.hold_maps = true;
    open(&mut app, &prj);
    let mut h = harness(app);
    let ctx = h.ctx.clone();
    h.state_mut().ask_runs(&[0, 1], &[Solver::Faer], &ctx);
    wait(&mut h, "one runs and one waits", |a| {
        a.active("p01").is_some() && a.waiting("p02")
    });
    let runs = h.state().project.as_ref().unwrap().runs_dir();
    let held = || {
        let all = std::fs::read_dir(&runs).ok()?.flatten().map(|e| e.path());
        all.into_iter().find(|p| p.join("engine.stderr").exists())
    };
    wait(&mut h, "the solver holds", |_| held().is_some());
    let text = std::fs::read_to_string(&prj).unwrap();
    std::fs::write(&prj, text.replace("Current Plan=p02", "Current Plan=p01")).unwrap();
    std::fs::write(held().unwrap().join("go"), "finish").unwrap();
    wait(&mut h, "both over", |a| a.runs.len() == 2 && !a.busy());
    let second = h.state().runs.iter().find(|r| r.plan == "p02").unwrap();
    assert_eq!(second.status, Status::Written, "{:?}", second.message);
    drop(h);
    remove(dir);
}

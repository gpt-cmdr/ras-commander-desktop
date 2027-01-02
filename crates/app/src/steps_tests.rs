//! Drive each step independently, including across a change to the window between press and release.
use super::small_window_tests::sized;
use super::tests::*;
use super::*;
use egui_kittest::kittest::NodeT as _;
use egui_kittest::{Harness, kittest::Queryable as _};
use ras_gui_core::commands::Command;

use serde_json::{Value, json};
use std::fs;

use super::choices::Chosen;
use ras_gui_core::engine::Version;
const TABLES: &[u8] = include_bytes!("../../core/tests/data/tables.hdf");

const GEO: &str = "Run, Geometry preprocessor";
const PRE: &str = "Run, Pre-compute";

type Window = Harness<'static, App>;

fn select(h: &mut Window, i: usize) {
    let ctx = h.ctx.clone();
    h.state_mut().select(i, &ctx);
    h.run_steps(5);
}

fn start(name: &str, i: usize) -> (Window, PathBuf) {
    let (mut app, dir) = with_hec_ras(name);
    app.make.release = Some("6.6".into());
    let mut h = harness(app);
    select(&mut h, i);
    super::early_tests::looked(&mut h);
    (h, dir)
}

fn call(h: &mut Window, name: &str, args: Value) -> Result<Value, String> {
    let c = Command::parse(name, &args)?;
    let ctx = h.ctx.clone();
    h.state_mut().perform(c, &ctx).map(|r| r.value)
}

fn steps(h: &mut Window) -> Value {
    let i = h.state().selected;
    at(h, i)
}

fn at(h: &mut Window, i: usize) -> Value {
    call(h, "project_state", json!({})).unwrap()["plans"][i]["steps"].clone()
}

fn done(h: &mut Window) {
    wait(h, "step", |a| {
        !a.make.working() && a.before.is_none() && a.later.is_empty() && !a.busy()
    });
}

fn expect(dir: &Path, n: &str, step: &str) {
    let p = dir.join(format!("M.p{n}"));
    let text = fs::read_to_string(&p).unwrap();
    fs::write(p, format!("{text}Expect={step}\n")).unwrap();
}

#[test]
fn steps_alone_and_the_tables_they_made() {
    let _window = one_window();
    let (mut h, dir) = start("one step", 3);
    for name in [GEO, PRE, "Run, Compute"] {
        h.get_by_label(name);
    }
    expect(&dir, "04", "geometry");
    press(&mut h, GEO);
    done(&mut h);
    let s = steps(&mut h);
    assert!(
        s["geometry"].as_str().unwrap().contains("HEC-RAS 6.6"),
        "{s}"
    );
    assert_eq!(s["pre-compute"], "Not made");
    assert_eq!(s["compute"], "Not run");
    let stamp = s["geometry"]
        .as_str()
        .unwrap()
        .rsplit_once(" · ")
        .unwrap()
        .1;
    assert_eq!(stamp.len(), 26, "{stamp}");
    assert!(matches!(stamp.as_bytes()[20], b'+' | b'-'));
    let left = h.get_by_label("Geometry preprocessor").rect().left();
    let state = h.get_by_label_contains("details of geometry").rect();
    assert!((state.left() - left).abs() <= 1.);
    assert!((h.get_by_label("Show tables").rect().left() - left).abs() <= 1.);
    picture(&mut h, "steps tables");
    h.get_by_label_contains("details of geometry").click();
    h.run_steps(4);
    h.get_by_label_contains(stamp);
    picture(&mut h, "steps date");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    press(&mut h, "Messages");
    h.get_by_label_contains("Warning in p04");
    picture(&mut h, "steps messages");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    press(&mut h, "Show tables");
    wait(&mut h, "tables", |a| {
        a.tables.as_ref().is_some_and(|t| !t.reads())
    });
    h.get_by_label_contains("Made by HEC-RAS 6.6");
    picture(&mut h, "steps file");
    press(&mut h, "Close");
    fs::write(dir.join("M.g02"), "Geom Title=Changed\n").unwrap();
    read_again(&mut h);
    h.run_steps(5);
    assert!(
        steps(&mut h)["geometry"]
            .as_str()
            .unwrap()
            .contains("changed")
    );
    assert!(
        steps(&mut h)["geometry_details"]
            .as_str()
            .unwrap()
            .contains("M.g02")
    );
    picture(&mut h, "steps changed");
    // A project file can say its date and version, but it has no record of its maker.
    fs::copy(s["tables"].as_str().unwrap(), dir.join("M.g01.hdf")).unwrap();
    read_again(&mut h);
    select(&mut h, 0);
    assert_eq!(steps(&mut h)["geometry"], "In the project");
    assert!(
        steps(&mut h)["geometry_details"]
            .as_str()
            .unwrap()
            .contains("by date only")
    );
    picture(&mut h, "steps as found");
    select(&mut h, 3);
    let file = dir.join("M.p04");
    fs::write(
        &file,
        fs::read_to_string(&file)
            .unwrap()
            .replace("Expect=geometry", "Expect=prepare"),
    )
    .unwrap();
    press(&mut h, PRE);
    done(&mut h);
    assert!(matches!(
        h.state().plan().unwrap().input,
        Input::Ready { .. }
    ));
    assert!(h.state().runs.is_empty());
    assert_eq!(steps(&mut h)["compute"], "Not run");
    wait(&mut h, "assessment", checked);
    picture(&mut h, "steps prepared");
    press(&mut h, "Run, Compute");
    done(&mut h);
    assert_eq!(h.state().runs.len(), 1);
    assert_eq!(h.state().runs[0].status, Status::Written);
    picture(&mut h, "steps computed");
    press(&mut h, "Run again, Pre-compute");
    done(&mut h);
    assert_eq!(h.state().runs.len(), 1);
    drop(h);
    remove(dir);
}

#[test]
fn missing_files_get_a_question_before_computing() {
    let _window = one_window();
    let (mut h, dir) = start("first prepare", 3);
    press(&mut h, "Run, Compute");
    wait(&mut h, "question", |a| a.question().is_some());
    h.run_steps(4);
    picture(&mut h, "steps question");
    assert!(!h.state().make.working());
    press(&mut h, "Run 1 plan");
    done(&mut h);
    assert_eq!(h.state().runs.len(), 1);
    drop(h);
    remove(dir);
}

#[test]
fn steps_stay_under_the_pointer() {
    let _window = one_window();
    for (i, name) in ["Run 1 ticked plan", "Run, Compute", GEO, PRE]
        .into_iter()
        .enumerate()
    {
        let (mut h, dir) = start(&format!("step click {i}"), 1);
        wait(&mut h, "assessment", checked);
        if i >= 2 {
            select(&mut h, 3);
        }
        // The test clock advances one tick per frame, however fast a click.
        h.ctx
            .options_mut(|o| o.input_options.max_click_duration = 60.);
        let at = h.get_by_label(name).rect().center();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.event(egui::Event::PointerMoved(at));
        h.event(button(true));
        h.step();
        h.state_mut().report(Notice::General, "New message".into());
        h.step();
        assert_eq!(h.get_by_label(name).rect().center(), at, "{name}");
        h.event(button(false));
        h.step();
        h.run_steps(2);
        done(&mut h);
        if i >= 2 {
            let state = steps(&mut h);
            let word = state[["geometry", "pre-compute"][i - 2]].as_str().unwrap();
            assert!(word.contains("HEC-RAS 6.6"), "{name} produced {word}");
            assert!(h.state().runs.is_empty());
        } else {
            assert_eq!(h.state().runs.len(), 1, "{name}");
        }
        drop(h);
        remove(dir);
    }
}

#[test]
fn steps_ticked_count_geometries_before_grouping_by_version() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("seven");
    let prj = dir.join("M.prj");
    fs::write(&prj,"Proj Title=Seven\nGeom File=g01\nGeom File=g02\nGeom File=g03\nUnsteady File=u01\n\
                  Plan File=p01\nPlan File=p02\nPlan File=p03\nPlan File=p04\nPlan File=p05\nPlan File=p06\nPlan File=p11\n").unwrap();
    fs::write(dir.join("M.g03"), "Geom Title=Third\n").unwrap();
    for (n, g, v) in [
        ("01", "01", "6.6"),
        ("02", "01", "7.0"),
        ("03", "02", "6.6"),
        ("04", "02", "6.6"),
        ("05", "02", "7.0"),
        ("06", "02", "7.0"),
        ("11", "03", "6.6"),
    ] {
        let plan = format!(
            "Plan Title=Plan {n}\nProgram Version={v}\nGeom File=g{g}\n\
                            Flow File=u01\nFake=several\nExpect=geometry\n"
        );
        fs::write(dir.join(format!("M.p{n}")), plan).unwrap();
    }
    open(&mut app, &prj);
    app.hec_ras = true;
    let mut h = harness(app);
    press(&mut h, "All");
    press(&mut h, "Steps");
    h.get_by_label_contains("Pre-compute: 7 plans");
    picture(&mut h, "steps seven");
    press(&mut h, "Geometry preprocessor: 3 geometries, HEC-RAS 6.6");
    done(&mut h);
    let all = &h.state().project.as_ref().unwrap().plans;
    assert_eq!(all.len(), 7);
    let files = fs::read_dir(dir.join("fast-unsteady-runs/hec-ras")).unwrap();
    let records = files
        .flatten()
        .filter(|f| f.path().join("run.json").exists())
        .count();
    assert_eq!(records, 3);
    for i in 0..7 {
        select(&mut h, i);
        assert!(
            steps(&mut h)["geometry"]
                .as_str()
                .unwrap()
                .contains("HEC-RAS 6.6")
        );
    }
    drop(h);
    remove(dir);
}

#[test]
fn steps_work_stop_and_fail_independently() {
    let _window = one_window();
    let (mut h, dir) = start("three stops", 5);
    h.state_mut().hec_ras = true;
    for (run, stop, key) in [
        (GEO, "Stop, Geometry preprocessor", "geometry"),
        (PRE, "Stop, Pre-compute", "pre-compute"),
        ("Run, Compute", "Stop, Compute", "compute"),
    ] {
        select(&mut h, 5);
        press(&mut h, run);
        wait(&mut h, "going", |a| {
            a.make.now().is_some_and(|s| s.contains("nothing"))
        });
        let state = steps(&mut h);
        assert!(
            state[key]
                .as_str()
                .unwrap()
                .starts_with("Working · nothing new for "),
            "{state}"
        );
        assert!(
            state[format!("{key}_details")]
                .as_str()
                .unwrap()
                .contains("nothing has moved since")
        );
        picture(&mut h, &format!("steps running {key}"));
        select(&mut h, 0);
        assert!(h.query_by_label(stop).is_none());
        select(&mut h, 5);
        press(&mut h, stop);
        done(&mut h);
        assert_eq!(steps(&mut h)[key], "Stopped");
        picture(&mut h, &format!("steps stopped {key}"));
        select(&mut h, 4);
        press(&mut h, run);
        done(&mut h);
        let state = steps(&mut h);
        assert_eq!(state[key], "Failed", "{state}");
        picture(&mut h, &format!("steps failed {key}"));
        press(&mut h, &format!("Failed, details of {key}"));
        h.get_all_by_label_contains("no files").next().unwrap();
        picture(&mut h, &format!("steps reason {key}"));
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
    }
    drop(h);
    remove(dir);
}

#[test]
fn steps_are_in_view_and_steady_flow_has_no_geometry_button() {
    let _window = one_window();
    for (pixels, size) in [(1., [900., 560.]), (2., [960., 480.])] {
        let (app, dir) = with_hec_ras(&format!("steps size {pixels}"));
        let mut h = sized(app, size, pixels);
        select(&mut h, 3);
        for dark in [false, true] {
            h.state_mut().settings.dark = dark;
            h.run_steps(5);
            picture(&mut h, &format!("steps small {pixels} dark {dark}"));
            let bottom = h.get_by_label("Features").rect().top();
            for name in [GEO, PRE, "Run, Compute"] {
                let at = h.get_by_label(name).rect();
                assert!(
                    h.ctx.content_rect().contains_rect(at) && at.bottom() < bottom,
                    "{name}: {at:?} below {bottom}"
                );
            }
        }
        fs::write(dir.join("M.f01"), "Flow Title=Constant\n").unwrap();
        fs::write(
            dir.join("M.p04"),
            "Plan Title=Constant\nGeom File=g02\nFlow File=f01\n",
        )
        .unwrap();
        read_again(&mut h);
        h.run_steps(6);
        assert!(h.query_by_label(GEO).is_none());
        h.get_by_label_contains("Unsteady plans only");
        picture(&mut h, &format!("steps steady {pixels}"));
        drop(h);
        remove(dir);
    }
}

#[test]
fn steps_recovered_compute_is_stoppable() {
    use super::forced_end_tests::*;
    let _window = one_window();
    let (mut child, app, prj) = elsewhere("step recovery");
    child.kill().unwrap();
    child.wait().unwrap();
    let mut h = look_at(app, &prj);
    taken_over(&mut h);
    assert!(
        steps(&mut h)["compute"]
            .as_str()
            .unwrap()
            .contains("Computing")
    );
    picture(&mut h, "steps recovered");
    press(&mut h, "Stop, Compute");
    done(&mut h);
    drop(h);
    remove(prj.parent().unwrap().parent().unwrap());
}

#[test]
fn steps_agent_requests_are_only_requests() {
    let _window = one_window();
    let (mut h, dir) = start("step permission", 3);
    let ready = |a: &App| {
        a.agent
            .step
            .as_ref()
            .is_none_or(|(_, _, job)| job.ready().is_some())
            && a.agent
                .ask
                .as_ref()
                .is_none_or(|ask| a.answer(&ask.key, ask.solver).is_some())
    };
    for step in ["geometry", "pre-compute", "compute"] {
        let ask = json!({"step":step,"plan":"p04"});
        assert!(
            call(
                &mut h,
                "start_run",
                json!({"step":step,"plan":"p04","threads":0})
            )
            .is_err()
        );
        let reply = call(&mut h, "start_run", ask.clone()).unwrap();
        assert_eq!(reply["state"], "awaiting_approval");
        assert!(call(&mut h, "start_run", ask.clone()).is_err());
        wait(&mut h, "approval", ready);
        assert!(!h.state().busy() && !h.state().make.working());
        press(&mut h, "Decline");
        assert_eq!(
            call(&mut h, "run_status", json!({})).unwrap()["state"],
            "declined"
        );
        call(&mut h, "start_run", ask).unwrap();
        wait(&mut h, "approval", ready);
        picture(&mut h, &format!("steps agent {step}"));
        press(&mut h, "Allow this run");
        done(&mut h);
        let state = steps(&mut h);
        let status = call(&mut h, "run_status", json!({})).unwrap();
        assert_eq!(status["state"], "finished", "{status}");
        assert_eq!(status["latest"]["step"], step, "{status}");
        assert_eq!(status["latest"]["plan"], "p04");
        if step != "compute" {
            let path = status["latest"]["made"].as_str().unwrap();
            assert!(Path::new(path).is_file(), "{status}");
        }
        let maker = if step == "compute" {
            "Engine"
        } else {
            "HEC-RAS 6.6"
        };
        assert!(
            state[step].as_str().is_some_and(|s| s.contains(maker)),
            "{state}"
        );
    }
    assert_eq!(h.state().runs.len(), 1);
    drop(h);
    remove(dir);
}

/// Plan, task, version and status of everything HEC-RAS was started for.
fn records(dir: &Path) -> Vec<String> {
    let all = fs::read_dir(dir.join("fast-unsteady-runs/hec-ras"));
    let mut all: Vec<String> = all
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| fs::read(e.path().join("run.json")).ok())
        .map(|b| serde_json::from_slice::<Value>(&b).unwrap())
        .map(|r| {
            let word = |k: &str| r[k].as_str().unwrap_or("-").to_owned();
            [word("plan"), word("task"), word("hec_ras"), word("status")].join(" ")
        })
        .collect();
    all.sort();
    all
}

/// The same project in a window that was just opened.
fn reopened(dir: &Path) -> Window {
    let (mut app, other) = with_hec_ras("steps other");
    open(&mut app, &dir.join("M.prj"));
    remove(other);
    harness(app)
}

#[test]
fn steps_status_while_an_agents_step_runs() {
    let _window = one_window();
    let (mut h, dir) = start("steps status", 1);
    wait(&mut h, "assessment", checked);
    press(&mut h, "Run, Compute");
    done(&mut h);
    call(&mut h, "start_run", json!({"step":"geometry","plan":"p06"})).unwrap();
    wait(&mut h, "approval", |a| {
        a.agent
            .step
            .as_ref()
            .is_some_and(|(_, _, job)| job.ready().is_some())
    });
    press(&mut h, "Allow this run");
    wait(&mut h, "p06", |a| a.make.stage("p06") == Some(true));
    let status = call(&mut h, "run_status", json!({})).unwrap();

    h.state_mut().make.stop();
    done(&mut h);
    drop(h);
    remove(dir);
    assert_eq!(status["state"], "running", "{status}");
    assert_eq!(status["plan"], "p06");
    assert_eq!(status["step"], "geometry");
}

#[test]
fn steps_pre_compute_as_the_engine_solves() {
    let _window = one_window();
    let (mut h, dir) = start("steps version", 3);
    chosen(&mut h, Chosen::SolveAs(Some(Version::V70)));
    h.run_steps(5);
    super::early_tests::looked(&mut h);
    press(&mut h, PRE);
    done(&mut h);
    let made = records(&dir);
    drop(h);
    remove(dir);
    assert_eq!(made, ["p04 prepare 7.0.2 written"]);
}

#[test]
fn steps_failure_ends_when_the_shared_geometry_is_made() {
    let _window = one_window();
    let (mut h, dir) = start("steps shared", 4);
    press(&mut h, GEO);
    done(&mut h);
    assert_eq!(at(&mut h, 4)["geometry"], "Failed");
    select(&mut h, 3);
    press(&mut h, GEO);
    done(&mut h);
    assert!(!h.state().make.failed.contains_key("p05"));
    let (made, after) = (
        at(&mut h, 3)["geometry"].clone(),
        at(&mut h, 4)["geometry"].clone(),
    );
    drop(h);
    let mut h = reopened(&dir);
    let again = at(&mut h, 4)["geometry"].clone();
    drop(h);
    remove(dir);
    assert_eq!(after, made);
    assert_eq!(again, made);
}

#[test]
fn steps_failure_ends_when_hec_ras_itself_makes_the_tables() {
    let _window = one_window();
    let (mut h, dir) = start("steps itself", 4);
    press(&mut h, GEO);
    done(&mut h);
    assert_eq!(at(&mut h, 4)["geometry"], "Failed");
    std::thread::sleep(Duration::from_millis(1500));
    fs::write(dir.join("M.g02.hdf"), TABLES).unwrap();
    read_again(&mut h);
    h.run_steps(5);
    let after = at(&mut h, 4)["geometry"].clone();
    drop(h);
    let mut h = reopened(&dir);
    let (again, other) = (at(&mut h, 4), at(&mut h, 3)["geometry"].clone());
    drop(h);
    remove(dir);
    assert_eq!(after, "In the project");
    assert_eq!(other, after);
    assert_eq!(again["geometry"], after);
}

#[test]
fn steps_newer_project_tables_count() {
    let _window = one_window();
    let (mut h, dir) = start("steps newer", 3);
    press(&mut h, GEO);
    done(&mut h);
    assert!(
        at(&mut h, 3)["geometry"]
            .as_str()
            .unwrap()
            .contains("HEC-RAS")
    );
    std::thread::sleep(Duration::from_millis(1500));
    // The person edits the geometry in HEC-RAS, which makes its tables again.
    fs::write(dir.join("M.g02"), "Geom Title=Edited in HEC-RAS\n").unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    fs::write(dir.join("M.g02.hdf"), TABLES).unwrap();
    read_again(&mut h);
    h.run_steps(5);
    let now = at(&mut h, 3);
    drop(h);
    remove(dir);
    let file = now["tables"].as_str().unwrap();
    assert!(!file.contains("fast-unsteady-runs"), "{file}");
}

#[test]
fn steps_what_outdated_files_promise() {
    let _window = one_window();
    let (mut h, dir) = start("steps outdated", 1);
    std::thread::sleep(Duration::from_millis(1500));
    let plan = dir.join("M.p02");
    let text = fs::read_to_string(&plan).unwrap();
    fs::write(&plan, text.replace("Plan Title=", "Plan Title=New ")).unwrap();
    read_again(&mut h);
    h.run_steps(5);
    wait(&mut h, "assessment", checked);
    let said = at(&mut h, 1)["pre-compute_details"].to_string();
    press(&mut h, "Run, Compute");
    done(&mut h);
    let (made, runs) = (records(&dir), h.state().runs.len());
    drop(h);
    remove(dir);
    assert!(!said.contains("will prepare this again") && made.is_empty() && runs == 1);
}

#[test]
fn steps_pre_compute_after_computing_in_hec_ras() {
    let _window = one_window();
    let (mut h, dir) = start("steps computed", 3);
    h.state_mut().hec_ras = true;
    h.run_steps(3);
    press(&mut h, "Run, Compute");
    done(&mut h);
    let now = at(&mut h, 3);
    picture(&mut h, "steps computed in HEC-RAS");
    assert_eq!(at(&mut h, 4)["tables"], now["tables"]);
    drop(h);
    remove(dir);
    for k in ["geometry", "pre-compute"] {
        assert!(now[k].as_str().unwrap().starts_with("HEC-RAS 6.6"), "{now}");
    }
}

#[test]
fn steps_a_drawn_line_is_no_input_of_the_geometry() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("steps line");
    fs::create_dir(dir.join("Features")).unwrap();
    fs::write(dir.join("Features/Profile Lines.shp"), "one").unwrap();
    let mut h = harness(app);
    select(&mut h, 3);
    super::early_tests::looked(&mut h);
    press(&mut h, GEO);
    done(&mut h);
    assert!(
        at(&mut h, 3)["geometry"]
            .as_str()
            .unwrap()
            .contains("HEC-RAS")
    );
    fs::write(dir.join("Features/Profile Lines.shp"), "one and two").unwrap();
    read_again(&mut h);
    h.run_steps(5);
    let now = at(&mut h, 3);
    drop(h);
    remove(dir);
    assert_ne!(now["geometry"], "Inputs changed");
}

#[test]
fn steps_ignore_a_missing_release_in_engine_mode() {
    let _window = one_window();
    let (mut h, dir) = start("steps gone", 3);
    h.state_mut().make.release = Some("5.0.7".into());
    chosen(&mut h, Chosen::SolveAs(Some(Version::V70)));
    h.run_steps(5);
    h.get_by_label_contains("Steps 1 and 2 run in HEC-RAS 7.0.2");
    press(&mut h, GEO);
    done(&mut h);
    assert_eq!(records(&dir), ["p04 geometry 7.0.2 written"]);
    drop(h);
    remove(dir);
}

#[test]
fn steps_prepare_ticked_without_inputs() {
    let _window = one_window();
    let (mut h, dir) = start("steps ticked", 3);
    press(&mut h, "All");
    assert_eq!(h.state().ticked.len(), 6);
    h.state_mut().ticked = ["p03", "p04"].map(String::from).into();
    h.run_steps(5);
    press(&mut h, "Steps");
    press(&mut h, "Pre-compute: 2 plans, HEC-RAS 6.6");
    done(&mut h);
    assert_eq!(
        records(&dir),
        ["p03 prepare 6.6 written", "p04 prepare 6.6 written"]
    );
    drop(h);
    remove(dir);
}

#[test]
fn steps_share_a_failed_geometry() {
    let _window = one_window();
    let (mut h, dir) = start("steps waiting", 4);
    h.state_mut().hec_ras = true;
    h.state_mut().ticked = ["p05", "p06"].map(String::from).into();
    h.run_steps(5);
    press(&mut h, "Steps");
    h.get_all_by_label_contains("Geometry preprocessor")
        .find(|n| n.rect().left() < 700.)
        .unwrap()
        .click();
    h.run_steps(5);
    done(&mut h);
    let a = at(&mut h, 4);
    let b = at(&mut h, 5);
    assert_eq!(a["geometry"], "Failed");
    assert_eq!(b["geometry"], a["geometry"]);
    assert_eq!(b["geometry_details"], a["geometry_details"]);
    drop(h);
    remove(dir);
}

#[test]
fn steps_warn_visibly_before_using_a_missing_file() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("steps missing");
    fs::write(
        dir.join("M.u01"),
        "Flow Title=After\nUse Restart=-1\nRestart Filename=start.rst\n",
    )
    .unwrap();
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    select(&mut h, 3);
    h.get_by_label("Run anyway, Pre-compute");
    h.state_mut().ticked = ["p02", "p04"].map(String::from).into();
    h.run_steps(3);
    h.get_by_label("Run 1 ticked plan");
    h.get_by_label("1 plan left out: Missing: start.rst");
    picture(&mut h, "steps missing");
    press(&mut h, "Missing: start.rst, details of pre-compute");
    h.get_by_label_contains("Run anyway?");
    drop(h);
    remove(dir);
}

#[test]
fn steps_cancel_before_preparing() {
    let _window = one_window();
    let (mut h, dir) = start("steps cancel", 3);
    press(&mut h, "Run, Compute");
    wait(&mut h, "question", |a| a.question().is_some());
    h.run_steps(5);
    h.get_by_label_contains("not prepared yet");
    press(&mut h, "Cancel");
    done(&mut h);
    assert!(records(&dir).is_empty() && h.state().runs.is_empty());
    drop(h);
    remove(dir);
}

#[test]
fn steps_engine_stop_and_guards() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("steps stop engine");
    does(&dir, "02", "never ends");
    let mut h = harness(app);
    select(&mut h, 1);
    wait(&mut h, "assessment", checked);
    press(&mut h, "Run, Compute");
    wait(&mut h, "engine", |a| a.active("p02").is_some());
    let blocked = [GEO, "Run again, Pre-compute"]
        .into_iter()
        .all(|name| h.get_by_label(name).accesskit_node().is_disabled());
    press(&mut h, "Stop, Compute");
    done(&mut h);
    assert!(blocked);
    assert_eq!(h.state().runs[0].status, Status::Cancelled);
    drop(h);
    remove(dir);
}

#[test]
fn steps_narrow_messages_are_inside_the_panel() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("steps narrow");
    let mut h = sized(app, [900., 560.], 1.);
    select(&mut h, 3);
    super::early_tests::looked(&mut h);
    press(&mut h, GEO);
    done(&mut h);
    h.run_steps(6);
    let x = h
        .get_by_label("Run again, Geometry preprocessor")
        .rect()
        .left();
    for width in [230, 200] {
        if width == 200 {
            // Drag the left edge of the plan panel to its minimum.
            let edge = egui::pos2(x - 9., 100.);
            let end = edge + egui::vec2(50., 0.);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for event in [
                egui::Event::PointerMoved(edge),
                button(edge, true),
                egui::Event::PointerMoved(end),
                button(end, false),
            ] {
                h.event(event);
                h.step();
            }
            h.run_steps(6);
            assert!(
                h.get_by_label("Run again, Geometry preprocessor")
                    .rect()
                    .left()
                    >= x + 29.
            );
        }
        h.event(egui::Event::PointerGone);
        h.run_steps(4);
        picture(&mut h, &format!("steps narrow messages {width}"));
        let texts = look::tests::texts(&h.output().shapes);
        assert!(
            texts
                .iter()
                .any(|(t, _)| !t.galley.elided && t.galley.text().contains("HEC-RAS 6.6 · "))
        );
        let messages = h.get_by_label("Messages").rect();
        let show = h.get_by_label("Show tables").rect();
        assert!(messages.top() >= show.bottom() && (messages.left() - show.left()).abs() < 1.);
        assert!(messages.right() <= 884. && show.right() <= 884.);
    }
    drop(h);
    remove(dir);
}

#[test]
fn steps_run_prepared_and_unprepared_together() {
    let _window = one_window();
    let (mut h, dir) = start("steps together", 3);
    h.state_mut().ticked = ["p02", "p04"].map(String::from).into();
    h.run_steps(4);
    press(&mut h, "Run 2 ticked plans");
    wait(&mut h, "one question", |a| a.question().is_some());
    h.get_by_label_contains("p02: ready");
    h.get_by_label("p04: not prepared yet");
    picture(&mut h, "steps together");
    press(&mut h, "Run 2 plans");
    done(&mut h);
    assert_eq!(records(&dir), ["p04 prepare 6.6 written"]);
    let mut ran = h
        .state()
        .runs
        .iter()
        .map(|r| r.plan.clone())
        .collect::<Vec<_>>();
    ran.sort();
    assert_eq!(ran, ["p02", "p04"]);
    drop(h);
    remove(dir);
}

#[test]
fn steps_leave_out_only_the_steady_plan() {
    let _window = one_window();
    let (mut h, dir) = start("steps steady", 3);
    Arc::make_mut(h.state_mut().project.as_mut().unwrap()).plans[0].flow_kind = "steady";
    h.state_mut().ticked = ["p01", "p04"].map(String::from).into();
    h.run_steps(4);
    press(&mut h, "Steps");
    h.get_by_label("1 steady plan left out");
    press(&mut h, "Pre-compute: 1 plan, HEC-RAS 6.6");
    done(&mut h);
    assert_eq!(records(&dir), ["p04 prepare 6.6 written"]);
    drop(h);
    remove(dir);
}

fn agents_geometry(h: &mut Window) {
    call(h, "start_run", json!({"step":"geometry","plan":"p04"})).unwrap();
    wait(h, "approval", |a| {
        a.agent
            .step
            .as_ref()
            .is_some_and(|(_, _, j)| j.ready().is_some())
    });
    press(h, "Allow this run");
    done(h);
}

#[test]
fn steps_status_after_a_persons_later_run() {
    let _window = one_window();
    let (mut h, dir) = start("steps later", 1);
    wait(&mut h, "assessment", checked);
    agents_geometry(&mut h);
    press(&mut h, "Run, Compute");
    done(&mut h);
    let status = call(&mut h, "run_status", json!({})).unwrap();
    assert_eq!(status["latest"]["plan"], "p02", "{status}");
    assert_eq!(status["steps"][0]["plan"], "p04", "{status}");
    select(&mut h, 3);
    press(&mut h, PRE);
    done(&mut h);
    let status = call(&mut h, "run_status", json!({})).unwrap();
    assert_eq!(status["latest"]["step"], "pre-compute", "{status}");
    let steps = status["steps"].as_array().unwrap();
    assert!(
        steps
            .iter()
            .any(|s| s["step"] == "geometry" && s["plan"] == "p04" && s["status"] == "completed"),
        "{status}"
    );
    agents_geometry(&mut h);
    let next = call(&mut h, "run_status", json!({})).unwrap();
    drop(h);
    remove(dir);
    assert_eq!(next["steps"].as_array().unwrap().len(), 1, "{next}");
}

#[test]
fn steps_status_in_another_project() {
    let _window = one_window();
    let (mut h, dir) = start("steps one", 1);
    agents_geometry(&mut h);
    let (other, _) = small_project("steps two");
    let ctx = h.ctx.clone();
    h.state_mut().open_project(&other, &ctx);
    wait(&mut h, "other project", |a| {
        a.project.as_ref().is_some_and(|p| p.path == other) && a.opening.is_none()
    });
    let status = call(&mut h, "run_status", json!({})).unwrap();
    drop(h);
    remove(dir);
    remove(other.parent().unwrap());
    assert_eq!(status["state"], "idle", "{status}");
}

#[test]
fn steps_a_step_ticks_no_plan() {
    let _window = one_window();
    let (mut h, dir) = start("steps tick", 3);
    press(&mut h, "None");
    press(&mut h, "Run, Pre-compute");
    done(&mut h);
    let ticked = h.state().ticked.clone();
    drop(h);
    remove(dir);
    assert!(ticked.is_empty(), "{ticked:?}");
}

fn mixed_versions(first: &str, second: &str, choose: bool) {
    let (mut app, dir) = with_hec_ras("steps mixed");
    fs::remove_file(dir.join("M.p03.tmp.hdf")).unwrap();
    for (n, v) in [("03", first), ("04", second)] {
        let p = dir.join(format!("M.p{n}"));
        let text = fs::read_to_string(&p).unwrap();
        let version = if v == "6.6" { "6.60" } else { "7.02" };
        fs::write(
            p,
            text.replace(
                "Program Version=6.41",
                &format!("Program Version={version}"),
            ),
        )
        .unwrap();
    }
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    select(&mut h, 3);
    super::early_tests::looked(&mut h);
    h.state_mut().ticked = ["p03", "p04"].map(String::from).into();
    h.run_steps(4);
    press(&mut h, "Run 2 ticked plans");
    wait(&mut h, "question", |a| a.question().is_some());
    h.run_steps(4);
    for (n, v) in [("03", first), ("04", second)] {
        h.get_by_label(&format!("p{n}: not prepared yet, as {v}"));
    }
    let both = list_that_shows("6.6 and 7.0.2");
    h.get(both);
    if choose {
        pick(&mut h, "6.6 and 7.0.2", "6.6");
    } else if first == "6.6" {
        picture(&mut h, "steps two versions");
    }
    press(&mut h, "Run 2 plans");
    done(&mut h);
    let [a, b] = if choose { ["6.6"; 2] } else { [first, second] };
    assert_eq!(
        records(&dir),
        [
            format!("p03 prepare {a} written"),
            format!("p04 prepare {b} written")
        ]
    );
    for (n, v) in [("p03", a), ("p04", b)] {
        let run = h.state().runs.iter().find(|r| r.plan == n).unwrap();
        assert_eq!(run.solved_as().unwrap().release(), v);
    }
    drop(h);
    remove(dir);
}

#[test]
fn steps_two_versions() {
    let _window = one_window();
    mixed_versions("6.6", "7.0.2", false);
    mixed_versions("7.0.2", "6.6", false);
    mixed_versions("7.0.2", "6.6", true);
}

fn installed(names: &[&str], version: Option<Version>) -> (Window, PathBuf) {
    let (mut app, dir) = with_hec_ras("steps releases");
    let Some(Job::Ready(t)) = &mut app.make.tools else {
        panic!()
    };
    t.releases = names
        .iter()
        .map(|name| ras_gui_core::native::Release {
            name: (*name).into(),
            exe: PathBuf::new(),
        })
        .collect();
    if version.is_none() {
        app.engine = None;
        app.about = None;
    }
    let mut h = harness(app);
    select(&mut h, 3);
    if version.is_some() {
        chosen(&mut h, Chosen::SolveAs(version));
        super::early_tests::looked(&mut h);
    }
    h.run_steps(5);
    (h, dir)
}

fn page(names: &[&str], version: Option<Version>, release: &str) {
    let (mut h, dir) = installed(names, version);
    h.get_by_label_contains(&format!("Steps 1 and 2 run in HEC-RAS {release}"));
    if release == "7.0.1" {
        picture(&mut h, "steps 701");
    }
    press(&mut h, PRE);
    done(&mut h);
    assert_eq!(records(&dir), [format!("p04 prepare {release} written")]);
    drop(h);
    remove(dir);
}
#[test]
fn steps_only_701() {
    let _window = one_window();
    page(&["7.0.1"], Some(Version::V70), "7.0.1");
}
#[test]
fn steps_only_65() {
    let _window = one_window();
    page(&["6.5"], Some(Version::V66), "6.5");
}
#[test]
fn steps_without_engine() {
    let _window = one_window();
    page(&["6.4.1"], None, "6.4.1");
}

#[test]
fn steps_one_file_one_age() {
    let _window = one_window();
    let (mut h, dir) = start("steps age", 3);
    h.state_mut().hec_ras = true;
    h.run_steps(3);
    press(&mut h, "Run, Compute");
    done(&mut h);
    std::thread::sleep(Duration::from_millis(1500));
    fs::write(dir.join("M.g02"), "Geom Title=Edited\n").unwrap();
    read_again(&mut h);
    h.run_steps(5);
    let now = at(&mut h, 3);
    drop(h);
    remove(dir);
    assert_eq!(now["pre-compute"], "Inputs changed", "{now}");
    assert_eq!(now["compute"], "Inputs changed", "{now}");
}

#[test]
fn steps_641_and_702() {
    let _window = one_window();
    page(&["6.4.1", "7.0.2"], Some(Version::V66), "7.0.2");
}

#[test]
fn steps_65_and_702() {
    let _window = one_window();
    page(&["6.5", "7.0.2"], Some(Version::V66), "7.0.2");
}

fn question_with(release: &str, version: Version) {
    let (mut h, dir) = installed(&[release], Some(version));
    h.state_mut().ticked = ["p02", "p04"].map(String::from).into();
    h.run_steps(4);
    press(&mut h, "Run 2 ticked plans");
    wait(&mut h, "question", |a| a.question().is_some());
    h.run_steps(4);
    h.get_by_label("Pre-compute and run as");
    h.get_by_label(&format!(
        "p04: not prepared yet, as {}, prepared with HEC-RAS {release}",
        version.release()
    ));
    if release == "7.0.1" {
        picture(&mut h, "steps question 701");
    }
    press(&mut h, "Run 2 plans");
    done(&mut h);
    assert_eq!(records(&dir), [format!("p04 prepare {release} written")]);
    for plan in ["p02", "p04"] {
        let r = h.state().runs.iter().find(|r| r.plan == plan).unwrap();
        assert_eq!(r.solved_as(), Some(version));
        assert_eq!(r.status, Status::Written);
    }
    drop(h);
    remove(dir);
}

#[test]
fn steps_question_701() {
    let _window = one_window();
    question_with("7.0.1", Version::V70);
}

#[test]
fn steps_question_65() {
    let _window = one_window();
    question_with("6.5", Version::V66);
}

#[test]
fn steps_disabled_reason() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("steps disabled");
    fs::write(
        dir.join("M.u01"),
        "Flow Title=Storm\nUse Restart=-1\nRestart Filename=start.rst\n",
    )
    .unwrap();
    open(&mut app, &dir.join("M.prj"));
    app.hec_ras = true;
    app.ticked = ["p04".into()].into();
    let mut h = harness(app);
    select(&mut h, 3);
    let reason = "1 plan left out: Missing: start.rst";
    h.get_by_label(reason);
    let button = h.get_by_label("Run ticked plans");
    assert!(button.accesskit_node().is_disabled());
    assert_eq!(
        button.accesskit_node().description().as_deref(),
        Some(reason)
    );
    button.hover();
    h.run_steps(20);
    assert_eq!(h.get_all_by_label(reason).count(), 2);
    picture(&mut h, "steps disabled reason");
    drop(h);
    remove(dir);
}

const KEEP: &str = "Keep the 2D mesh";
const RETRY: &str = "Try again, keeping the mesh";

fn mesh_project(name: &str, fails: bool) -> (App, PathBuf) {
    let (mut app, dir) = with_hec_ras(name);
    app.make.release = Some("6.6".into());
    app.hec_ras = true;
    fs::write(
        dir.join("M.g02"),
        "Geom Title=After\nStorage Area Is2D=-1\n",
    )
    .unwrap();
    if fails {
        let p = dir.join("M.p04");
        fs::write(&p, fs::read_to_string(&p).unwrap() + "Fake=mesh\n").unwrap();
    }
    open(&mut app, &dir.join("M.prj"));
    (app, dir)
}

pub(super) fn start_mesh_job(h: &mut Window) {
    ready_to_start(h);
    press(h, "Start job");
    assert!(
        h.state().before.is_none(),
        "the click did not start the job"
    );
}

pub(super) fn ready_to_start(h: &mut Window) {
    for _ in 0..100 {
        h.step();
        if !h.get_by_label("Start job").accesskit_node().is_disabled() {
            h.run_steps(3);
            return;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    panic!("Start job stayed disabled");
}

fn keeping(h: &Window) -> bool {
    h.get_by_label(KEEP).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

#[test]
fn keep_mesh_old_version() {
    let _window = one_window();
    for (name, size, scale) in [("small", [900., 560.], 2.), ("wide", [1280., 720.], 1.)] {
        let (mut app, dir) = mesh_project(name, false);
        let Some(Job::Ready(tools)) = &mut app.make.tools else {
            panic!()
        };
        let python = dir.join("python-old.exe");
        fs::copy(&app.engine.as_ref().unwrap().exe, &python).unwrap();
        let found = native::Tools::find_with(Some(&python));
        assert_eq!(found.python.as_ref(), Some(&python));
        tools.mesh_problem = found.mesh_problem;
        let mut h = sized(app, size, scale);
        select(&mut h, 3);
        press(&mut h, PRE);
        h.run_steps(5);
        h.get_by_label_contains("0.96.2");
        assert!(h.get_by_label(KEEP).accesskit_node().is_disabled());
        assert!(!keeping(&h));
        picture(&mut h, &format!("mesh old {name}"));
        press(&mut h, "Cancel");
        let new = dir.join("python-new.exe");
        fs::copy(python, &new).unwrap();
        let found = native::Tools::find_with(Some(&new));
        assert_eq!(found.python.as_ref(), Some(&new));
        let Some(Job::Ready(tools)) = &mut h.state_mut().make.tools else {
            panic!()
        };
        tools.mesh_problem = found.mesh_problem;
        press(&mut h, PRE);
        h.run_steps(4);
        assert!(!h.get_by_label(KEEP).accesskit_node().is_disabled());
        drop(h);
        remove(dir);
    }
}

#[test]
fn keep_mesh_retry_asks_first() {
    let _window = one_window();
    for (name, size, scale) in [("small", [900., 560.], 2.), ("wide", [1280., 720.], 1.)] {
        let (app, dir) = mesh_project(name, true);
        let mut h = sized(app, size, scale);
        select(&mut h, 3);
        press(&mut h, PRE);
        h.run_steps(5);
        assert!(!keeping(&h) && !h.state().busy());
        picture(&mut h, &format!("mesh question {name}"));
        start_mesh_job(&mut h);
        done(&mut h);
        h.get_by_label(RETRY);
        assert!(!h.state().make.working());
        picture(&mut h, &format!("mesh retry {name}"));
        press(&mut h, RETRY);
        h.run_steps(5);
        assert!(keeping(&h) && !h.state().busy());
        start_mesh_job(&mut h);
        done(&mut h);
        assert!(h.query_by_label(RETRY).is_none());
        drop(h);
        remove(dir);
    }
}

#[test]
fn keep_mesh_shared_geometry_and_old_record() {
    let _window = one_window();
    let (app, dir) = mesh_project("mesh shared", false);
    let mut h = harness(app);
    select(&mut h, 3);
    press(&mut h, PRE);
    h.run_steps(4);
    press(&mut h, KEEP);
    start_mesh_job(&mut h);
    done(&mut h);
    let first = records(&dir);
    assert_eq!(first, ["p04 prepare 6.6 written"]);
    prepare_ticked(&mut h, &["p02", "p03", "p04"], 3);
    assert!(keeping(&h));
    h.get_by_label("Already kept for p04.");
    press(&mut h, "Cancel");
    press(&mut h, "Steps");
    h.get_by_label_contains("Geometry preprocessor: 2 geometries")
        .click();
    h.run_steps(4);
    assert!(keeping(&h));
    h.get_by_label("Already kept for p04.");
    press(&mut h, "Cancel");
    assert_eq!(records(&dir), first);
    prepare_ticked(&mut h, &["p02", "p03", "p04"], 3);
    start_mesh_job(&mut h);
    done(&mut h);
    let project = h.state().project.as_ref().unwrap();
    let runs = native::runs(&project.runs_dir(), &project.path);
    assert_eq!(runs.len(), 4);
    for r in runs {
        assert_eq!(r.mesh_kept, (r.plan != "p02").then_some(true));
        let file = r.folder.join("run.json");
        let mut row: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        row.as_object_mut().unwrap().remove("mesh_kept");
        fs::write(file, row.to_string()).unwrap();
    }
    read_again(&mut h);
    let detail = at(&mut h, 3)["pre-compute_details"].to_string();
    assert!(!detail.contains("2D mesh"), "{detail}");
    assert!(!at(&mut h, 1).to_string().contains("2D mesh"));
    prepare_ticked(&mut h, &["p03", "p04"], 2);
    assert!(!keeping(&h));
    drop(h);
    remove(dir);
}

#[test]
fn keep_mesh_unrelated_failure() {
    let _window = one_window();
    let (app, dir) = mesh_project("mesh other", false);
    let mut h = harness(app);
    select(&mut h, 4);
    press(&mut h, PRE);
    h.run_steps(5);
    start_mesh_job(&mut h);
    done(&mut h);
    assert_eq!(steps(&mut h)["pre-compute"], "Failed");
    assert!(h.query_by_label(RETRY).is_none());
    drop(h);
    remove(dir);
}

#[test]
fn keep_mesh_each_step_and_agent() {
    let _window = one_window();
    let (app, dir) = mesh_project("mesh steps", false);
    let files = || {
        let mut all = std::collections::BTreeMap::new();
        for item in fs::read_dir(&dir).unwrap().flatten() {
            if item.path().is_file() {
                let hash = ras_gui_core::native::Texts::hash(&item.path(), &false.into(), &|_| {})
                    .unwrap();
                all.insert(item.file_name(), hash);
            }
        }
        all
    };
    let original = files();
    let mut h = harness(app);
    select(&mut h, 3);
    for (step, button) in [
        ("geometry", GEO),
        ("pre-compute", PRE),
        ("compute", "Run, Compute"),
    ] {
        press(&mut h, button);
        h.run_steps(5);
        assert_eq!(keeping(&h), step == "compute");
        if !keeping(&h) {
            press(&mut h, KEEP);
        }
        start_mesh_job(&mut h);
        done(&mut h);
        let s = steps(&mut h);
        assert!(
            s[format!("{step}_details")]
                .as_str()
                .unwrap()
                .contains("Keep the 2D mesh: on"),
            "{s}"
        );
        assert_eq!(original, files());
    }
    for (choice, expected) in [
        (Value::Null, "on"),
        (json!(false), "off"),
        (json!(true), "on"),
    ] {
        call(
            &mut h,
            "start_run",
            json!({"step":"compute","plan":"p04","keep_mesh":choice}),
        )
        .unwrap();
        wait(&mut h, "approval", |a| {
            a.agent
                .step
                .as_ref()
                .is_some_and(|(_, _, r)| r.ready().is_some())
        });
        h.get_by_label(&format!("Keep the 2D mesh: {expected}"));
        press(&mut h, "Allow this run");
        done(&mut h);
        assert_eq!(
            call(&mut h, "run_status", json!({})).unwrap()["latest"]["keep_mesh"],
            expected == "on"
        );
        assert_eq!(original, files());
    }
    drop(h);
    remove(dir);
}

fn copy_names(dir: &Path, start: &str) -> Vec<String> {
    let own = format!("{start}{}-", std::process::id());
    let all = fs::read_dir(dir.parent().unwrap()).unwrap().flatten();
    let all = all.map(|e| e.file_name().to_string_lossy().into_owned());
    all.filter(|n| n.starts_with(&own)).collect()
}

/// Whether a whole copy of the project is made although only the Rust program works.
#[test]
fn keep_mesh_rust_without_copy() {
    let _window = one_window();
    let mut copied = Vec::new();
    for two_d in [false, true] {
        let (mut app, dir) = mesh_project(
            if two_d {
                "trial rust 2d"
            } else {
                "trial rust 1d"
            },
            false,
        );
        if !two_d {
            fs::write(dir.join("M.g02"), "Geom Title=After\n").unwrap();
            open(&mut app, &dir.join("M.prj"));
        }
        let rust = dir.join("fast-precompute.exe");
        fs::copy(&app.engine.as_ref().unwrap().exe, &rust).unwrap();
        let Some(Job::Ready(tools)) = &mut app.make.tools else {
            panic!()
        };
        tools.precompute = Some(rust);
        app.make.release = Some("7.0.2".into());
        let mut h = harness(app);
        select(&mut h, 5);
        press(&mut h, PRE);
        h.run_steps(5);
        if two_d {
            h.get_by_label_contains("Rust Pre-compute does not lock");
            start_mesh_job(&mut h);
        }
        let start = Instant::now();
        while copy_names(&dir, ".pre-compute-of-M-").is_empty() {
            assert!(start.elapsed().as_secs() < 30);
            h.step();
        }
        copied.push(!copy_names(&dir, ".hec-ras-copy-of-M-").is_empty());
        h.state_mut().stop_hec_ras();
        done(&mut h);
        drop(h);
        remove(dir);
    }
    assert_eq!(copied, [false, false], "1D, 2D");
}

/// Kept before, and RAS Commander is too old now: what a person gets and what an agent gets.
#[test]
fn keep_mesh_prior_with_old_python() {
    let _window = one_window();
    let (app, dir) = mesh_project("trial old", false);
    let mut h = harness(app);
    select(&mut h, 3);
    press(&mut h, PRE);
    h.run_steps(4);
    press(&mut h, KEEP);
    start_mesh_job(&mut h);
    done(&mut h);
    let Some(Job::Ready(tools)) = &mut h.state_mut().make.tools else {
        panic!()
    };
    tools.mesh_problem = Some("Keeping the mesh needs RAS Commander 0.130.0.".into());
    press(&mut h, "Run again, Pre-compute");
    h.run_steps(4);
    assert!(!keeping(&h));
    press(&mut h, "Cancel");
    h.run_steps(4);
    let said = call(
        &mut h,
        "start_run",
        json!({"step":"pre-compute","plan":"p04"}),
    );
    let reply = said.unwrap();
    assert_eq!(reply["keep_mesh"], false);
    assert!(reply["reason"].as_str().unwrap().contains("0.130.0"));
    wait(&mut h, "approval", |a| {
        a.agent.step.as_ref().unwrap().2.ready().is_some()
    });
    h.get_by_label("Keep the 2D mesh: off");
    h.get_by_label("Keeping the mesh needs RAS Commander 0.130.0.");
    press(&mut h, "Allow this run");
    done(&mut h);
    assert_eq!(
        call(&mut h, "run_status", json!({})).unwrap()["latest"]["keep_mesh"],
        false
    );
    drop(h);
    remove(dir);
}

#[test]
fn keep_mesh_agent_refusals() {
    let _window = one_window();
    let (app, dir) = mesh_project("agent refusals", false);
    let mut h = harness(app);
    let mut reject = |request, reason: &str| {
        let err = call(&mut h, "start_run", request).unwrap_err();
        assert!(err.contains(reason), "{err}");
    };
    reject(
        json!({"step":"pre-compute","plan":"p02","keep_mesh":true}),
        "2D area",
    );
    reject(json!({"plan":"p04","keep_mesh":true}), "HEC-RAS steps only");
    let Some(Job::Ready(tools)) = &mut h.state_mut().make.tools else {
        panic!()
    };
    tools.mesh_problem = Some("needs Shapely 2".into());
    assert_eq!(
        call(
            &mut h,
            "start_run",
            json!({"step":"geometry","plan":"p04","keep_mesh":true})
        )
        .unwrap_err(),
        "needs Shapely 2"
    );
    drop(h);
    remove(dir);
}

#[test]
fn keep_mesh_agent_rust_card() {
    let _window = one_window();
    let (mut app, dir) = mesh_project("rust card", false);
    let Some(Job::Ready(tools)) = &mut app.make.tools else {
        panic!()
    };
    tools.precompute = Some(app.engine.as_ref().unwrap().exe.clone());
    app.make.release = Some("7.0.2".into());
    let mut h = harness(app);
    let reply = call(
        &mut h,
        "start_run",
        json!({"step":"pre-compute","plan":"p04","keep_mesh":true}),
    )
    .unwrap();
    wait(&mut h, "approval", |a| {
        a.agent.step.as_ref().unwrap().2.ready().is_some()
    });
    h.get_by_label("Only HEC-RAS locks the mesh. Rust Pre-compute does not.");
    h.get_by_label("Keep the 2D mesh: on");
    picture(&mut h, "mesh rust agent");
    assert_eq!(reply["keep_mesh"], true);
    drop(h);
    remove(dir);
}

#[test]
fn keep_mesh_question_checks_texts() {
    let _window = one_window();
    let (app, dir) = mesh_project("mesh consent", false);
    let mut h = harness(app);
    select(&mut h, 3);
    press(&mut h, PRE);
    wait(&mut h, "reading", |a| a.before.is_some());
    for _ in 0..100 {
        h.step();
        if !h.get_by_label("Start job").accesskit_node().is_disabled() {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(!h.get_by_label("Start job").accesskit_node().is_disabled());
    fs::write(
        dir.join("M.g02"),
        "Geom Title=Edited\nStorage Area Is2D=-1\n",
    )
    .unwrap();
    start_mesh_job(&mut h);
    done(&mut h);
    assert!(!records(&dir).iter().any(|s| s.contains("written")));
    assert!(steps(&mut h).to_string().to_lowercase().contains("changed"));
    drop(h);
    remove(dir);
}

fn edited_mesh(name: &str) -> (App, PathBuf) {
    let (mut app, dir) = mesh_project(name, false);
    fs::write(dir.join("M.g02.hdf"), TABLES).unwrap();
    fs::File::options()
        .write(true)
        .open(dir.join("M.g02.hdf"))
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
        .unwrap();
    open(&mut app, &dir.join("M.prj"));
    (app, dir)
}

#[test]
fn keep_mesh_edits_and_run_card() {
    let _window = one_window();
    let (app, dir) = edited_mesh("mesh edit");
    let mut h = harness(app);
    select(&mut h, 3);
    press(&mut h, "Run, Compute");
    h.run_steps(4);
    let warning = "Edits made after the mesh was stored are not used if they reshape it.";
    assert!(h.query_by_label(warning).is_none());
    press(&mut h, KEEP);
    h.get_by_label(warning);
    picture(&mut h, "mesh edits");
    press(&mut h, KEEP);
    assert!(h.query_by_label(warning).is_none());
    start_mesh_job(&mut h);
    done(&mut h);
    press(&mut h, "Runs and results");
    h.run_steps(6);
    h.get_by_label("Keep the 2D mesh: off");
    picture(&mut h, "mesh run card");
    drop(h);
    remove(dir);
}

#[test]
fn keep_mesh_refusal_on_plan_and_no_old_messages() {
    let _window = one_window();
    for mode in ["refusal", "different", "face"] {
        let (mut app, dir) = mesh_project(mode, false);
        let plan = dir.join("M.p04");
        fs::write(
            &plan,
            fs::read_to_string(&plan).unwrap() + &format!("Fake={mode}\n"),
        )
        .unwrap();
        fs::write(
            dir.join("M.p04.computeMsgs.txt"),
            "Old cell(s) with more than 8 sides.",
        )
        .unwrap();
        open(&mut app, &dir.join("M.prj"));
        let mut h = harness(app);
        select(&mut h, 3);
        press(&mut h, PRE);
        h.run_steps(4);
        if mode == "refusal" {
            press(&mut h, KEEP);
        }
        start_mesh_job(&mut h);
        done(&mut h);
        let why = steps(&mut h)["pre-compute_details"].to_string();
        assert!(!why.contains("Old cell"), "{why}");
        assert_eq!(h.query_by_label(RETRY).is_some(), mode == "face");
        if mode == "refusal" {
            assert!(!why.contains("2D mesh"), "{why}");
            h.get_by_label_contains("HEC-RAS was not started.");
            h.get_by_label_contains("Open the geometry in RAS Mapper");
            picture(&mut h, "mesh refused");
        } else if mode == "face" {
            assert!(h.query_by_label_contains("found a cell").is_none());
        }
        drop(h);
        remove(dir);
    }
}

#[test]
fn keep_mesh_before_another_job_ends() {
    let _window = one_window();
    let (mut app, dir) = mesh_project("other job", false);
    let plan = dir.join("M.p04");
    fs::write(&plan, fs::read_to_string(&plan).unwrap() + "Fake=slow\n").unwrap();
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    select(&mut h, 3);
    press(&mut h, "Run, Compute");
    start_mesh_job(&mut h);
    wait(&mut h, "HEC-RAS", |a| a.make.stage("p04") == Some(true));
    select(&mut h, 4);
    press(&mut h, PRE);
    h.run_steps(4);
    press(&mut h, KEEP);
    assert!(keeping(&h) && h.state().make.working());
    wait(&mut h, "p04 finished", |a| {
        !a.make.working() && a.make.refresh.is_none()
    });
    assert!(keeping(&h));
    assert_eq!(records(&dir), ["p04 compute 6.6 written"]);
    start_mesh_job(&mut h);
    done(&mut h);
    // The stand-in fails p05 after it receives the choice.
    let project = h.state().project.as_ref().unwrap();
    let runs = native::runs(&project.runs_dir(), &project.path);
    let run = runs.iter().find(|r| r.plan == "p05").unwrap();
    assert_eq!(run.task, native::Task::Prepare);
    assert_eq!(run.mesh_kept, Some(true));
    drop(h);
    remove(dir);
}

#[test]
fn keep_mesh_before_start_explains_the_wait() {
    let _window = one_window();
    let (app, dir) = mesh_project("mesh wait", false);
    let mut h = harness(app);
    select(&mut h, 3);
    press(&mut h, PRE);
    let (_sender, answer) = std::sync::mpsc::channel();
    h.state_mut().make.refresh = Some(Job::Working(answer));
    h.run_steps(6);
    assert!(h.get_by_label("Start job").accesskit_node().is_disabled());
    h.get_by_label("Reading the project again");
    picture(&mut h, "mesh waiting");
    drop(h);
    remove(dir);
}

#[test]
fn keep_mesh_agent_warns_about_edits_only_when_on() {
    let _window = one_window();
    let (app, dir) = edited_mesh("agent mesh edit");
    let mut h = harness(app);
    for keep in [false, true] {
        call(
            &mut h,
            "start_run",
            json!({"step":"pre-compute","plan":"p04","keep_mesh":keep}),
        )
        .unwrap();
        wait(&mut h, "approval", |a| {
            a.agent.step.as_ref().unwrap().2.ready().is_some()
        });
        let text = "Edits made after the mesh was stored are not used if they reshape it.";
        assert_eq!(h.query_by_label(text).is_some(), keep);
        if keep {
            picture(&mut h, "mesh agent edits");
        }
        press(&mut h, "Decline");
    }
    drop(h);
    remove(dir);
}

#[test]
fn keep_mesh_on_a_run_outlives_the_plan() {
    let _window = one_window();
    let (app, dir) = mesh_project("mesh past", false);
    let mut h = harness(app);
    select(&mut h, 3);
    press(&mut h, "Run, Compute");
    h.run_steps(4);
    start_mesh_job(&mut h);
    done(&mut h);
    press(&mut h, "Runs and results");
    h.run_steps(6);
    h.get_by_label("Keep the 2D mesh: off");
    select(&mut h, 1);
    for state in [Some(false), None] {
        let project = Arc::make_mut(h.state_mut().project.as_mut().unwrap());
        project.plans[3].two_d = state;
        h.run_steps(3);
        h.get_by_label("Keep the 2D mesh: off");
    }
    Arc::make_mut(h.state_mut().project.as_mut().unwrap())
        .plans
        .remove(3);
    h.run_steps(3);
    h.get_by_label("Keep the 2D mesh: off");
    drop(h);
    remove(dir);
}

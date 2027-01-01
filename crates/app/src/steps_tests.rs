//! Drive each step independently, including across a change to the window between press and release.
use super::small_window_tests::sized;
use super::tests::*;
use super::*;
use egui_kittest::{Harness, kittest::Queryable as _};
use ras_gui_core::commands::Command;

use serde_json::{Value, json};
use std::fs;

const GEO: &str = "Run Geometry preprocessor";
const PRE: &str = "Run Pre-compute";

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
    call(h, "project_state", json!({})).unwrap()["plans"][i]["steps"].clone()
}

fn done(h: &mut Window) {
    wait(h, "step", |a| {
        !a.make.working() && a.before.is_none() && !a.busy()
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
    for name in [GEO, PRE, "Run plan"] {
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
    for label in [
        "Details of geometry",
        "Show tables",
        "Details of pre-compute",
        "Details of compute",
    ] {
        let at = h.get_by_label(label).rect().left();
        assert!((at - left).abs() <= 1., "{label} at {at}, expected {left}");
    }
    picture(&mut h, "steps tables");
    press(&mut h, "Details of geometry");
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
    press(&mut h, "Run plan");
    done(&mut h);
    assert_eq!(h.state().runs.len(), 1);
    assert_eq!(h.state().runs[0].status, Status::Written);
    picture(&mut h, "steps computed");
    press(&mut h, PRE);
    done(&mut h);
    assert_eq!(h.state().runs.len(), 1);
    drop(h);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn missing_files_get_a_question_before_computing() {
    let _window = one_window();
    let (mut h, dir) = start("first prepare", 3);
    press(&mut h, "Run plan");
    picture(&mut h, "steps question");
    assert!(!h.state().make.working());
    press(&mut h, "Pre-compute and run");
    done(&mut h);
    assert_eq!(h.state().runs.len(), 1);
    drop(h);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn steps_stay_under_the_pointer() {
    let _window = one_window();
    for (i, name) in ["Run 1 ticked plan", "Run plan", GEO, PRE]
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
        fs::remove_dir_all(dir).unwrap();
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
    h.get_by_label("3 geometries of 7 plans");
    picture(&mut h, "steps seven");
    press(&mut h, "Geometry preprocessor only");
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
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn steps_work_stop_and_fail_independently() {
    let _window = one_window();
    let (mut h, dir) = start("three stops", 5);
    h.state_mut().hec_ras = true;
    for (run, stop, key) in [
        (GEO, "Stop Geometry preprocessor", "geometry"),
        (PRE, "Stop Pre-compute", "pre-compute"),
        ("Run plan", "Stop Compute", "compute"),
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
        press(&mut h, &format!("Details of {key}"));
        h.get_all_by_label_contains("no files").next().unwrap();
        picture(&mut h, &format!("steps reason {key}"));
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
    }
    drop(h);
    fs::remove_dir_all(dir).unwrap();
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
            for name in [GEO, PRE, "Run plan"] {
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
        fs::remove_dir_all(dir).unwrap();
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
    press(&mut h, "Stop Compute");
    done(&mut h);
    drop(h);
    fs::remove_dir_all(prj.parent().unwrap().parent().unwrap()).unwrap();
}

#[test]
fn steps_agent_requests_are_only_requests() {
    let _window = one_window();
    let (mut h, dir) = start("step permission", 3);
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
        h.run_steps(5);
        assert!(!h.state().busy() && !h.state().make.working());
        press(&mut h, "Decline");
        assert_eq!(
            call(&mut h, "run_status", json!({})).unwrap()["state"],
            "declined"
        );
        call(&mut h, "start_run", ask).unwrap();
        h.run_steps(4);
        picture(&mut h, &format!("steps agent {step}"));
        press(&mut h, "Allow this run");
        done(&mut h);
        let state = steps(&mut h);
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
    fs::remove_dir_all(dir).unwrap();
}

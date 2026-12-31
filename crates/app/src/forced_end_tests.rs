//! Jobs of HEC-RAS whose window was ended by force, or that go on in another window.

use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ras_gui_core::commands::{Command, StartRun};
use ras_gui_core::native::{HecRas, Order, Release, Task, Work};
use serde_json::json;
use std::process::Child;
use std::time::{Duration, Instant};

const SETTLE: &str = "It isn't running any more";

/// The folder with the project's folder.
fn beside(prj: &Path) -> &Path {
    prj.parent().unwrap().parent().unwrap()
}

/// Not a test of its own: the window that the others end by force.
#[test]
fn start_in_another_process() {
    let Some(prj) = std::env::var_os("DESKTOP_HEC_RAS_TEST") else {
        return;
    };
    let prj = PathBuf::from(prj);
    let exe = std::env::current_exe().unwrap();
    let target = exe.parent().unwrap().parent().unwrap();
    let stand_in = target.join("examples/fake_engine.exe");
    let order = Order {
        runs_dir: prj.with_file_name("fast-unsteady-runs"),
        notes: beside(&prj).join("settings/attempts"),
        plans: vec![prj.with_extension("p07")],
        project: prj,
        task: Task::Compute,
        hec_ras: Ok(HecRas {
            release: Release {
                name: "6.6".into(),
                exe: stand_in.clone(),
            },
            python: stand_in,
        }),
        precompute: None,
    };
    let mut work = Work::start(order, || ());
    let start = Instant::now();
    while work.finished().is_none() {
        assert!(start.elapsed().as_secs() < 60);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A window that computes plan p07 in HEC-RAS, which goes on until a file `go` is beside the project,
/// and a project that isn't open in this window yet.
fn elsewhere(name: &str) -> (Child, App, PathBuf) {
    let beside = std::env::temp_dir().join(format!("ras-gui-{name}"));
    let _ = std::fs::remove_dir_all(&beside);
    let (mut app, dir) = with_hec_ras(&format!("{name}/model"));
    let prj = dir.join("M.prj");
    let listed = std::fs::read_to_string(&prj).unwrap();
    std::fs::write(&prj, listed + "Plan File=p07\n").unwrap();
    let text = std::fs::read_to_string(dir.join("M.p04")).unwrap();
    std::fs::write(dir.join("M.p07"), text.replace("04", "07")).unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "forced_end_tests::start_in_another_process"])
        .env("DESKTOP_HEC_RAS_TEST", &prj)
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !beside.join("hec-ras.pid").exists() {
        assert!(start.elapsed().as_secs() < 30);
        std::thread::sleep(Duration::from_millis(20));
    }
    app.settings.file = Some(beside.join("settings/settings.json"));
    app.project = None;
    (child, app, prj)
}

/// Opens the project, and selects the plan that is being computed.
fn look_at(mut app: App, prj: &Path) -> Harness<'static, App> {
    open(&mut app, prj);
    app.below = Some(Tab::Runs);
    let mut h = harness(app);
    let ctx = egui::Context::default();
    h.state_mut().select(6, &ctx);
    h.run_steps(4);
    assert_eq!(h.state().plan().unwrap().number, "p07");
    h
}

/// What an agent is told.
fn state(h: &mut Harness<'static, App>) -> serde_json::Value {
    let ctx = egui::Context::default();
    let state = h.state_mut().perform(Command::ProjectState, &ctx);
    state.unwrap().value
}

/// Fails unless a second run of the plan is refused in the same words everywhere.
fn assert_busy(h: &mut Harness<'static, App>, words: &str) {
    let app = h.state();
    let why = app.not_now(&[app.plan().unwrap()]).unwrap();
    assert!(why.contains(words), "{why}");
    let ask = Command::StartRun(StartRun {
        plan: Some("p07".into()),
        ..Default::default()
    });
    let ctx = egui::Context::default();
    assert!(h.state_mut().perform(ask, &ctx).is_err());
}

/// The one result that is there at the end, and nothing beside the project.
fn assert_finished(h: &Harness<'static, App>, prj: &Path) {
    let runs = &h.state().project.as_ref().unwrap().hec_ras_runs;
    let [run] = &runs[..] else { panic!("{runs:?}") };
    assert_eq!((&*run.plan, run.status()), ("p07", Status::Written));
    assert!(run.output.as_ref().unwrap().is_file());
    assert_nothing_beside(prj);
}

fn assert_nothing_beside(prj: &Path) {
    let names = std::fs::read_dir(beside(prj)).unwrap().flatten();
    let copy = |e: std::fs::DirEntry| e.file_name().to_string_lossy().starts_with('.');
    assert!(!names.map(copy).any(|copy| copy));
}

/// Until the window that had it is gone, and this one looks after it.
fn taken_over(h: &mut Harness<'static, App>) {
    let start = Instant::now();
    wait(h, "automatic takeover", |a| {
        assert!(start.elapsed().as_secs() < 20, "no automatic takeover");
        a.make.work.is_some()
    });
}

#[test]
fn hec_ras_goes_on_in_a_new_window_and_its_results_are_kept() {
    let _window = one_window();
    let (mut child, app, prj) = elsewhere("hec-ras-reopened");
    child.kill().unwrap();
    child.wait().unwrap();
    let mut h = look_at(app, &prj);
    taken_over(&mut h);
    h.get_by_label("HEC-RAS is working");
    h.get_by_label("Stop HEC-RAS");
    assert!(h.query_by_label(SETTLE).is_none());
    assert_eq!(h.state().make.stage("p07"), Some(true));
    let now = state(&mut h)["hec_ras_now"].clone();
    assert!(now.as_str().unwrap().contains("computing p07"), "{now}");
    assert_busy(&mut h, "p07");
    picture(&mut h, "HEC-RAS in a reopened window");
    std::fs::write(beside(&prj).join("go"), "").unwrap();
    wait(&mut h, "its end", |a| !a.make.working());
    assert_eq!(h.state().error(), None);
    assert_finished(&h, &prj);
    picture(&mut h, "HEC-RAS finished in a reopened window");
    drop(h);
    std::fs::remove_dir_all(beside(&prj)).unwrap();
}

#[test]
fn hec_ras_in_another_window_is_taken_over_when_that_is_gone_and_can_be_stopped() {
    let _window = one_window();
    let (mut child, app, prj) = elsewhere("hec-ras-elsewhere");
    let mut h = look_at(app, &prj);
    assert!(h.state().make.work.is_none());
    assert!(h.query_by_label("Stop HEC-RAS").is_none() && h.query_by_label(SETTLE).is_none());
    assert!(h.query_all_by_label_contains("another window").count() > 0);
    assert_busy(&mut h, "another window");
    picture(&mut h, "HEC-RAS in another window");
    child.kill().unwrap();
    child.wait().unwrap();
    taken_over(&mut h);
    press(&mut h, "Stop HEC-RAS");
    wait(&mut h, "stop", |a| !a.make.working());
    assert_eq!(h.state().error(), None);
    let app = h.state();
    let runs = &app.project.as_ref().unwrap().hec_ras_runs;
    let [run] = &runs[..] else { panic!("{runs:?}") };
    assert_eq!((&*run.plan, run.status()), ("p07", Status::Cancelled));
    assert!(app.not_now(&[app.plan().unwrap()]).is_none());
    assert_nothing_beside(&prj);
    drop(h);
    std::fs::remove_dir_all(beside(&prj)).unwrap();
}

#[test]
fn results_of_hec_ras_in_another_window_appear_by_themselves() {
    let _window = one_window();
    let (mut child, app, prj) = elsewhere("hec-ras-other-end");
    let mut h = look_at(app, &prj);
    std::fs::write(beside(&prj).join("go"), "").unwrap();
    assert!(child.wait().unwrap().success());
    let start = Instant::now();
    wait(&mut h, "the results of the other window", |a| {
        assert!(start.elapsed().as_secs() < 20);
        let runs = &a.project.as_ref().unwrap().hec_ras_runs;
        runs.iter().any(|r| r.status() == Status::Written)
    });
    assert!(h.state().make.work.is_none());
    assert_finished(&h, &prj);
    drop(h);
    std::fs::remove_dir_all(beside(&prj)).unwrap();
}

#[test]
fn only_a_person_can_say_that_an_unknown_run_of_hec_ras_is_over() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("hec-ras-unknown");
    let prj = dir.join("M.prj");
    let mut files = Vec::new();
    for (n, task) in [("p05", "compute"), ("p06", "prepare")] {
        let attempt = format!("{}-{n}", "a".repeat(32));
        let folder = dir.join(format!("fast-unsteady-runs/hec-ras/M.{n}-1"));
        std::fs::create_dir_all(&folder).unwrap();
        let record = json!({
            "schema": "ras-commander-desktop-hec-ras-run/v1", "plan": n, "task": task, "hec_ras": "6.6",
            "started_ms": 1, "read_ms": 1, "status": "running", "attempt": attempt, "computer": "elsewhere",
            "later": 42
        });
        std::fs::write(folder.join("run.json"), record.to_string()).unwrap();
        files.push(folder.join("run.json"));
    }
    open(&mut app, &prj);
    app.below = Some(Tab::Runs);
    let mut h = harness(app);
    let ctx = egui::Context::default();
    h.state_mut().select(4, &ctx);
    h.run_steps(4);
    let runs = state(&mut h)["hec_ras_runs"].clone();
    assert_eq!(runs[0]["status"], "unknown", "{runs}");
    assert_busy(&mut h, SETTLE);
    assert!(h.query_by_label_contains("Under Runs, choose").is_some());
    h.get_by_label_contains("preparing, HEC-RAS 6.6");
    picture(&mut h, "unresolved run of HEC-RAS");
    assert_eq!(h.query_all_by_label(SETTLE).count(), 2);
    press(&mut h, SETTLE);
    let unresolved = |a: &App| {
        let runs = &a.project.as_ref().unwrap().hec_ras_runs;
        runs.iter().filter(|r| r.unresolved()).count()
    };
    wait(&mut h, "settled", |a| {
        !a.make.working() && unresolved(a) == 1
    });
    let saved = |p: &PathBuf| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
    };
    let settled: Vec<_> = files.iter().map(saved).collect();
    let settled: Vec<_> = settled
        .iter()
        .filter(|v| v["settled_by_person_unix"].is_u64())
        .collect();
    let [one] = settled[..] else {
        panic!("{settled:?}")
    };
    assert_eq!(
        (&one["status"], &one["later"]),
        (&json!("unknown"), &json!(42))
    );
    press(&mut h, SETTLE);
    wait(&mut h, "both", |a| !a.make.working() && unresolved(a) == 0);
    let app = h.state();
    assert!(app.not_now(&[app.plan().unwrap()]).is_none());
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

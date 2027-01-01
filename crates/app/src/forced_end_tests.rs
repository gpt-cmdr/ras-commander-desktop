//! Jobs of HEC-RAS whose window was ended by force, or that go on in another window.

use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ras_gui_core::commands::{Command, StartRun};
use ras_gui_core::native::{HecRas, Order, Release, Task, Texts, Work};
use serde_json::json;
use std::process::Child;
use std::time::{Duration, Instant};

const SETTLE: &str = "It isn't running any more";
/// What an agent hears of plan p07.
const STAGE: &str = "HEC-RAS 6.6, p07: Computing 13 %";
/// For how long nothing has changed after [`an_hour_ago`].
const OLD: &str = "Last change in its window 12 min ago";
/// What the line at the bottom says of plan p07.
const BOTTOM: &str = "p07: Computing 10 %, HEC-RAS 6.6";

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
        named: None,
        texts: Texts::default(),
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
pub(super) fn elsewhere(name: &str) -> (Child, App, PathBuf) {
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
pub(super) fn look_at(mut app: App, prj: &Path) -> Harness<'static, App> {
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
    let copies = names.filter(|e| e.file_name().to_string_lossy().starts_with('.'));
    assert_eq!(copies.count(), 0);
}

/// Until the window that had it is gone, and this one looks after it.
pub(super) fn taken_over(h: &mut Harness<'static, App>) {
    let start = Instant::now();
    wait(h, "automatic takeover", |a| {
        assert!(start.elapsed().as_secs() < 60, "no automatic takeover");
        // Nothing that is over is shown in between.
        let now = a.make.now();
        assert!(now.is_none_or(|now| now.starts_with(STAGE)));
        a.make.work.is_some()
    });
}

/// HEC-RAS began with the plan then, and said something new for the last time 12 minutes ago. Returns
/// when it began, as a snapshot says it.
fn an_hour_ago(prj: &Path) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = now.unwrap().as_millis() as u64;
    let made = prj.with_file_name("fast-unsteady-runs").join("hec-ras");
    let folder = std::fs::read_dir(made).unwrap().next().unwrap().unwrap();
    let file = folder.path().join("run.json");
    let mut record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    // That is an hour before the script says that HEC-RAS began.
    record["started_ms"] = json!(now - 2 * 3_600_000);
    std::fs::write(file, record.to_string()).unwrap();
    let notes = std::fs::read_dir(beside(prj).join("settings/attempts")).unwrap();
    let mut said = notes.flatten().map(|e| e.path().join("said"));
    let said = said.find(|p| p.is_file()).unwrap();
    let text = std::fs::read_to_string(&said).unwrap();
    let lines = text.lines().map(|line| {
        let Some((before, _)) = line.rsplit_once(r#""at": "#) else {
            return line.to_owned();
        };
        let ago = match before.contains("started") {
            true => 3_600_000,
            false => 12 * 60_000 + 5_000,
        };
        format!(r#"{before}"at": {}}}"#, now - ago)
    });
    let old = lines.collect::<Vec<_>>().join("\n");
    // The script still has it open and goes on behind this.
    let mut file = std::fs::File::options().write(true).open(said).unwrap();
    std::io::Write::write_all(&mut file, old.as_bytes()).unwrap();
    ras_gui_core::snapshots::started((now - 3_600_000) / 1000)
}

/// Before the job has said anything in this window.
#[test]
fn a_leftover_job_has_its_stage_at_the_first_look() {
    let _window = one_window();
    let (mut child, mut app, prj) = elsewhere("hec-ras-first-look");
    child.kill().unwrap();
    child.wait().unwrap();
    let read = super::make::read(&prj, &app.settings.attempts(), false, true);
    let (mut project, left) = read.unwrap_or_else(|e| panic!("{e}"));
    assert!(left.is_some());
    app.look_after(&mut project, left, &egui::Context::default());
    let now = app.make.now();
    assert_eq!(now, Some(format!("{STAGE}, 01JAN2000 00:00")));
    app.make.stop();
    let work = app.make.work.take().unwrap();
    let start = Instant::now();
    while !work.is_done() {
        assert!(start.elapsed().as_secs() < 30, "it did not stop");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_nothing_beside(&prj);
    remove(beside(&prj));
}

#[test]
fn hec_ras_goes_on_in_a_new_window_and_its_results_are_kept() {
    let _window = one_window();
    let (mut child, app, prj) = elsewhere("hec-ras-reopened");
    child.kill().unwrap();
    child.wait().unwrap();
    let began = an_hour_ago(&prj);
    let mut h = look_at(app, &prj);
    taken_over(&mut h);
    h.get_by_label("HEC-RAS is working");
    h.get_by_label("Stop HEC-RAS");
    // Since HEC-RAS began, and not since this window looks after it.
    h.get_by_label("60 min");
    // Above the list, on the plan's page and under Runs.
    h.run_steps(2);
    assert_eq!(h.query_all_by_label("Computing 10 %").count(), 3);
    let in_full = |h: &Harness<'static, App>, brief| {
        let drawn = |words| super::progress_tests::drawn(h, words);
        let times = (drawn(OLD), drawn("No news for 12 min"));
        assert_eq!(times, (3 - brief, brief));
        assert!(drawn("01JAN2000 00:00") > 0);
    };
    in_full(&h, 0);
    h.get_by_label(BOTTOM);
    h.get_by_label("Running");
    h.get_by_label("p07 in HEC-RAS");
    let whole = format!("{STAGE}, 01JAN2000 00:00, {OLD}");
    assert_eq!(h.state().make.now().unwrap(), whole);
    // A snapshot has it although nothing new was said in this window.
    let snapshot = h.state().agent.snapshots.of_plan("p07");
    assert!(snapshot.contains(&whole), "{snapshot}");
    assert!(
        snapshot.contains(&format!("Started {began} · ")),
        "{snapshot}"
    );
    assert!(h.query_by_label(SETTLE).is_none());
    assert_eq!(h.state().make.stage("p07"), Some(true));
    let now = state(&mut h)["hec_ras_now"].clone();
    assert!(now.as_str().unwrap().starts_with(STAGE), "{now}");
    assert_busy(&mut h, "p07");
    pictures(&mut h, "leftover job, it runs");
    // The plan's page stays as narrow as the small window made it, and has no room for all of that.
    in_full(&h, 1);
    std::fs::write(beside(&prj).join("go"), "").unwrap();
    wait(&mut h, "its end", |a| !a.make.working());
    assert_finished(&h, &prj);
    // Its end gets a snapshot too, as that of a job that this window began. That fails here, because the
    // stand-in's results hold nothing to draw.
    wait(&mut h, "the snapshot", |a| a.error().is_some());
    let error = h.state().error().unwrap();
    assert!(error.starts_with("Snapshot: The results"), "{error}");
    picture(&mut h, "HEC-RAS finished in a reopened window");
    drop(h);
    remove(beside(&prj));
}

/// The last result is kept, and another program still reads a file in the copy.
#[test]
fn the_line_at_the_bottom_says_that_it_clears_up() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let _window = one_window();
    let (mut child, app, prj) = elsewhere("hec-ras-clears-up");
    child.kill().unwrap();
    child.wait().unwrap();
    let mut h = look_at(app, &prj);
    taken_over(&mut h);
    let copies = std::fs::read_dir(beside(&prj)).unwrap().flatten();
    let mut copies = copies.filter(|e| e.file_name().to_string_lossy().starts_with('.'));
    let copy = copies.next().unwrap().path().join("M.prj");
    // It lets others read and write the file, but not remove it.
    let mut held = std::fs::File::options();
    let held = held.read(true).share_mode(3).open(copy).unwrap();
    std::fs::write(beside(&prj).join("go"), "").unwrap();
    wait(&mut h, "the end of the plan", |a| {
        let now = a.make.now();
        now.expect("it still clears up") == "Clearing up"
    });
    // Above the list, under Runs and at the bottom.
    assert_eq!(h.query_all_by_label("Clearing up").count(), 3);
    drop(held);
    wait(&mut h, "its end", |a| !a.make.working());
    assert_finished(&h, &prj);
    drop(h);
    remove(beside(&prj));
}

/// A window that shows a run of p07 whose results wait, and what is in the way of them.
fn results_wait(name: &str) -> (Harness<'static, App>, PathBuf, PathBuf) {
    let (mut child, app, prj) = elsewhere(name);
    child.kill().unwrap();
    child.wait().unwrap();
    let mut h = look_at(app, &prj);
    taken_over(&mut h);
    let made = prj.with_file_name("fast-unsteady-runs").join("hec-ras");
    let folder = std::fs::read_dir(made).unwrap().next().unwrap().unwrap();
    let in_the_way = folder.path().join("M.p07.hdf");
    std::fs::create_dir(&in_the_way).unwrap();
    std::fs::write(beside(&prj).join("go"), "").unwrap();
    wait(&mut h, "its end", |a| !a.make.working());
    h.run_steps(3);
    (h, prj, in_the_way)
}

/// In a small window and in the usual one, light and dark.
fn pictures(h: &mut Harness<'static, App>, name: &str) {
    for size in [[900.0, 560.0], [1366.0, 768.0]] {
        for (dark, colours) in [(false, "light"), (true, "dark")] {
            h.set_size(size.into());
            h.state_mut().settings.dark = dark;
            h.run_steps(5);
            picture(h, &format!("{name}, {} wide, {colours}", size[0]));
        }
    }
    h.set_size(SIZE.into());
    h.state_mut().settings.dark = false;
    h.run_steps(5);
}

fn hec_ras_run(a: &App) -> &ras_gui_core::native::NativeRun {
    &a.project.as_ref().unwrap().hec_ras_runs[0]
}

/// Something is in the way of finished results. The window names it and says where they are.
#[test]
fn results_that_cannot_be_kept_yet_wait_for_a_reload() {
    let _window = one_window();
    let (mut h, prj, in_the_way) = results_wait("hec-ras-results-wait");
    let why = hec_ras_run(h.state()).why().unwrap().to_owned();
    let copy = std::fs::read_dir(beside(&prj)).unwrap().flatten();
    let copy = copy.map(|e| e.file_name().into_string().unwrap());
    let copy = copy.into_iter().find(|n| n.starts_with('.')).unwrap();
    for words in [
        "HEC-RAS has finished",
        "M.p07.hdf",
        &copy,
        "Press F5 to try again.",
    ] {
        assert!(why.contains(words), "{why}");
    }
    // In the list of plans, on the plan's page and under Runs.
    assert!(h.query_all_by_label("Not kept yet").count() >= 2);
    assert!(h.query_all_by_label_contains(&why).count() >= 2);
    // Nobody is asked whether it still goes on, and the plan can be run again.
    assert!(h.query_by_label(SETTLE).is_none());
    assert!(h.query_by_label_contains("Under Runs, choose").is_none());
    let app = h.state();
    assert_eq!(app.not_now(&[app.plan().unwrap()]), None);
    assert!(state(&mut h)["hec_ras_runs"][0]["message"] == why);
    h.get_by_label("Not kept: p07");
    pictures(&mut h, "leftover job, its files wait");
    // Only a person's F5 tries again.
    std::fs::remove_dir(&in_the_way).unwrap();
    h.state_mut().make.more = true;
    wait(&mut h, "another look", |a| !a.make.working());
    assert!(hec_ras_run(h.state()).waits);
    press_reload(&mut h);
    wait(&mut h, "the results", |a| {
        let runs = &a.project.as_ref().unwrap().hec_ras_runs;
        runs.iter().any(|r| r.status() == Status::Written)
    });
    assert_finished(&h, &prj);
    drop(h);
    remove(beside(&prj));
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
    remove(beside(&prj));
}

/// The version it runs as was removed since. New runs are refused, but this one is looked after.
#[test]
fn a_leftover_job_of_a_version_that_is_gone_is_followed_stopped_and_kept() {
    let _window = one_window();
    for stop in [false, true] {
        let (mut child, mut app, prj) = elsewhere(&format!("hec-ras-gone-{stop}"));
        let Some(Job::Ready(tools)) = &mut app.make.tools else {
            panic!("no tools")
        };
        tools.releases.retain(|r| r.name != "6.6");
        child.kill().unwrap();
        child.wait().unwrap();
        let mut h = look_at(app, &prj);
        taken_over(&mut h);
        h.state_mut().hec_ras = true;
        h.state_mut().make.release = Some("6.6".into());
        h.run_steps(5);
        let why = h.state().native_problem().unwrap();
        assert!(why.contains("6.6 is not found any more"), "{why}");
        h.get_by_label(BOTTOM);
        picture(&mut h, "leftover job, its version is gone");
        match stop {
            true => press(&mut h, "Stop HEC-RAS"),
            false => std::fs::write(beside(&prj).join("go"), "").unwrap(),
        }
        wait(&mut h, "its end", |a| !a.make.working());
        let run = hec_ras_run(h.state());
        let end = match stop {
            true => Status::Cancelled,
            false => Status::Written,
        };
        assert_eq!((run.status(), run.output.is_some()), (end, !stop));
        assert_nothing_beside(&prj);
        drop(h);
        remove(beside(&prj));
    }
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
        assert!(start.elapsed().as_secs() < 60);
        let runs = &a.project.as_ref().unwrap().hec_ras_runs;
        runs.iter().any(|r| r.status() == Status::Written)
    });
    assert!(h.state().make.work.is_none());
    assert_finished(&h, &prj);
    drop(h);
    remove(beside(&prj));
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
    remove(&dir);
}

/// Writes the record of a run of HEC-RAS that began now, or at another time.
fn record(dir: &Path, plan: &str, more: serde_json::Value) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let ms = more["started_ms"]
        .as_u64()
        .unwrap_or(now.unwrap().as_millis() as u64);
    let mut record = json!({
        "schema": "ras-commander-desktop-hec-ras-run/v1", "plan": plan, "hec_ras": "6.6",
        "started_ms": ms, "read_ms": ms, "attempt": format!("{}-{plan}", "a".repeat(32)),
        "computer": "elsewhere"
    });
    let fields = more.as_object().unwrap().clone();
    record.as_object_mut().unwrap().extend(fields);
    let folder = dir.join(format!("fast-unsteady-runs/hec-ras/M.{plan}-{ms}"));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("run.json"), record.to_string()).unwrap();
}

#[test]
fn a_run_of_hec_ras_without_results_is_not_hidden_by_older_results() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("hec-ras-hidden");
    let prj = dir.join("M.prj");
    let mut h = harness(app);
    let ctx = egui::Context::default();
    let compute = |h: &mut Harness<'static, App>| {
        h.state_mut().select(3, &ctx);
        h.state_mut().run_in_hec_ras(&[3], &ctx);
        wait(h, "HEC-RAS", |a| !a.make.working());
        h.run_steps(3);
        assert_eq!(h.query_all_by_label("HEC-RAS results").count(), 1);
    };
    let reopen = |h: &mut Harness<'static, App>, plan: usize| {
        open(h.state_mut(), &prj);
        h.state_mut().select(plan, &ctx);
        h.state_mut().below = None;
        h.run_steps(4);
    };
    // In the list and on the plan's page.
    let seen = |h: &Harness<'static, App>, word: &str| h.query_all_by_label_contains(word).count();
    compute(&mut h);
    let why = "The program ended while this was running. How it ended isn't known.";
    let unknown = json!({"status": "unknown", "error": why, "ended": true});
    record(&dir, "p04", unknown);
    reopen(&mut h, 3);
    assert_eq!((seen(&h, "Unknown"), seen(&h, why)), (3, 1));
    assert_eq!(seen(&h, SETTLE), 0);
    assert!(h.query_by_label("HEC-RAS results").is_none());
    h.get_by_label("View HEC-RAS results");
    picture(&mut h, "HEC-RAS run that was lost");
    // Newer results count.
    compute(&mut h);
    assert_eq!(seen(&h, "Unknown"), 0);
    let failed = json!({"status": "failed", "error": "No boundary at A", "ended": true});
    for (plan, i) in [("p04", 3), ("p05", 4)] {
        record(&dir, plan, failed.clone());
        reopen(&mut h, i);
        assert_eq!(seen(&h, "No boundary at A"), 1, "{plan}");
        assert!(seen(&h, "Failed") >= 2, "{plan}");
    }
    picture(&mut h, "HEC-RAS run that failed before");
    // It says nothing about the plan as it is now.
    std::thread::sleep(Duration::from_millis(20));
    let text = std::fs::read_to_string(dir.join("M.p04")).unwrap();
    std::fs::write(dir.join("M.p04"), text + "Description=edited\n").unwrap();
    reopen(&mut h, 3);
    assert_eq!(seen(&h, "No boundary at A"), 0);

    // A plan that cannot be started because of its run is told before others, and who prepared it.
    let old = json!({"status": "running", "started_ms": 1, "task": "prepare", "hec_ras": ""});
    record(&dir, "p06", old);
    reopen(&mut h, 5);
    let runs = state(&mut h)["hec_ras_runs"].clone();
    assert_eq!(runs[0]["plan"], "p06", "{runs}");
    h.state_mut().below = Some(Tab::Runs);
    h.run_steps(3);
    h.get_by_label_contains("(preparing)");
    drop(h);
    remove(&dir);
}

#[test]
fn a_plan_that_hec_ras_did_not_begin_does_not_have_the_error_of_another() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("hec-ras-error");
    let prj = dir.join("M.prj");
    let listed = std::fs::read_to_string(&prj).unwrap();
    let listed = listed.replace("Plan File=p04\n", "Plan File=p09\nPlan File=p04\n");
    std::fs::write(&prj, listed).unwrap();
    let text = std::fs::read_to_string(dir.join("M.p04")).unwrap();
    std::fs::write(dir.join("M.p09"), text.replace("04", "09")).unwrap();
    open(&mut app, &prj);
    let mut h = harness(app);
    let ctx = egui::Context::default();
    h.state_mut().select(4, &ctx);
    h.state_mut().run_in_hec_ras(&[3, 4], &ctx);
    wait(&mut h, "HEC-RAS", |a| !a.make.working());
    h.run_steps(3);
    let app = h.state();
    assert_eq!(app.plan().unwrap().number, "p04");
    assert!(app.make.failed["p09"].contains("out of memory"));
    let why = &app.make.failed["p04"];
    assert!(why.contains("did not begin with this plan"), "{why}");
    assert!(!why.contains("memory"), "{why}");
    h.get_by_label_contains("details of compute").click();
    h.run_steps(4);
    h.get_by_label_contains("HEC-RAS did not begin");
    picture(&mut h, "plan that HEC-RAS did not begin");
    drop(h);
    remove(&dir);
}

/// A run without a window waits for this one, which has other work with HEC-RAS.
#[test]
fn a_window_with_work_of_its_own_takes_over_afterwards() {
    let _window = one_window();
    let (mut child, app, prj) = elsewhere("hec-ras-busy");
    let mut h = look_at(app, &prj);
    let ctx = egui::Context::default();
    // The one that never ends.
    h.state_mut().run_in_hec_ras(&[5], &ctx);
    child.kill().unwrap();
    child.wait().unwrap();
    h.state_mut().make.more = true;
    let run = |a: &App| {
        let runs = &a.project.as_ref().unwrap().hec_ras_runs;
        runs.iter().find(|r| r.plan == "p07").cloned()
    };
    let start = Instant::now();
    wait(&mut h, "the run without a window", |a| {
        assert!(start.elapsed().as_secs() < 20, "{:?}", run(a));
        let this = "This window will look after it";
        run(a).is_some_and(|r| r.why().unwrap().contains(this))
    });
    h.run_steps(3);
    assert_eq!(h.state().make.stage("p06"), Some(true));
    let words = "as soon as its own work with HEC-RAS is done";
    assert_busy(&mut h, words);
    assert!(h.query_all_by_label_contains(words).count() > 0);
    picture(&mut h, "HEC-RAS waits for this window");
    h.state_mut().make.stop();
    let start = Instant::now();
    wait(&mut h, "the takeover", |a| {
        assert!(start.elapsed().as_secs() < 30, "no takeover");
        a.make.stage("p07") == Some(true)
    });
    std::fs::write(beside(&prj).join("go"), "").unwrap();
    wait(&mut h, "its end", |a| !a.make.working());
    assert_eq!(run(h.state()).unwrap().status(), Status::Written);
    assert_nothing_beside(&prj);
    drop(h);
    remove(beside(&prj));
}

#[test]
fn a_run_that_could_not_be_settled_says_so() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("hec-ras-settling");
    let mut h = harness(app);
    let ctx = egui::Context::default();
    h.state_mut().make.settling = Some(Job::start(&ctx, || {
        std::thread::sleep(Duration::from_millis(300));
        panic!("made up")
    }));
    assert!(!h.state().can_open());
    wait(&mut h, "the end", |a| a.make.settling.is_none());
    assert!(h.state().error().unwrap().contains("could not be updated"));
    drop(h);
    remove(&dir);
}

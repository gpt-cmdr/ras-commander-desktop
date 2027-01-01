//! Jobs of HEC-RAS whose window was ended by force, or that go on in another window.

use super::small_window_tests::sized;
use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ras_gui_core::commands::{Command, StartRun};
use ras_gui_core::native::{Doing, HecRas, Order, Release, Task, Texts, Work};
use serde_json::json;
use std::process::Child;
use std::time::{Duration, Instant};

const SETTLE: &str = "It isn't running any more";
const LEAVE: &str = "Leave them there";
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
    let mut work = Work::start(order(Path::new(&prj), &["p07"]), || ());
    let start = Instant::now();
    while work.finished().is_none() {
        assert!(start.elapsed().as_secs() < 60);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Has these plans computed by the stand-in for HEC-RAS.
fn order(prj: &Path, plans: &[&str]) -> Order {
    let exe = std::env::current_exe().unwrap();
    let target = exe.parent().unwrap().parent().unwrap();
    let stand_in = target.join("examples/fake_engine.exe");
    Order {
        runs_dir: prj.with_file_name("fast-unsteady-runs"),
        notes: beside(prj).join("settings/attempts"),
        plans: plans.iter().map(|p| prj.with_extension(p)).collect(),
        project: prj.to_owned(),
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
    }
}

/// A project that also has plan p07. In HEC-RAS that goes on until a file `go` is beside the project.
fn with_p07(name: &str) -> (App, PathBuf) {
    let beside = std::env::temp_dir().join(format!("ras-gui-{name}"));
    let _ = std::fs::remove_dir_all(&beside);
    let (mut app, dir) = with_hec_ras(&format!("{name}/model"));
    let prj = dir.join("M.prj");
    let listed = std::fs::read_to_string(&prj).unwrap();
    std::fs::write(&prj, listed + "Plan File=p07\n").unwrap();
    let text = std::fs::read_to_string(dir.join("M.p04")).unwrap();
    std::fs::write(dir.join("M.p07"), text.replace("04", "07")).unwrap();
    app.settings.file = Some(beside.join("settings/settings.json"));
    app.project = None;
    (app, prj)
}

/// Until HEC-RAS computes plan p07.
fn begun(prj: &Path) {
    let start = Instant::now();
    while !beside(prj).join("hec-ras.pid").exists() {
        assert!(start.elapsed().as_secs() < 30);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A window that computes plan p07 in HEC-RAS, and its project, which isn't open in this window yet.
pub(super) fn elsewhere(name: &str) -> (Child, App, PathBuf) {
    let (app, prj) = with_p07(name);
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "forced_end_tests::start_in_another_process"])
        .env("DESKTOP_HEC_RAS_TEST", &prj)
        .spawn()
        .unwrap();
    begun(&prj);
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
    // It is there once, and not also as a run of some other window.
    assert!(h.query_by_label_contains("another window").is_none());
    pictures(&mut h, "leftover job, it runs");
    // The plan's page stays as narrow as a small window made it, and has no room for all of that.
    for size in [[900.0, 560.0], SIZE] {
        h.set_size(size.into());
        h.run_steps(5);
    }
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
    let in_the_way = put_in_the_way(&prj);
    wait(&mut h, "its end", |a| !a.make.working());
    h.run_steps(3);
    (h, prj, in_the_way)
}

/// Puts a folder where the results of p07 belong, and has HEC-RAS end with that plan.
fn put_in_the_way(prj: &Path) -> PathBuf {
    let made = prj.with_file_name("fast-unsteady-runs").join("hec-ras");
    let mut runs = std::fs::read_dir(made).unwrap().flatten();
    let run = runs.find(|r| r.file_name().to_string_lossy().starts_with("M.p07-"));
    let in_the_way = run.unwrap().path().join("M.p07.hdf");
    std::fs::create_dir(&in_the_way).unwrap();
    std::fs::write(beside(prj).join("go"), "").unwrap();
    in_the_way
}

/// In a small window, in a larger one, and in the small one on a screen that shows everything at twice
/// its size.
const SIZES: [([f32; 2], f32); 3] = [
    ([900.0, 560.0], 1.0),
    ([1100.0, 700.0], 1.0),
    ([900.0, 560.0], 2.0),
];

/// Shows the same in a window of its own, of this size in points and with so many pixels in a point.
fn in_size(h: &mut Harness<'static, App>, size: [f32; 2], pixels: f32) {
    move_to(h, size, pixels);
    h.run_steps(5);
    let is = (h.ctx.content_rect().size(), h.ctx.pixels_per_point());
    assert_eq!(is, (size.into(), pixels));
}

/// By itself, because what is moved here takes much of the stack.
fn move_to(h: &mut Harness<'static, App>, size: [f32; 2], pixels: f32) {
    let app = std::mem::replace(h.state_mut(), App::new(Settings::default()));
    *h = sized(app, size, pixels);
}

/// In windows of these sizes, light and dark.
fn pictures(h: &mut Harness<'static, App>, name: &str) {
    for (size, pixels) in SIZES {
        in_size(h, size, pixels);
        for (dark, colours) in [(false, "light"), (true, "dark")] {
            h.state_mut().settings.dark = dark;
            h.run_steps(5);
            let percent = 100.0 * pixels;
            picture(
                h,
                &format!("{name}, {} wide, {percent} %, {colours}", size[0]),
            );
        }
    }
    h.state_mut().settings.dark = false;
    in_size(h, SIZE, 1.0);
}

/// Whether all of it is in the drawer, between its tabs and the line at the bottom, and in the window.
fn in_sight(h: &Harness<'static, App>, rect: egui::Rect) -> bool {
    let tabs = h.get_by_label("Runs").rect().bottom();
    let line = h.get_by_label("CLB Engineering, about this program");
    let window = h.ctx.content_rect();
    let across = rect.left() > window.left() && rect.right() < window.right();
    across && rect.top() > tabs && rect.bottom() < line.rect().top()
}

/// A reading of the project that lasts until it is told to go on.
pub(super) fn reading(h: &mut Harness<'static, App>, prj: &Path) -> std::sync::mpsc::Sender<()> {
    let (go, stay) = std::sync::mpsc::channel();
    let (path, notes) = (prj.to_owned(), h.state().settings.attempts());
    let ctx = egui::Context::default();
    h.state_mut().make.refresh = Some(Job::start(&ctx, move || {
        let _ = stay.recv();
        make::read(&path, &notes, false, false)
    }));
    go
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
    for (size, pixels) in SIZES {
        in_size(&mut h, size, pixels);
        let button = h.get_by_label(LEAVE).rect();
        assert!(in_sight(&h, button), "{size:?} {pixels} {button:?}");
    }
    in_size(&mut h, SIZE, 1.0);
    let report = state(&mut h);
    assert_eq!(report["plans"][6]["steps"]["compute"], "Not kept yet");
    let told = &report["hec_ras_runs"][0];
    assert!(told["message"] == why && told["status"] == "not_kept_yet");
    h.get_by_label("Not kept yet: p07");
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

/// Its job is not over yet, and the plan after it is told that it was not begun.
#[test]
fn a_run_that_begins_to_wait_is_not_shown_as_computing() {
    let _window = one_window();
    let (app, prj) = with_p07("hec-ras-begins-to-wait");
    let mut h = look_at(app, &prj);
    let (go_on, stay) = std::sync::mpsc::channel::<()>();
    let ends = move |_: &str, _: &Result<(), String>| {
        let _ = stay.recv();
    };
    let work = Work::observed(order(&prj, &["p07", "p04"]), || (), |_, _| {}, ends);
    h.state_mut().make.work = Some(work);
    begun(&prj);
    put_in_the_way(&prj);
    wait(&mut h, "the end of the other", |a| {
        a.make.work.as_ref().is_some_and(|w| w.left == ["p07"])
    });
    h.run_steps(3);
    let now = h.state().make.now();
    assert_eq!(now.unwrap(), "HEC-RAS 6.6, p07: Keeping the results");
    h.get_by_label("Never computed Keeping the results");
    for words in ["Computing", "100 %", "In HEC-RAS", "Starting"] {
        assert!(h.query_by_label_contains(words).is_none(), "{words}");
    }
    go_on.send(()).unwrap();
    wait(&mut h, "its end", |a| !a.make.working());
    h.run_steps(3);
    h.get_by_label("Never computed Not kept yet");
    drop(h);
    remove(beside(&prj));
}

/// What goes on says its stage, and the button for the other run stays in sight with what it is about.
#[test]
fn a_run_that_waits_is_in_sight_beside_one_that_goes_on() {
    let _window = one_window();
    let (mut h, prj, _) = results_wait("hec-ras-waits-and-goes-on");
    let why = hec_ras_run(h.state()).why().unwrap().to_owned();
    let plan = prj.with_extension("p04");
    let text = std::fs::read_to_string(&plan).unwrap();
    std::fs::write(&plan, text + "Fake=computes on\n").unwrap();
    let ctx = egui::Context::default();
    h.state_mut().run_in_hec_ras(&[3], &ctx);
    wait(&mut h, "computing", |a| {
        let now = a.make.standing("p04");
        now.is_some_and(|now| now.left.is_some())
    });
    for (size, pixels) in SIZES {
        in_size(&mut h, size, pixels);
        // In the list of plans. The run that waits has no stage and no share of it.
        h.get_by_label("Never computed Not kept yet");
        h.get_by_label("Never computed Computing 10 %");
        h.get_by_label("Not kept yet: p07");
        h.get_by_label("p04: Computing 10 %, HEC-RAS 6.4.1");
        let button = h.get_by_label(LEAVE).rect();
        let below = |r: &egui::Rect| (0.0..40.0).contains(&(r.top() - button.bottom()));
        let about = h.get_all_by_label(&why).map(|l| l.rect()).find(below);
        let mut about = about.unwrap();
        about.set_height(14.0);
        let seen = [button, about].map(|r| in_sight(&h, r));
        assert_eq!(seen, [true; 2], "{size:?} {pixels} {button:?} {about:?}");
    }
    pictures(&mut h, "one run waits and one goes on");
    h.state_mut().stop_hec_ras();
    wait(&mut h, "stop", |a| !a.make.working());
    drop(h);
    remove(beside(&prj));
}

/// The person doesn't want to wait for them.
#[test]
fn results_that_wait_can_be_left_where_they_are() {
    let _window = one_window();
    let (mut h, prj, in_the_way) = results_wait("hec-ras-results-left");
    press(&mut h, LEAVE);
    wait(&mut h, "the end of the waiting", |a| {
        !a.make.working() && a.make.settling.is_none() && !hec_ras_run(a).waits
    });
    h.run_steps(3);
    let why = hec_ras_run(h.state()).why().unwrap().to_owned();
    // Only the folder that is in the way lies with the project.
    let names = why.contains("M.p07.hdf stayed in") && !why.contains("Other files");
    assert!(names, "{why}");
    // In the list of plans, on the plan's page and under Runs. HEC-RAS did not fail.
    let row = "Never computed Not kept";
    assert!(h.query_all_by_label(row).count() > 0);
    assert!(h.query_all_by_label("Not kept").count() >= 2);
    assert!(h.query_by_label_contains("Failed").is_none());
    let report = state(&mut h);
    assert_eq!(report["plans"][6]["steps"]["compute"], "Not kept");
    assert_eq!(report["hec_ras_runs"][0]["status"], "not_kept");
    assert!(h.query_all_by_label_contains(&why).count() >= 2);
    assert!(h.query_by_label(LEAVE).is_none() && h.query_by_label(SETTLE).is_none());
    assert!(h.query_by_label_contains("not kept yet").is_none());
    pictures(&mut h, "leftover job, its files were left there");
    std::fs::remove_dir(&in_the_way).unwrap();
    press_reload(&mut h);
    wait(&mut h, "the project", |a| a.opening.is_none());
    assert_eq!(hec_ras_run(h.state()).why(), Some(&*why));
    let left = std::fs::read_dir(beside(&prj)).unwrap().flatten();
    let left = left.filter(|e| e.path().join("M.p07.hdf").is_file());
    assert_eq!(left.count(), 1);
    let notes = std::fs::read_dir(beside(&prj).join("settings/attempts"));
    assert_eq!(notes.unwrap().count(), 0);
    drop(h);
    remove(beside(&prj));
}

/// An agent asks for plan p07 in HEC-RAS, and a person allows it.
fn allowed(h: &mut Harness<'static, App>, prj: &Path) {
    h.state_mut().hec_ras = true;
    let ctx = h.ctx.clone();
    let args = json!({"plan":"p07", "step":"compute"});
    let ask = Command::parse("start_run", &args).unwrap();
    h.state_mut().perform(ask, &ctx).unwrap();
    wait(h, "approval", |a| {
        a.agent
            .step
            .as_ref()
            .is_some_and(|(_, _, read)| read.ready().is_some())
    });
    press(h, "Allow this run");
    begun(prj);
}

/// What an agent hears of the run that it asked for last.
fn latest(h: &mut Harness<'static, App>) -> serde_json::Value {
    let ctx = h.ctx.clone();
    let answer = h
        .state_mut()
        .perform(Command::RunStatus { run: None }, &ctx)
        .unwrap();
    answer.value["latest"].clone()
}

/// The results count without the DSS file that another program has open. The run says everywhere what is
/// missing and where that is, and nothing waits for it.
#[test]
fn a_file_that_was_not_kept_is_named_beside_the_results() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let _window = one_window();
    let (app, prj) = with_p07("hec-ras-late-file");
    let plan = prj.with_extension("p07");
    let text = std::fs::read_to_string(&plan).unwrap();
    std::fs::write(&plan, text + "DSS File=Out.dss\n").unwrap();
    std::fs::write(prj.with_file_name("Out.dss"), "before\n").unwrap();
    let mut h = look_at(app, &prj);
    allowed(&mut h, &prj);
    let copies = std::fs::read_dir(beside(&prj)).unwrap().flatten();
    let mut copies = copies.filter(|e| e.file_name().to_string_lossy().starts_with('.'));
    let copy = copies.next().unwrap().path();
    // HEC-RAS can still write into it, but nobody can read or move it.
    let mut held = std::fs::File::options();
    let held = held.read(true).share_mode(2).open(copy.join("Out.dss"));
    std::fs::write(beside(&prj).join("go"), "").unwrap();
    wait(&mut h, "its end", |a| {
        !a.make.working() && hec_ras_run(a).output.is_some()
    });
    h.run_steps(3);
    let why = hec_ras_run(h.state()).not_kept.clone().unwrap();
    let file = "Out.dss could not be kept: another program has it open.";
    let folder = copy.file_name().unwrap().to_str().unwrap();
    assert!(why.starts_with(file) && why.ends_with(folder), "{why}");
    // The list of plans says that there are results.
    h.get_by_label("Not kept");
    h.get_by_label("Never computed HEC-RAS results");
    // On the plan's page and under Runs.
    assert_eq!(h.query_all_by_label_contains(&why).count(), 2);
    assert!(h.query_by_label(LEAVE).is_none() && h.query_by_label("View results").is_some());
    let app = h.state();
    assert_eq!(app.not_now(&[app.plan().unwrap()]), None);
    let report = state(&mut h);
    let step = report["plans"][6]["steps"]["compute"].as_str().unwrap();
    assert!(step.starts_with("HEC-RAS 6.4.1"), "{step}");
    let told = &report["hec_ras_runs"][0];
    assert!(told["message"] == why && told["status"] == "not_kept");
    assert_eq!(told["has_results"], true);
    let told = latest(&mut h);
    assert!(told["message"] == why && told["status"] == "not_kept");
    assert!(
        told["made"].is_string() && told["made"] == told["results"],
        "{told}"
    );
    pictures(&mut h, "a DSS file was not kept");
    // It is the person's now, also when nobody has it open any more.
    drop(held.unwrap());
    press_reload(&mut h);
    wait(&mut h, "the project", |a| a.opening.is_none());
    assert_eq!(hec_ras_run(h.state()).not_kept.as_ref(), Some(&why));
    let kept = std::fs::read_to_string(copy.join("Out.dss")).unwrap();
    assert_eq!(kept, "before\nplan 07\n");
    // A snapshot draws the results, and those of the stand-in have no mesh.
    let results = hec_ras_run(h.state()).output.clone().unwrap();
    std::fs::copy("../core/tests/data/turned.hdf", results).unwrap();
    let says = h.state().agent.snapshots.of_plan("p07");
    assert!(says.contains(file) && !says.contains("not kept."), "{says}");
    let where_it_is = "The folder is named under Runs.";
    assert!(
        says.contains(where_it_is) && !says.contains("path omitted"),
        "{says}"
    );
    drop(h);
    remove(beside(&prj));
}

/// Follow the same approved step when a person leaves the files or tries again.
#[test]
fn steps_agent_hears_what_became_of_results_that_waited() {
    let _window = one_window();
    for leave in [true, false] {
        let (app, prj) = with_p07(&format!("agent-files-wait-{leave}"));
        let mut h = look_at(app, &prj);
        allowed(&mut h, &prj);
        let in_the_way = put_in_the_way(&prj);
        wait(&mut h, "its files", |a| !a.make.working());
        let waiting = latest(&mut h);
        assert_eq!(waiting["status"], "not_kept_yet");
        assert!(waiting["made"].is_null());
        if leave {
            press(&mut h, LEAVE);
        } else {
            std::fs::remove_dir(in_the_way).unwrap();
            press_reload(&mut h);
        }
        wait(&mut h, "the end of the waiting", |a| {
            a.opening.is_none()
                && !a.make.working()
                && a.make.settling.is_none()
                && !hec_ras_run(a).waits
        });
        let end = latest(&mut h);
        assert_eq!(end["run"], waiting["run"]);
        assert_eq!(end["status"], if leave { "not_kept" } else { "completed" });
        assert_eq!(end["made"], end["results"]);
        assert_eq!(end["made"].is_null(), leave);
        drop(h);
        remove(beside(&prj));
    }
}

/// The folder of the run is gone by then and can't be made again, or the whole project is.
#[test]
fn a_run_that_cannot_be_left_says_so() {
    let _window = one_window();
    for what in ["folder", "project"] {
        let (mut h, prj, in_the_way) = results_wait(&format!("hec-ras-{what}-gone"));
        let folder = in_the_way.parent().unwrap();
        let project = prj.parent().unwrap();
        let away = beside(&prj).join("away");
        if what == "folder" {
            remove(folder);
            soon(|| std::fs::write(folder, ""));
        } else {
            soon(|| std::fs::rename(project, &away));
        }
        press(&mut h, LEAVE);
        wait(&mut h, "the answer", |a| {
            !a.make.working() && a.make.settling.is_none() && a.make.refresh.is_none()
        });
        h.run_steps(3);
        h.get_by_label_contains(match what {
            "folder" => "p07: Nothing was decided, because the folder of this run can't be used.",
            _ => "p07: Nothing was decided, because the project can't be reached:",
        });
        pictures(&mut h, &format!("leftover job, its {what} is gone"));
        // So the results can still be kept.
        if what == "folder" {
            soon(|| std::fs::remove_file(folder));
        } else {
            assert!(!project.exists());
            soon(|| std::fs::rename(&away, project));
            soon(|| std::fs::remove_dir(&in_the_way));
        }
        press_reload(&mut h);
        wait(&mut h, "the results", |a| {
            let runs = &a.project.as_ref().unwrap().hec_ras_runs;
            runs.iter().any(|r| r.status() == Status::Written)
        });
        assert_finished(&h, &prj);
        drop(h);
        remove(beside(&prj));
    }
}

/// Nothing begins while the project is being read again, with F5 or after a run.
#[test]
fn buttons_are_off_while_the_project_is_read_again() {
    let _window = one_window();
    let (mut h, prj, _) = results_wait("hec-ras-reading");
    h.state_mut().hec_ras = true;
    h.state_mut().make.release = Some("6.6".into());
    h.run_steps(3);
    let on = |h: &Harness<'static, App>| {
        [
            "Run, Geometry preprocessor",
            "Run, Pre-compute",
            "Run, Compute",
            LEAVE,
        ]
        .map(|label| !h.get_by_label(label).accesskit_node().is_disabled())
    };
    assert_eq!(on(&h), [true; 4]);
    let ctx = egui::Context::default();
    for reload in [true, false] {
        let go = if reload {
            let (go, stay) = std::sync::mpsc::channel();
            let (path, notes) = (prj.clone(), h.state().settings.attempts());
            let read = move || {
                let _ = stay.recv();
                let (project, left) = make::read(&path, &notes, false, false)?;
                Ok((project, Vec::new(), left))
            };
            h.state_mut().opening = Some((prj.clone(), Job::start(&ctx, read)));
            let told = h.state_mut().perform(Command::ProjectState, &ctx);
            let told = told.err().unwrap();
            assert_eq!(told, "not now: Reading the project again");
            go
        } else {
            reading(&mut h, &prj)
        };
        h.run_steps(3);
        assert_eq!(on(&h), [false; 4], "{reload}");
        let app = h.state();
        let why = app.not_now(&[app.plan().unwrap()]);
        assert_eq!(why.as_deref(), Some("Reading the project again"));
        go.send(()).unwrap();
        wait(&mut h, "the project", |a| {
            a.opening.is_none() && !a.make.working()
        });
        assert_eq!(on(&h), [true; 4], "{reload}");
    }
    drop(h);
    remove(beside(&prj));
}

/// The other window is gone, and the project can't be read, or that takes long. It is not read again and
/// again then, which would keep everything from being started.
#[test]
fn a_reading_that_fails_or_takes_long_is_not_repeated() {
    let _window = one_window();
    for slow in [false, true] {
        let (mut child, app, prj) = elsewhere(&format!("hec-ras-reading-{slow}"));
        let mut h = look_at(app, &prj);
        let (go, away) = (reading(&mut h, &prj), prj.with_extension("away"));
        if !slow {
            go.send(()).unwrap();
            wait(&mut h, "the project", |a| a.being_read().is_none());
            std::fs::rename(&prj, &away).unwrap();
        }
        child.kill().unwrap();
        child.wait().unwrap();
        if !slow {
            wait(&mut h, "the error", |a| a.error().is_some());
            assert!(h.state().error().unwrap().contains("Press F5"));
        }
        // It is looked for every second.
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(2500) {
            h.step();
            let a = h.state();
            let quiet = if slow {
                !a.make.more
            } else {
                a.being_read().is_none()
            };
            assert!(quiet, "{slow}");
            std::thread::sleep(Duration::from_millis(20));
        }
        if slow {
            go.send(()).unwrap();
        } else {
            std::fs::rename(&away, &prj).unwrap();
            press_reload(&mut h);
        }
        taken_over(&mut h);
        std::fs::write(beside(&prj).join("go"), "").unwrap();
        wait(&mut h, "its end", |a| !a.make.working());
        assert_finished(&h, &prj);
        drop(h);
        remove(beside(&prj));
    }
}

/// Under Runs stands all that the list of plans says of the work, and whose work it is.
#[test]
fn the_card_of_the_work_says_how_much_is_left_and_who_does_it() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("hec-ras-card");
    app.below = Some(Tab::Runs);
    let mut h = harness(app);
    let ctx = egui::Context::default();
    // The first never ends.
    h.state_mut().run_in_hec_ras(&[5], &ctx);
    h.state_mut().run_in_hec_ras(&[3], &ctx);
    let says = |h: &mut Harness<'static, App>, words: &str| {
        wait(h, words, |a| {
            a.make.now().is_some_and(|now| now.contains(words))
        });
    };
    says(&mut h, "nothing has moved");
    h.get_by_label("p06 in HEC-RAS");
    assert_eq!(h.query_all_by_label("2 plans left").count(), 2);
    picture(&mut h, "work of HEC-RAS, plans left");
    // While it clears up, there is no plan any more.
    h.state_mut().make.doing = Doing::plain("Clearing up");
    h.run_steps(2);
    assert!(h.query_by_label("p06 in HEC-RAS").is_none());
    // Above the list and under Runs.
    assert_eq!(h.query_all_by_label("HEC-RAS is working").count(), 2);
    h.state_mut().make.stop();
    wait(&mut h, "stop", |a| !a.make.working());

    let app = h.state_mut();
    let rust = app.engine.as_ref().map(|e| e.exe.clone());
    let Some(Job::Ready(tools)) = &mut app.make.tools else {
        panic!("no tools")
    };
    tools.precompute = rust;
    let plan = app.project.as_ref().unwrap().plans[5].clone();
    app.order(
        &[&plan],
        Task::Prepare,
        Some(Version::V70),
        &Texts::default(),
        &ctx,
    );
    says(&mut h, "Rust program");
    assert!(h.query_by_label("p06 in HEC-RAS").is_none());
    h.get_by_label("p06 in the Rust program");
    picture(&mut h, "work of the pre-compute program");
    h.state_mut().make.stop();
    wait(&mut h, "stop", |a| !a.make.working());
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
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
pub(super) fn record(dir: &Path, plan: &str, more: serde_json::Value) {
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

/// The list of runs follows the keyboard, down and up again. The mouse sees the first without that.
#[test]
fn a_button_that_the_keyboard_reaches_comes_into_sight() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("hec-ras-keyboard");
    // What is said of each is higher than the list in the small window.
    let computer = "elsewhere ".repeat(40);
    for (i, plan) in ["p03", "p04", "p05", "p06"].iter().enumerate() {
        let run = json!({"status": "running", "started_ms": 1 + i, "computer": computer});
        record(&dir, plan, run);
    }
    open(&mut app, &dir.join("M.prj"));
    app.below = Some(Tab::Runs);
    let mut h = harness(app);
    let why = hec_ras_run(h.state()).why().unwrap().to_owned();
    // Whether it has the focus and is in sight, and whether the beginning of what it is about is too.
    let button = |h: &Harness<'static, App>, i: usize| {
        let button = h.get_all_by_label(SETTLE).nth(i).unwrap();
        let below = |r: &egui::Rect| (0.0..40.0).contains(&(r.top() - button.rect().bottom()));
        let about = h.get_all_by_label(&why).map(|l| l.rect()).find(below);
        let mut about = about.unwrap();
        about.set_height(14.0);
        let [seen, about] = [button.rect(), about].map(|r| in_sight(h, r));
        (button.is_focused(), seen, about)
    };
    for (size, pixels) in SIZES {
        in_size(&mut h, size, pixels);
        assert_eq!(button(&h, 0), (false, true, true), "{size:?} {pixels}");
        if button(&h, 3).1 {
            continue;
        }
        for (i, keys) in [(3, egui::Modifiers::NONE), (0, egui::Modifiers::SHIFT)] {
            for _ in 0..100 {
                if button(&h, i).0 {
                    break;
                }
                h.key_press_modifiers(keys, egui::Key::Tab);
                h.run_steps(2);
            }
            h.run_steps(30);
            assert_eq!(button(&h, i), (true, true, true), "{i} {size:?} {pixels}");
            let percent = 100.0 * pixels;
            picture(
                &mut h,
                &format!(
                    "keyboard in the list of runs, {i}, {} wide, {percent} %",
                    size[0]
                ),
            );
        }
    }
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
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

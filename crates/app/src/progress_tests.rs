//! What the window says of runs while they go on, with a stand-in engine that says what a test has it say.

use super::frame_tests::in_one_line;
use super::small_window_tests::sized;
use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable as _};
use ras_gui_core::commands::Command;
use ras_gui_core::native::{Task, Texts};
use ras_gui_core::progress::{Stage, UNREPORTED};
use serde_json::json;
use std::io::Write as _;

/// The smallest window, and what 1920 x 1080 leaves at 200 %.
const SIZES: [([f32; 2], f32); 2] = [([900.0, 560.0], 1.0), ([960.0, 480.0], 2.0)];

/// The window on a project whose first plans are run by an engine that is told what to say.
fn going(name: &str, plans: &[(&str, &str)], size: [f32; 2], pixels: f32) -> Told {
    let (prj, engine) = small_project(name);
    let dir = prj.parent().unwrap().to_owned();
    for (n, what) in plans {
        does(&dir, n, what);
    }
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    app.hold_maps = true;
    open(&mut app, &prj);
    app.at_once = 2;
    app.threads = 1;
    app.ticked = plans.iter().map(|(n, _)| format!("p{n}")).collect();
    let mut h = sized(app, size, pixels);
    h.state_mut().map_job = None;
    wait(&mut h, "assessment", checked);
    let button = match plans.len() {
        1 => "Run 1 ticked plan".to_owned(),
        n => format!("Run {n} ticked plans"),
    };
    h.get_by_label(&button).click();
    h.run_steps(2);
    wait(&mut h, "start", |a| a.before.is_none() && a.busy());
    Told { h, dir }
}

struct Told {
    h: Harness<'static, App>,
    dir: PathBuf,
}

impl Told {
    fn say(&self, plan: &str, line: &str) {
        let start = Instant::now();
        let folder = loop {
            let runs = std::fs::read_dir(self.dir.join("fast-unsteady-runs"));
            let runs = runs.into_iter().flatten().flatten().map(|r| r.path());
            let mut mine = runs.filter(|r| {
                let name = r.file_name().unwrap().to_string_lossy();
                name.starts_with(&format!("p{plan}-")) && r.join("results.partial").exists()
            });
            if let Some(run) = mine.next() {
                break run;
            }
            assert!(start.elapsed().as_secs() < 40, "p{plan} did not start");
            std::thread::sleep(Duration::from_millis(20));
        };
        let file = std::fs::File::options()
            .append(true)
            .create(true)
            .open(folder.join("say"));
        writeln!(file.unwrap(), "{line}").unwrap();
    }

    /// Has the engine be at this share of the plan's 36 hours, and waits until the window knows it, and
    /// when the plan begins.
    fn at(&mut self, plan: &str, share: f64, more: &str) {
        let hours = 36.0 * share;
        self.say(
            plan,
            &format!(
                r#"{{"schema":"fast-unsteady-progress/v1","sim_hours":{hours},"total_hours":36{more}}}"#
            ),
        );
        let number = format!("p{plan}");
        wait(&mut self.h, "news", |a| {
            let run = a.running.iter().find(|r| r.run.plan == number).unwrap();
            let now = run.run.standing();
            let there = now.share.is_some_and(|s| (s - share).abs() < 1e-6);
            there && (now.simulated.is_some() || now.stage != Stage::Computing)
        });
    }

    fn end(mut self) {
        self.h.state_mut().stop_all();
        wait(&mut self.h, "stop", |a| !a.busy());
        drop(self.h);
        remove(&self.dir);
    }
}

/// How often this is drawn in full, whatever a screen reader is told.
pub(super) fn drawn(h: &Harness<'static, App>, text: &str) -> usize {
    let texts = look::tests::texts(&h.output().shapes);
    let whole = texts.iter().filter(|(t, _)| !t.galley.elided);
    whole.filter(|(t, _)| t.galley.text() == text).count()
}

#[test]
fn a_run_says_its_stage_wherever_it_is_shown() {
    let _window = one_window();
    let mut told = going("stages", &[("02", "told")], SIZE, 1.0);
    let ctx = told.h.ctx.clone();
    told.h.state_mut().set_agent_access(true, &ctx).unwrap();
    told.h.state_mut().below = Some(Tab::Runs);
    told.h.run_steps(5);
    let everywhere = |told: &Told, words: &str| {
        // On the plan's page and under Runs, in the list of plans, and at the bottom.
        let h = &told.h;
        assert_eq!(h.get_all_by_label(words).count(), 2, "{words}");
        h.get_by_label(&format!("Large storm {words}"));
        h.get_by_label(&format!("p02: {words}"));
    };
    everywhere(&told, "Reading the model");
    picture(&mut told.h, "progress, reading");
    told.at("02", 0.34, "");
    everywhere(&told, "Computing 30 %");
    // What is drawn is exact, with the moment in the way HEC-RAS writes it.
    assert_eq!(drawn(&told.h, "● Computing 34 %"), 3);
    assert_eq!(drawn(&told.h, "● p02: Computing 34 %"), 1);
    assert_eq!(drawn(&told.h, "01JAN2024 12:14"), 2);
    picture(&mut told.h, "progress, computing");
    let doing = "Computing 34 %, 01JAN2024 12:14";
    let status = told.h.state_mut();
    let status = status.perform(Command::RunStatus { run: None }, &ctx);
    let status = status.unwrap().value;
    assert_eq!(status["runs"][0]["stage"], "Computing");
    assert_eq!(status["runs"][0]["progress"], 0.34);
    assert_eq!(status["runs"][0]["doing"], doing);
    assert_eq!(status["runs"][0]["written"], json!(null));
    assert_eq!(status["overall"], "Engine: 0 of 1 plan, 34 % computed");
    let server = told.h.state().agent.server.as_ref().unwrap();
    let (url, token) = (server.url(), server.token().to_owned());
    let asked = json!({"kind": "run", "plan": "p02"}).to_string();
    let reply = std::thread::spawn(move || agent_call(&url, &token, "snapshot", &asked));
    let reply = said(&reply.join().unwrap()).0;
    assert!(reply.contains(doing), "{reply}");

    told.at("02", 1.0, r#","phase":"write","write_fraction":0.4"#);
    everywhere(&told, "Writing the results 40 %");
    let status = told.h.state_mut();
    let status = status.perform(Command::RunStatus { run: None }, &ctx);
    let status = &status.unwrap().value["runs"][0];
    // All of the time is computed.
    assert_eq!(status["progress"], 1.0);
    assert_eq!(status["written"], 0.4);
    picture(&mut told.h, "progress, writing");
    told.say("02", "end");
    wait(&mut told.h, "end", |a| !a.busy());
    told.h
        .get_by_label("reading 0.1 s, setup 0.0 s, computing 0.3 s, writing 0.1 s");
    picture(&mut told.h, "progress, done");
    told.end();
}

/// Where everything is that has words.
fn places(h: &Harness<'static, App>) -> Vec<egui::Rect> {
    let nodes = h.get_all(By::new().predicate(|n| n.label().is_some()));
    // The slider of a scrolled list is not in question, and pixels are.
    let round = |r: egui::Rect| egui::Rect::from_min_max(r.min.round(), r.max.round());
    nodes.map(|n| round(n.rect())).collect()
}

#[test]
fn nothing_moves_while_the_numbers_change() {
    let _window = one_window();
    for (size, pixels) in SIZES {
        let name = format!("still {pixels}");
        let mut told = going(&name, &[("02", "told")], size, pixels);
        told.h.state_mut().settings.dark = pixels > 1.0;
        told.h.run_steps(5);
        let page = |told: &Told, label: &str| {
            let words = told.h.get_all_by_label(label).next().unwrap().rect();
            assert!(told.h.ctx.content_rect().contains_rect(words), "{words:?}");
            words
        };
        let reading = ["Reading the model", "Stop, Compute"].map(|w| page(&told, w));
        told.at("02", 0.11, "");
        let now = ["Computing 10 %", "Stop, Compute"].map(|w| page(&told, w));
        assert_eq!(now, reading);
        let before = places(&told.h);
        // Long enough for a time left, with steps that differ.
        for i in 0..14 {
            std::thread::sleep(Duration::from_millis(450));
            let step = format!(r#","step_seconds":{}"#, 10 - i % 3);
            told.at("02", 0.13 + 0.06 * f64::from(i), &step);
            assert_eq!(places(&told.h), before, "{size:?} at step {i}");
        }
        let now = told.h.state().running[0].run.standing();
        assert!(now.left.is_some() && now.step.is_some(), "{now:?}");
        assert_eq!(drawn(&told.h, &now.outlook()), 1);
        // There is no room for the time step beside it.
        assert_eq!(drawn(&told.h, now.simulated.as_ref().unwrap()), 1);
        in_one_line(
            &told.h,
            &["Stop the runs", "CLB Engineering, about this program"],
        );
        picture(&mut told.h, &format!("progress, small {pixels}"));
        told.at("02", 1.0, r#","done":true"#);
        let now = ["Writing the results", "Stop, Compute"].map(|w| page(&told, w));
        assert_eq!(now, reading);
        told.end();
    }
}

#[test]
fn an_engine_that_reports_nothing_says_so_once() {
    let _window = one_window();
    let plans = [("02", "told in 1D")];
    let mut told = going("silent", &plans, [900.0, 560.0], 1.0);
    told.h.state_mut().below = Some(Tab::Runs);
    told.h.run_steps(5);
    assert_eq!(told.h.get_all_by_label(UNREPORTED).count(), 1);
    assert_eq!(told.h.get_all_by_label("Computing").count(), 2);
    told.h.get_by_label("Large storm Computing");
    // Each stays in its own panel, however narrow that is.
    let stages = told.h.get_all_by_label("Computing").map(|n| n.rect());
    let mut stages: Vec<_> = stages.collect();
    stages.sort_by(|a, b| a.left().total_cmp(&b.left()));
    assert!(stages[0].right() < stages[1].left(), "{stages:?}");
    picture(&mut told.h, "progress, silent engine");
    // It was wrong about that.
    told.at("02", 0.5, "");
    assert!(told.h.query_by_label(UNREPORTED).is_none());
    told.h.get_by_label("Large storm Computing 50 %");
    told.end();
}

/// Holds the comparison of the run that ended last until this is told.
fn compares_the_last(h: &mut Harness<'static, App>) -> std::sync::mpsc::Sender<()> {
    let ctx = h.ctx.clone();
    let (go, held) = std::sync::mpsc::channel::<()>();
    let app = h.state_mut();
    let run = app.runs[0].output.clone().unwrap();
    let compares = Job::start(&ctx, move || {
        let _ = held.recv();
        Err("not read".into())
    });
    app.compared.insert(run, compares);
    h.run_steps(3);
    go
}

fn run_status(h: &mut Harness<'static, App>) -> serde_json::Value {
    let ctx = h.ctx.clone();
    let status = h.state_mut();
    let status = status.perform(Command::RunStatus { run: None }, &ctx);
    status.unwrap().value
}

/// Nobody knows how much of it was computed, and how much was left.
#[test]
fn a_plan_that_did_not_come_to_its_end_leaves_out_how_much_of_all_is_computed() {
    let _window = one_window();
    for (name, second) in [("refused", "refuse when run"), ("stopped", "told")] {
        let plans = [("01", "told"), ("02", second)];
        let mut told = going(&format!("together, {name}"), &plans, SIZE, 1.0);
        told.at("01", 0.5, "");
        if second == "told" {
            told.at("02", 0.5, "");
            let all = run_status(&mut told.h)["overall"].clone();
            assert_eq!(all, "Engine: 0 of 2 plans, 50 % computed");
            let running = &told.h.state().running;
            running
                .iter()
                .find(|a| a.run.plan == "p02")
                .unwrap()
                .run
                .cancel();
        }
        wait(&mut told.h, "its end", |a| a.finished == 1);
        told.h.run_steps(3);
        let all = run_status(&mut told.h)["overall"].clone();
        assert_eq!(all, "Engine: 1 of 2 plans", "{name}");
        // Above the list and at the bottom.
        assert_eq!(told.h.get_all_by_label("Engine: 1 of 2 plans").count(), 2);
        let percent = told.h.query_all_by_label_contains("% computed");
        assert_eq!(percent.count(), 0);
        told.h.get_by_label("Small storm Computing 50 %");
        picture(&mut told.h, &format!("progress, one {name}"));
        told.end();
    }
}

/// An agent would take it for done, while the window says otherwise.
#[test]
fn an_agent_hears_of_the_last_comparison() {
    let _window = one_window();
    let mut told = going("last comparison", &[("02", "told")], SIZE, 1.0);
    told.say("02", "end");
    wait(&mut told.h, "end", |a| !a.busy());
    let go = compares_the_last(&mut told.h);
    told.h.get_by_label("Large storm Comparing with HEC-RAS");
    let now = run_status(&mut told.h);
    assert_eq!(
        (&now["state"], &now["comparing"]),
        (&json!("finished"), &json!(1))
    );
    go.send(()).unwrap();
    wait(&mut told.h, "the comparison", |a| a.comparing() == 0);
    assert_eq!(run_status(&mut told.h)["comparing"], 0);
    // Also when nothing was run.
    told.h.state_mut().runs.clear();
    assert_eq!(
        run_status(&mut told.h),
        json!({"state": "idle", "comparing": 0})
    );
    told.end();
}

/// Also of one from before the last start, and of those that are due when a project is opened.
#[test]
fn an_agent_hears_of_every_comparison() {
    let _window = one_window();
    let mut told = going("every comparison", &[("02", "told")], SIZE, 1.0);
    told.say("02", "end");
    wait(&mut told.h, "end", |a| !a.busy());
    snapshot_notice(&mut told.h);
    let go = compares_the_last(&mut told.h);
    press(&mut told.h, "Run 1 ticked plan");
    assert!(
        told.h.state().before.is_some() || told.h.state().busy(),
        "second run not requested"
    );
    wait(&mut told.h, "second run", |a| a.before.is_none());
    assert!(told.h.state().active("p02").is_some());
    let now = run_status(&mut told.h);
    assert_eq!(
        (&now["state"], &now["comparing"]),
        (&json!("running"), &json!(1))
    );
    // Of this start none is.
    assert_eq!(now["overall"], "Engine: 0 of 1 plan");
    told.say("02", "end");
    wait(&mut told.h, "end", |a| !a.busy());
    assert_eq!(run_status(&mut told.h)["comparing"], 1);
    go.send(()).unwrap();
    wait(&mut told.h, "the comparison", |a| a.all_comparing() == 0);

    let app = told.h.state_mut();
    let project = app.project.clone().unwrap();
    open(app, &project.path);
    let project = Arc::make_mut(app.project.as_mut().unwrap());
    project.plans[1].native_results = Some(told.dir.join("M.p02.hdf"));
    app.compare_latest();
    let now = run_status(&mut told.h);
    assert_eq!(
        (&now["state"], &now["comparing"]),
        (&json!("finished"), &json!(1))
    );
    told.end();
}

/// What ended in the project before was not asked for together with it.
#[cfg(windows)]
#[test]
fn a_run_that_goes_on_is_counted_without_those_of_the_project_before() {
    let _window = one_window();
    let (mut child, prj, _) = super::runs_tests::elsewhere("the next project");
    child.kill().unwrap();
    child.wait().unwrap();
    let mut told = going("the project before", &[("02", "told")], SIZE, 1.0);
    told.say("02", "end");
    wait(&mut told.h, "end", |a| a.finished == 1 && !a.busy());
    let app = told.h.state_mut();
    let dir = prj.parent().unwrap();
    app.settings.file = Some(dir.join("settings/settings.json"));
    open(app, &prj);
    assert_eq!(app.running.len(), 1);
    told.h.run_steps(3);
    told.h.get_by_label("Engine: 0 of 1 plan");
    let now = run_status(&mut told.h);
    assert_eq!(
        (&now["state"], &now["finished"]),
        (&json!("running"), &json!(0))
    );
    assert_eq!(now["overall"], "Engine: 0 of 1 plan");
    told.end();
    remove(dir);
}

#[test]
fn several_plans_say_how_far_they_are_together() {
    let _window = one_window();
    let plans = [("01", "told"), ("02", "told"), ("03", "told")];
    let mut told = going("together", &plans, SIZE, 1.0);
    told.at("01", 0.6, "");
    told.at("02", 0.3, "");
    let h = &told.h;
    h.get_by_label("Small storm Computing 60 %");
    h.get_by_label("Large storm Computing 30 %");
    h.get_by_label("Large storm after Waiting to start");
    h.get_by_label("Engine: 0 of 3 plans, 30 % computed");
    h.get_by_label("Engine: 0 of 3 plans");
    h.get_by_label("2 running, 1 waiting");
    assert_eq!(drawn(&told.h, "2 running, 1 waiting, 30 % computed"), 1);
    picture(&mut told.h, "progress, several");
    told.h.state_mut().settings.dark = true;
    told.h.run_steps(5);
    picture(&mut told.h, "progress, several, dark");
    told.at("01", 1.0, r#","done":true"#);
    told.say("01", "end");
    wait(&mut told.h, "the first", |a| a.finished == 1);
    told.at("03", 0.0, "");
    told.h.get_by_label("Engine: 1 of 3 plans, 40 % computed");

    // It only counts once it has been compared with HEC-RAS.
    let go = compares_the_last(&mut told.h);
    told.h.get_by_label("Engine: 0 of 3 plans, 40 % computed");
    told.h.get_by_label("2 running, 1 being compared");
    told.h.get_by_label("Small storm Comparing with HEC-RAS");
    go.send(()).unwrap();
    wait(&mut told.h, "the comparison", |a| a.comparing() == 0);
    told.h.get_by_label("Engine: 1 of 3 plans");
    told.end();
}

#[test]
fn hec_ras_says_its_stage_in_the_same_places() {
    let _window = one_window();
    for (size, pixels) in SIZES {
        let (mut app, dir) = with_hec_ras(&format!("stage of HEC-RAS {pixels}"));
        app.hold_maps = true;
        let plan = dir.join("M.p04");
        let text = std::fs::read_to_string(&plan).unwrap();
        std::fs::write(&plan, text + "Fake=computes on\n").unwrap();
        let prj = app.project.as_ref().unwrap().path.clone();
        open(&mut app, &prj);
        let mut h = sized(app, size, pixels);
        let ctx = h.ctx.clone();
        h.state_mut().map_job = None;
        h.state_mut().select(3, &ctx);
        h.state_mut().run_in_hec_ras(&[3], &ctx);
        wait(&mut h, "computing", |a| {
            let now = a.make.standing("p04");
            now.is_some_and(|now| now.left.is_some())
        });
        h.get_by_label("Never computed Computing 10 %");
        // Above the list and on the plan's page.
        assert_eq!(h.get_all_by_label("Computing 10 %").count(), 2);
        for words in ["● Computing 13 %", "02JAN1900 03:20", "about 2 min left"] {
            // The list may have to be scrolled to the plan.
            assert!(drawn(&h, words) >= 2, "{words}");
        }
        h.get_by_label("p04: Computing 10 %, HEC-RAS 6.4.1");
        assert_eq!(
            h.state().make.now().unwrap(),
            "HEC-RAS 6.4.1, p04: Computing 13 %, 02JAN1900 03:20, about 2 min left"
        );
        picture(&mut h, &format!("progress, HEC-RAS {pixels}"));
        h.state_mut().make.stop();
        wait(&mut h, "stop", |a| !a.make.working());
        drop(h);
        remove(&dir);
    }
}

/// The Rust program refused the first plan, which waits for HEC-RAS then, and works on the second.
#[test]
fn the_stage_is_that_of_the_plan_that_is_worked_on() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("stage of the second");
    app.hold_maps = true;
    app.below = Some(Tab::Runs);
    let Some(Job::Ready(tools)) = &mut app.make.tools else {
        panic!("no tools")
    };
    tools.precompute = tools.python.clone();
    let mut h = sized(app, SIZE, 1.0);
    let ctx = h.ctx.clone();
    let project = h.state().project.clone().unwrap();
    let plans: Vec<_> = project.plans[4..].iter().collect();
    let none = Texts::default();
    h.state_mut().order(
        &plans,
        Task::Prepare,
        Some(Version::V70),
        &none,
        false,
        &ctx,
    );
    wait(&mut h, "the second", |a| a.make.stage("p06") == Some(true));
    assert_eq!(h.state().make.stage("p05"), Some(false));
    assert!(h.state().make.standing("p05").is_none());
    h.run_steps(2);
    h.get_by_label("Never computed Waiting to start");
    h.get_by_label("Never computed Pre-compute");
    h.get_by_label("p06 in the Rust program");
    h.get_by_label("p06: Pre-compute, Rust program");
    h.state_mut().make.stop();
    wait(&mut h, "stop", |a| !a.make.working());
    drop(h);
    remove(&dir);
}

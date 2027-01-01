//! What the window says of runs while they go on, with a stand-in engine that says what a test has it say.

use super::frame_tests::in_one_line;
use super::small_window_tests::sized;
use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable as _};
use ras_gui_core::commands::Command;
use ras_gui_core::progress::UNREPORTED;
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

    /// Has the engine be at this share of the plan's 36 hours, and waits until the window knows it.
    fn at(&mut self, plan: &str, share: f64, more: &str) {
        let hours = 36.0 * share;
        self.say(
            plan,
            &format!(
                r#"{{"schema":"fast-unsteady-progress/v1","sim_hours":{hours},"total_hours":36{more}}}"#
            ),
        );
        let number = format!("p{plan}");
        let done = more.contains("true");
        wait(&mut self.h, "news", |a| {
            let run = a.running.iter().find(|r| r.run.plan == number).unwrap();
            let now = run.run.standing();
            now.share
                .map_or(done && now.bar() == Some(1.0), |s| (s - share).abs() < 1e-6)
        });
    }

    fn end(mut self) {
        self.h.state_mut().stop_all();
        wait(&mut self.h, "stop", |a| !a.busy());
        drop(self.h);
        std::fs::remove_dir_all(&self.dir).unwrap();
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
    told.h.state_mut().set_agent_access(true, &ctx);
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
    assert_eq!(status["overall"], "0 of 1 done, 34 % of all");
    let server = told.h.state().agent.server.as_ref().unwrap();
    let (url, token) = (server.url(), server.token().to_owned());
    let asked = json!({"kind": "run", "plan": "p02"}).to_string();
    let reply = std::thread::spawn(move || agent_call(&url, &token, "snapshot", &asked));
    let reply = said(&reply.join().unwrap()).0;
    assert!(reply.contains(doing), "{reply}");

    told.at("02", 1.0, r#","done":true"#);
    everywhere(&told, "Writing the results");
    picture(&mut told.h, "progress, writing");
    told.say("02", "end");
    wait(&mut told.h, "end", |a| !a.busy());
    told.h
        .get_by_label("reading 1.5 s, computing 31.0 s, writing 6.0 s");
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
        let reading = page(&told, "Reading the model");
        told.at("02", 0.11, "");
        assert_eq!(page(&told, "Computing 10 %"), reading);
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
        assert_eq!(page(&told, "Writing the results"), reading);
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
    h.get_by_label("0 of 3 done, 30 % of all");
    h.get_by_label("0 of 3 done");
    h.get_by_label("2 running, 1 waiting");
    assert_eq!(drawn(&told.h, "2 running, 1 waiting, 30 % of all"), 1);
    picture(&mut told.h, "progress, several");
    told.h.state_mut().settings.dark = true;
    told.h.run_steps(5);
    picture(&mut told.h, "progress, several, dark");
    told.at("01", 1.0, r#","done":true"#);
    told.say("01", "end");
    wait(&mut told.h, "the first", |a| a.finished == 1);
    told.at("03", 0.0, "");
    told.h.get_by_label("1 of 3 done, 40 % of all");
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
            now.is_some_and(|now| now.simulated.is_some())
        });
        h.get_by_label("Never computed Computing");
        // Above the list and on the plan's page.
        assert_eq!(h.get_all_by_label("Computing").count(), 2);
        assert_eq!(drawn(&h, "01JAN2000 00:00"), 2);
        let words = "HEC-RAS 6.4.1, p04: Computing";
        h.get_by_label(words);
        let now = h.state().make.now().unwrap();
        assert_eq!(now, format!("{words}, 01JAN2000 00:00"));
        picture(&mut h, &format!("progress, HEC-RAS {pixels}"));
        h.state_mut().make.stop();
        wait(&mut h, "stop", |a| !a.make.working());
        drop(h);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

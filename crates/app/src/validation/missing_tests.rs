use super::*;
use crate::{small_window_tests::sized, tests::*};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use std::fs;

type Window = egui_kittest::Harness<'static, App>;

fn project(name: &str, mode: &str) -> (App, PathBuf) {
    let (mut app, dir) = with_hec_ras(name);
    let plan = dir.join("M.p02");
    let text = fs::read_to_string(&plan).unwrap();
    fs::write(plan, text.replace("6.41", "7.0.2") + "Then=compare\n").unwrap();
    does(&dir, "02", mode);
    app.make.release = Some("7.0.2".into());
    app.hold_maps = true;
    open(&mut app, &dir.join("M.prj"));
    (app, dir)
}

fn page(app: App) -> Window {
    let mut h = sized(app, [900., 560.], 2.);
    press(&mut h, "Validate");
    h.run_steps(5);
    h.get_by_label("Run what is missing");
    h
}

fn counts(a: &App) -> (usize, usize) {
    (
        a.project
            .as_ref()
            .unwrap()
            .hec_ras_runs
            .iter()
            .filter(|r| r.task == ras_gui_core::native::Task::Compute)
            .count(),
        a.runs.len(),
    )
}

fn question(h: &mut Window) {
    let before = counts(h.state());
    for _ in 0..100 {
        if !h
            .get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled()
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    let run = h.get_by_label("Run and compare");
    assert!(h.ctx.content_rect().contains_rect(run.rect()));
    run.focus();
    h.step();
    h.key_press(egui::Key::Enter);
    for _ in 0..150 {
        h.step();
        if h.query_by_label("Start runs").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    h.run_steps(4);
    assert!(
        h.ctx
            .content_rect()
            .contains_rect(h.get_by_label("Start runs").rect())
    );
    assert_eq!(before, counts(h.state()));
}

#[test]
fn missing_first_run_repeat_and_restart() {
    let _window = one_window();
    let (app, dir) = project("missing-pair", "compare");
    let mut h = page(app);
    for dark in [false, true] {
        h.state_mut().settings.dark = dark;
        h.run_steps(5);
        picture(&mut h, &format!("missing-empty-{dark}"));
        question(&mut h);
        picture(&mut h, &format!("missing-question-{dark}"));
        press(&mut h, "Cancel");
    }
    press(&mut h, "HEC-RAS once more");
    question(&mut h);
    press(&mut h, "Start runs");
    for _ in 0..400 {
        h.step();
        if h.state().validation.table.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    h.run_steps(5);
    picture(&mut h, "missing-complete");
    assert_eq!(counts(h.state()), (2, 1));
    let p = &h.state().validation;
    assert!(p.entries[p.pair[0]].hec && !p.entries[p.pair[1]].hec);
    assert_eq!(p.entries.iter().filter(|e| e.repeat).count(), 1);
    let table = p.table.clone().expect("automatic comparison");
    h.run_steps(10);
    assert!(Arc::ptr_eq(
        &table,
        h.state().validation.table.as_ref().unwrap()
    ));
    assert!(
        h.get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled()
    );
    drop(h);
    let mut app = App::new(Settings::default());
    app.engine = None;
    app.hold_maps = true;
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    assert!(h.state().validation.table.is_none());
    press(&mut h, "Compare");
    wait(&mut h, "manual", |a| a.validation.work.is_none());
    assert!(h.state().validation.table.is_some());
    drop(h);
    remove(dir);
}

fn until(h: &mut Window, what: &str, done: impl Fn(&App) -> bool) {
    for _ in 0..300 {
        h.step();
        if done(h.state()) {
            h.run_steps(5);
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!(
        "{what}: {:?}, {:?}",
        counts(h.state()),
        h.state().validation.error
    )
}

#[test]
fn missing_leaves_out_only_what_cannot_run() {
    let _window = one_window();
    for (mode, expected) in [
        ("refuse", (1, 0)),
        ("refuse when run", (1, 1)),
        ("no engine", (1, 0)),
        ("no native", (0, 1)),
        ("no python", (0, 1)),
        ("neither", (0, 0)),
        ("hold", (1, 1)),
    ] {
        let (mut app, dir) = project(
            &format!("missing-{mode}"),
            if matches!(mode, "refuse" | "refuse when run" | "hold") {
                mode
            } else {
                "compare"
            },
        );
        if matches!(mode, "no engine" | "neither") {
            app.engine = None;
            app.about = None;
        }
        if matches!(mode, "no native" | "neither") {
            app.make.tools = Some(Job::Ready(native::Tools::default()));
        }
        if mode == "no python"
            && let Some(Job::Ready(t)) = &mut app.make.tools
        {
            t.python = None;
        }
        let mut h = page(app);
        if mode == "neither" {
            assert!(
                h.get_by_label("Run and compare")
                    .accesskit_node()
                    .is_disabled()
            );
        } else {
            question(&mut h);
            press(&mut h, "Start runs");
            if mode == "hold" {
                until(&mut h, "running", |a| a.active("p02").is_some());
                press(&mut h, "Stop solver");
            }
            until(&mut h, mode, |a| {
                counts(a) == expected && !a.busy() && !a.make.working()
            });
        }
        assert_eq!(counts(h.state()), expected, "{mode}");
        assert!(h.state().validation.table.is_none());
        drop(h);
        remove(dir);
    }
}

#[test]
fn missing_uses_the_found_file_and_only_the_new_attempt() {
    let _window = one_window();
    let (mut app, dir) = project("missing-found", "compare");
    let prj = dir.join("M.prj");
    let found = dir.join("M.p02.hdf");
    crate::validate_tests::result(&found, 0., false);
    open(&mut app, &prj);
    let mut h = page(app);
    question(&mut h);
    press(&mut h, "Start runs");
    until(&mut h, "pair", |a| a.validation.table.is_some());
    assert_eq!(counts(h.state()), (0, 1));
    assert_eq!(
        h.state().validation.table.as_ref().unwrap().files[0].path,
        found
    );
    let first = h.state().runs[0].output.clone().unwrap();
    h.state_mut().runs[0].started_unix += 86400;
    press(&mut h, "Fast Unsteady Engine");
    question(&mut h);
    press(&mut h, "Start runs");
    until(&mut h, "second pair", |a| {
        a.validation
            .table
            .as_ref()
            .is_some_and(|t| t.files[1].path != first)
    });
    assert_eq!(counts(h.state()), (0, 2));
    assert_eq!(
        h.state().validation.table.as_ref().unwrap().files[1].path,
        *h.state().runs[0].output.as_ref().unwrap()
    );
    drop(h);
    remove(dir);
}

#[test]
fn missing_never_restarts_an_unsettled_attempt() {
    let _window = one_window();
    let (mut app, dir) = project("missing-unknown", "compare");
    let prj = dir.join("M.prj");
    let path = crate::runs_tests::earlier(&prj, "p02", "attempt", "unknown", 1);
    let record = path.with_file_name("run.json");
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    json["attempt"] = "unsettled".into();
    fs::write(record, json.to_string()).unwrap();
    open(&mut app, &prj);
    assert!(app.runs[0].unresolved());
    let h = page(app);
    assert!(
        h.get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(counts(h.state()), (0, 1));
    drop(h);
    remove(dir);
}

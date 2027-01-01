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

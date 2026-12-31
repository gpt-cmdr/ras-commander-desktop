use super::*;
use crate::tests::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

fn dialog(mode: &str) -> (Harness<'static, App>, PathBuf) {
    let (mut app, dir) = with_hec_ras(&format!("copy-{mode}"));
    if mode == "blocked" {
        app.ticked.clear();
        let plans = &mut Arc::make_mut(app.project.as_mut().unwrap()).plans;
        for n in 7..=40 {
            let mut row = plans[5].clone();
            row.number = format!("p{n:02}");
            row.title = format!("Storm {n}");
            plans.push(row);
        }
    }
    std::fs::write(dir.join("M.case"), mode).unwrap();
    let mut h = harness(app);
    h.set_size(egui::vec2(900.0, 560.0));
    h.run_steps(5);
    press(&mut h, "Make a copy…");
    wait(&mut h, "inventory", |a| {
        a.copy
            .as_ref()
            .is_some_and(|d| d.work.is_none() && d.choosing.is_none())
    });
    // Keep temporary paths out of pictures.
    h.state_mut().copy.as_mut().unwrap().folder = r"D:\Projects\Small copy".into();
    h.run_steps(4);
    (h, dir)
}

#[test]
fn changing_choices_discards_a_late_answer() {
    let _window = one_window();
    let (mut h, dir) = dialog("late");
    h.get_by_label("8 files · 12.0 MB · 2 from outside the project folder");
    press(&mut h, "All plans (6)");
    press(&mut h, "Full");
    wait(&mut h, "latest choice", |a| {
        a.copy.as_ref().unwrap().inventory.is_some() && a.stopping.is_empty()
    });
    h.get_by_label("27 files · 34.0 MB · 2 from outside the project folder");
    picture(&mut h, "copy-options");
    h.state_mut().copy.as_mut().unwrap().folder = dir.display().to_string();
    press(&mut h, "Copy");
    wait(&mut h, "existing folder", |a| !a.copying());
    h.get_by_label("That folder already exists. Choose a new name.");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn all_forty_reasons_fit_above_the_decision() {
    let _window = one_window();
    let (mut h, dir) = dialog("blocked");
    h.get_by_label("Can't be run as it is");
    h.get_by_label("All plans (40)");
    assert!(h.state().copy.as_ref().unwrap().all);
    assert_eq!(
        h.state()
            .copy
            .as_ref()
            .unwrap()
            .inventory
            .as_ref()
            .unwrap()
            .blocked
            .len(),
        40
    );
    assert!(h.query_by_label("Copy").is_none());
    let rect = h.get_by_label("Make it anyway").rect();
    assert!(rect.max.y < 560.0 && rect.max.x < 900.0);
    picture(&mut h, "copy-blocked");
    press(&mut h, "Make it anyway");
    wait(&mut h, "report", |a| !a.copying());
    h.get_by_label("Open the copy");
    h.get_by_label("Show in Explorer");
    h.get_by_label("1 file changed · 1 already missing · 1 warning");
    picture(&mut h, "copy-report");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_older_library_explains_what_to_update() {
    let _window = one_window();
    let (h, dir) = dialog("old");
    h.get_by_label("Making a copy needs a newer RAS Commander than the one found (1.2.3).");
    assert!(h.query_by_label("Copy").is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stop_and_close_both_reach_the_copy() {
    let _window = one_window();
    for close in [false, true] {
        let (mut h, dir) = dialog("stop");
        let marker = dir.with_extension("stopped");
        h.state_mut().copy.as_mut().unwrap().folder = marker.display().to_string();
        press(&mut h, "Copy");
        wait(&mut h, "copy started", |a| {
            a.copy
                .as_ref()
                .unwrap()
                .work
                .as_ref()
                .is_some_and(|w| w.doing() == "Copying terrain…")
        });
        if close {
            let ctx = h.ctx.clone();
            h.state_mut().stop_and_close(&ctx);
            assert!(
                h.state()
                    .stopping
                    .iter()
                    .any(|s| matches!(s, Stopping::Copy(_)))
            );
            wait(&mut h, "shutdown", |a| a.stopping.is_empty());
        } else {
            h.key_press(egui::Key::Escape);
            h.run_steps(4);
            assert!(h.state().copying());
            press(&mut h, "Make a copy…");
            assert!(h.state().copying());

            press(&mut h, "Stop");
            wait(&mut h, "stopped", |a| !a.copying());
            h.get_by_label("Copy stopped. You can start again.");
        }
        assert!(marker.exists());
        std::fs::remove_file(marker).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn make_a_copy_opens_at_the_smallest_size_and_escape_closes_it() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("copy-dialog");
    let mut h = harness(app);
    h.set_size(egui::vec2(900.0, 560.0));
    h.run_steps(5);
    press(&mut h, "Make a copy…");
    h.get_by_label("Only the ticked ones (1)");
    assert!(!h.state().copy.as_ref().unwrap().all);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Only the ticked ones (1)").is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn shutdown_shows_the_folder_if_the_worker_leaves_files() {
    let _window = one_window();
    let (mut h, dir) = dialog("left");
    press(&mut h, "Copy");
    wait(&mut h, "copying", |a| {
        a.copy
            .as_ref()
            .unwrap()
            .work
            .as_ref()
            .is_some_and(|w| w.doing() == "Copying terrain…")
    });
    picture(&mut h, "copy-progress");
    let ctx = h.ctx.clone();
    h.state_mut().stop_and_close(&ctx);
    wait(&mut h, "shutdown", |a| a.stopping.is_empty());
    assert!(
        h.state()
            .unfinished_copy
            .as_ref()
            .unwrap()
            .contains(&dir.display().to_string())
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn opening_the_inventory_leaves_a_running_plan_alone() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("copy-running");
    let mut h = harness(app);
    let ctx = h.ctx.clone();
    h.state_mut().run_in_hec_ras(&[5], &ctx);
    wait(&mut h, "running", |a| {
        a.make.now().is_some_and(|s| s.contains("nothing"))
    });
    press(&mut h, "Make a copy…");
    wait(&mut h, "choices", |a| {
        a.copy.as_ref().is_some_and(|d| d.work.is_none())
    });
    h.get_by_label("Every plan can be run");
    assert!(h.state().make.working());
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    h.state_mut().make.stop();
    wait(&mut h, "stopped", |a| !a.make.working());
    drop(h);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_relative_project_stays_the_same_when_python_changes_folder() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("copy-relative");
    let mut project = app.project.as_ref().unwrap().as_ref().clone();
    project.path = PathBuf::from("Small/M.prj");
    app.start_copy(&egui::Context::default(), &project);
    assert_eq!(
        app.copy.as_ref().unwrap().project,
        std::env::current_dir().unwrap().join("Small/M.prj")
    );
    app.dismiss_copy();
    for name in ["Small copy", "Small copy 2"] {
        std::fs::create_dir(dir.join(name)).unwrap();
    }
    assert_eq!(beside(&dir.join("Small/M.prj")), dir.join("Small copy 3"));
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

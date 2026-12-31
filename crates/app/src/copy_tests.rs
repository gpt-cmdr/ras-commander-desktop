use super::*;
use crate::tests::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

fn dialog(mode: &str) -> (Harness<'static, App>, PathBuf) {
    let (app, dir) = with_hec_ras(&format!("copy-{mode}"));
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
            press(&mut h, "Stop");
            wait(&mut h, "stopped", |a| !a.copying());
            h.get_by_label("Copy stopped. You can start again.");
        }
        assert!(dir.join("M.stopped").exists());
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
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Only the ticked ones (1)").is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

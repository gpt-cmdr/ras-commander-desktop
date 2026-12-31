use super::*;
use crate::tests::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ras_gui_core::native::Tools;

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

/// With all that can be above the decision. The second size is what 1920 x 1080 leaves at 200 %.
#[test]
fn the_box_for_snapshots_leaves_the_decision_in_view() {
    let _window = one_window();
    let (mut h, dir) = dialog("blocked");
    let mut outside = Vec::new();
    for size in [[900.0, 560.0], [960.0, 480.0]] {
        for changed in [false, true] {
            let copy = h.state_mut().copy.as_mut().unwrap();
            copy.inventory.as_mut().unwrap().snapshot_bytes = 12_000_000;
            copy.changed = changed;
            h.set_size(size.into());
            h.run_steps(4);
            let window = h.ctx.content_rect().shrink(4.0);
            for label in [
                "Make a copy",
                "Include snapshots (12.0 MB)",
                "Make it anyway",
                "Cancel",
            ] {
                let at = h.get_by_label(label).rect();
                if !window.contains_rect(at) {
                    outside.push(format!("{size:?}, changed {changed}: {label} at {at:?}"));
                }
            }
            let more = if changed { ", changed" } else { "" };
            picture(&mut h, &format!("copy with snapshots, {}{more}", size[1]));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
    assert!(outside.is_empty(), "{outside:#?}");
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
fn a_python_that_was_too_slow_is_looked_for_again() {
    let _window = one_window();
    let mut app = App::new(Settings::default());
    app.engine = None;
    let (prj, _) = small_project("copy-slow-python");
    open(&mut app, &prj);
    app.make.tools = Some(Job::Ready(Tools {
        python_too_slow: true,
        ..Tools::default()
    }));
    let mut h = harness(app);
    h.run_steps(3);
    press(&mut h, "Make a copy…");
    wait(&mut h, "message", |a| {
        a.copy.as_ref().is_some_and(|d| d.error.is_some())
    });
    h.run_steps(3);
    h.get_by_label_contains("did not answer in time");
    assert!(h.query_by_label_contains("Choose a Python").is_none());
    picture(&mut h, "copy-slow-python");
    press(&mut h, "Check again");
    let kept = |a: &App| {
        let tools = a.make.tools.as_ref().and_then(Job::ready);
        tools.is_some_and(|t| t.python_too_slow && t.releases.is_empty())
    };
    assert!(!kept(h.state()), "the old answer was used again");
    drop(h);
    std::fs::remove_dir_all(prj.parent().unwrap()).unwrap();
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

#[test]
fn review_long_destination_in_report_fits_at_900x560() {
    let _window = one_window();
    let (mut h, dir) = dialog("blocked");
    let long_folder = r"D:\Projects\Region_A\Subbasin_01\Calibration_2026\Scenario_Final_Revised\Very_Long_Project_Folder_Name_Number_01\Subfolder_A\Subfolder_B\Subfolder_C\Model_Copy_With_Full_Results_Backup_2026_01";
    h.state_mut().copy.as_mut().unwrap().folder = long_folder.into();
    h.run_steps(4);
    press(&mut h, "Make it anyway");
    wait(&mut h, "report", |a| !a.copying());
    picture(&mut h, "review-long-dest-report");
    let win = h.ctx.content_rect();
    let heading = h.get_by_label("Copy made").rect();
    let open_btn = h.get_by_label("Open the copy").rect();
    assert!(
        win.contains_rect(heading) && win.contains_rect(open_btn),
        "win={win:?} heading={heading:?} open_btn={open_btn:?}"
    );
    // Check modal vertical bounds via the modal's top heading and bottom scroll item visibility
    let modal_clipped = heading.min.y < win.min.y + 1.0;
    assert!(
        !modal_clipped,
        "modal pushed to/past top edge of 900x560 window: heading={heading:?}, win={win:?}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn review_keyboard_only_reaches_last_reason() {
    let _window = one_window();
    let (mut h, dir) = dialog("blocked");
    let last = "Plan 40 — Flow file u40, line 17 reads Rain.dss, which isn't there.";
    let before = h.get_by_label(last).rect();
    for _ in 0..10 {
        h.key_press(egui::Key::PageDown);
        h.run_steps(3);
    }
    h.key_press(egui::Key::End);
    h.run_steps(4);
    picture(&mut h, "review-keyboard-blocked");
    let after = h.get_by_label(last).rect();
    assert!(
        (after.min.y - before.min.y).abs() > 1.0,
        "keyboard PageDown/End did not scroll blocked reasons: before={before:?} after={after:?}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn review_200_percent_scale_dialog_fits() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("copy-scale200");
    app.ticked.clear();
    let plans = &mut Arc::make_mut(app.project.as_mut().unwrap()).plans;
    for n in 7..=40 {
        let mut row = plans[5].clone();
        row.number = format!("p{n:02}");
        row.title = format!("Storm {n}");
        plans.push(row);
    }
    std::fs::write(dir.join("M.case"), "blocked").unwrap();
    // 1920x1080 screen at 200% Windows scale (minus taskbar & title bar) is ~960x480 logical points
    let mut h = Harness::builder()
        .with_size([960.0, 480.0])
        .with_pixels_per_point(2.0)
        .wgpu()
        .build_ui_state(
            |ui, app: &mut App| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx, None);
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    press(&mut h, "Make a copy…");
    wait(&mut h, "inventory", |a| {
        a.copy
            .as_ref()
            .is_some_and(|d| d.work.is_none() && d.choosing.is_none())
    });
    h.state_mut().copy.as_mut().unwrap().folder = r"D:\Projects\Small copy".into();
    h.run_steps(4);
    picture(&mut h, "review-scaled-200");
    let win = h.ctx.content_rect();
    let btn = h.get_by_label("Make it anyway").rect();
    let heading = h.get_by_label("Make a copy").rect();
    assert!(
        win.contains_rect(btn) && win.contains_rect(heading),
        "clipped at 960x480 @ 200%: win={win:?} heading={heading:?} btn={btn:?}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn review_opening_another_project_while_copy_is_hidden() {
    let _window = one_window();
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
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.state().copying());
    // Open a second project while the first project's copy is hidden
    let (other_prj, _) = small_project("copy-other");
    let other_dir = other_prj.parent().unwrap().to_owned();
    let ctx = h.ctx.clone();
    h.state_mut().open_project(&other_prj, &ctx);
    wait(&mut h, "opened other", |a| a.opening.is_none());
    assert_ne!(h.state().project.as_ref().unwrap().path, other_prj);
    assert!(!h.state().can_open());
    press(&mut h, "Make a copy…");
    press(&mut h, "Stop");
    wait(&mut h, "stopped", |a| !a.copying());
    std::fs::remove_file(marker).unwrap();
    std::fs::remove_dir_all(other_dir).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_hidden_copy_is_stopped_in_the_line_at_the_bottom() {
    let _window = one_window();
    let (mut h, dir) = dialog("stop");
    let marker = dir.with_extension("stopped");
    h.state_mut().copy.as_mut().unwrap().folder = marker.display().to_string();
    press(&mut h, "Copy");
    wait(&mut h, "copy started", |a| {
        let work = a.copy.as_ref().unwrap().work.as_ref();
        work.is_some_and(|w| w.doing() == "Copying terrain…")
    });
    assert!(h.query_by_label("Stop the copy").is_none());
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    h.get_by_label("A copy is being made");
    picture(&mut h, "frame, a copy is being made");
    press(&mut h, "Stop the copy");
    wait(&mut h, "stopped", |a| !a.copying());
    std::fs::remove_file(marker).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn review_open_the_copy_identifies_which_folder_is_open() {
    let _window = one_window();
    let (mut h, dir) = dialog("late");
    let copy_dir = dir.join("Small copy");
    let _ = std::fs::remove_dir_all(&copy_dir);
    std::fs::create_dir(&copy_dir).unwrap();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let p = entry.unwrap().path();
        if p.is_file() {
            std::fs::copy(&p, copy_dir.join(p.file_name().unwrap())).unwrap();
        }
    }
    // Use a non-existing path first for fake_engine, then swap to real copy_dir
    let fake_dest = dir.join("Small copy target");
    h.state_mut().copy.as_mut().unwrap().folder = fake_dest.display().to_string();
    press(&mut h, "Copy");
    wait(&mut h, "done", |a| {
        a.copy.as_ref().is_some_and(|d| d.done.is_some())
    });
    // Point done.project to our real copied folder so Open the copy succeeds
    h.state_mut()
        .copy
        .as_mut()
        .unwrap()
        .done
        .as_mut()
        .unwrap()
        .project = copy_dir.join("M.prj");
    press(&mut h, "Open the copy");
    wait(&mut h, "opened copy", |a| a.opening.is_none());
    assert_eq!(
        h.state().project.as_ref().unwrap().path,
        copy_dir.join("M.prj")
    );
    picture(&mut h, "review-after-open-copy");
    let shows_copy_folder = h.query_by_label_contains("Small copy").is_some();
    let _ = std::fs::remove_dir_all(&copy_dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        shows_copy_folder,
        "after Open the copy, nothing on screen shows that 'Small copy' is open rather than the original"
    );
}

#[test]
fn drive_root_needs_a_destination_on_another_drive() {
    for folder in ["", r"D:\"] {
        assert_eq!(destination_name(folder, Path::new(r"D:\M.prj")), "M copy");
    }
    assert!(beside(Path::new(r"D:\M.prj")).as_os_str().is_empty());
}

#[test]
fn blocked_choices_explain_preparation_and_plan_numbers() {
    let _window = one_window();
    let (h, dir) = dialog("blocked");
    h.get_by_label("Choose where…");
    h.get_by_label_contains("p01, p02");
    h.get_by_label_contains("HEC-RAS will prepare all plans again");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_changed_list_needs_a_new_decision() {
    let _window = one_window();
    let (mut h, dir) = dialog("changed");
    press(&mut h, "Copy");
    wait(&mut h, "changed", |a| !a.copying());
    h.get_by_label_contains("The list has changed");
    h.get_by_label("Make it anyway");
    assert!(h.query_by_label("Open the copy").is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_corrected_destination_needs_no_new_inventory() {
    let _window = one_window();
    let (mut h, dir) = dialog("late");
    h.state_mut().copy.as_mut().unwrap().folder = format!("  {}  ", dir.display());
    press(&mut h, "Copy");
    wait(&mut h, "existing", |a| !a.copying());
    h.get_by_label("That folder already exists. Choose a new name.");
    h.state_mut().copy.as_mut().unwrap().folder = r"D:\Projects\New".into();
    h.run_steps(3);
    h.get_by_label("Copy");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_title_of_the_window_names_the_project_and_its_folder_once() {
    let dir = std::env::temp_dir().join(format!("ras-gui-title-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("M.prj");
    std::fs::write(&file, "Proj Title=Mill Creek \nEnglish Units\n").unwrap();
    assert_eq!(
        window_title(&Project::open(&file).unwrap()),
        format!("Mill Creek — {} — RAS Commander Desktop", dir.display())
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

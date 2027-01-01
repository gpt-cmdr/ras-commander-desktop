//! A press on a button must not be lost when a notice appears or disappears, or while a plan is
//! checked again.

use super::small_window_tests::sized;
use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ras_gui_core::commands::Command;
use ras_gui_core::native::NativeRun;
use serde_json::json;

type Window = Harness<'static, App>;

fn node_id(node: &egui_kittest::Node<'_>) -> egui::accesskit::NodeId {
    egui::accesskit::NodeId((u128::from(node.accesskit_node().id()) >> 64) as u64)
}

fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn allow_slow_clicks(h: &mut Window) {
    h.ctx
        .options_mut(|o| o.input_options.max_click_duration = 60.0);
}

fn same_rect(a: egui::Rect, b: egui::Rect) -> bool {
    // An active (pressed) button has a 0.5 pt wider stroke on each side than an inactive/disabled one.
    (a.min.x - b.min.x).abs() <= 0.5
        && (a.min.y - b.min.y).abs() <= 0.5
        && (a.max.x - b.max.x).abs() <= 1.0
        && (a.max.y - b.max.y).abs() <= 0.5
}

fn waiting_project(name: &str) -> (App, PathBuf) {
    let (mut app, dir) = with_hec_ras(name);
    let folder = dir.join("fast-unsteady-runs/hec-ras/M.p04-1");
    std::fs::create_dir_all(&folder).unwrap();
    let record = json!({
        "schema": "ras-commander-desktop-hec-ras-run/v1",
        "plan": "p04",
        "task": "compute",
        "hec_ras": "6.6",
        "started_ms": 1,
        "read_ms": 1,
        "status": "running",
        "error": "HEC-RAS has finished, but M.p04.hdf could not be kept yet. Press F5 to try again."
    });
    std::fs::write(folder.join("run.json"), record.to_string()).unwrap();
    let mut run: NativeRun = serde_json::from_value(record).unwrap();
    run.folder = folder;
    run.waits = true;
    Arc::make_mut(app.project.as_mut().unwrap()).hec_ras_runs = vec![run];
    app.below = Some(Tab::Runs);
    app.hold_maps = true;
    (app, dir)
}

#[test]
fn start_page_keeps_click_and_focus_during_notice() {
    let _window = one_window();
    let (prj, _) = small_project("start-during");
    let dir = prj.parent().unwrap().to_owned();
    let settings = Settings {
        last_project: Some(prj.clone()),
        ..Settings::default()
    };
    let mut h = harness(App::new(settings.clone()));
    allow_slow_clicks(&mut h);
    h.run_steps(4);

    // Keyboard focus on the start page survives a notice coming and going.
    h.get_by_label("Reopen M.prj").focus();
    h.step();
    let focused = |h: &Window| h.get_by_label("Reopen M.prj").accesskit_node().is_focused();
    assert!(focused(&h), "start button should have focus");
    h.state_mut()
        .report(Notice::General, "A late notice.".into());
    h.step();
    assert!(focused(&h), "notice appearing stole focus on start page");
    h.state_mut().notices.clear();
    h.step();
    assert!(focused(&h), "notice clearing stole focus on start page");

    // Click survives notices appearing between press and release.
    let before = h.get_by_label("Reopen M.prj").rect();
    let at = before.center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    for i in 1..=3 {
        h.state_mut()
            .report(Notice::General, format!("Notice {i} during press."));
    }
    h.step();
    let after = h.get_by_label("Reopen M.prj").rect();
    assert!(
        same_rect(before, after),
        "Reopen moved from {before:?} to {after:?}"
    );
    h.event(pointer(at, false));
    h.step();
    assert!(
        h.state().opening.is_some() || h.state().project.is_some(),
        "click was lost when notices appeared on start page"
    );
    wait(&mut h, "open", |a| a.opening.is_none());
    drop(h);

    // Click also survives notices disappearing between press and release.
    let mut app = App::new(settings);
    for i in 1..=3 {
        app.report(Notice::General, format!("Earlier notice {i}."));
    }
    let mut h = harness(app);
    allow_slow_clicks(&mut h);
    h.run_steps(4);
    let before = h.get_by_label("Reopen M.prj").rect();
    let at = before.center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    h.state_mut().notices.clear();
    h.step();
    let after = h.get_by_label("Reopen M.prj").rect();
    assert!(
        same_rect(before, after),
        "Reopen moved from {before:?} to {after:?} when notices cleared"
    );
    h.event(pointer(at, false));
    h.step();
    assert!(
        h.state().opening.is_some() || h.state().project.is_some(),
        "click was lost when notices cleared on start page"
    );
    wait(&mut h, "open", |a| a.opening.is_none());
    drop(h);
    remove(dir);
}

#[test]
fn start_page_keeps_button_when_notice_arrives_just_before_press() {
    let _window = one_window();
    let (prj, _) = small_project("start-before");
    let dir = prj.parent().unwrap().to_owned();
    let settings = Settings {
        last_project: Some(prj.clone()),
        ..Settings::default()
    };

    for appear in [true, false] {
        let mut app = App::new(settings.clone());
        if !appear {
            for i in 1..=3 {
                app.report(Notice::General, format!("Earlier notice {i}."));
            }
        }
        let mut h = harness(app);
        allow_slow_clicks(&mut h);
        h.run_steps(4);
        let before = h.get_by_label("Reopen M.prj").rect();
        // Press near the lower edge so even a few points of upward shift would miss.
        let at = egui::pos2(before.center().x, before.bottom() - 3.0);
        if appear {
            for i in 1..=3 {
                h.state_mut()
                    .report(Notice::General, format!("Notice {i} just before press."));
            }
        } else {
            h.state_mut().notices.clear();
        }
        h.step();
        let after = h.get_by_label("Reopen M.prj").rect();
        assert!(
            same_rect(before, after),
            "appear={appear}: Reopen moved from {before:?} to {after:?}"
        );
        h.event(egui::Event::PointerMoved(at));
        h.event(pointer(at, true));
        h.step();
        h.event(pointer(at, false));
        h.step();
        assert!(
            h.state().opening.is_some() || h.state().project.is_some(),
            "appear={appear}: click at previous position missed"
        );
        wait(&mut h, "open", |a| a.opening.is_none());
        drop(h);
    }
    remove(dir);
}

#[test]
fn agent_allow_during_recheck_does_not_move_or_run_unchecked() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("agent-recheck-during");
    app.hold_maps = true;
    let mut h = harness(app);
    allow_slow_clicks(&mut h);
    wait(&mut h, "assessment", checked);
    let plan = h.state().selected;
    let number = h.state().plan().unwrap().number.clone();
    let key = h.state().key().unwrap();
    h.state_mut().agent.ask = Some(super::agent::Ask {
        plan: number,
        solver: Solver::Faer,
        threads: 1,
        follow_ras: false,
        key: key.clone(),
    });
    h.run_steps(4);
    let before = h.get_by_label("Allow this run").rect();
    assert!(
        !h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled()
    );

    // Begin pressing while the button is on.
    let at = before.center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();

    // New valid files arrive for the plan and a held check begins before release.
    let new = dir.join("M.p02.new.hdf");
    std::fs::write(&new, prepared::hdf("02", "ok")).unwrap();
    let (_tx, rx) = std::sync::mpsc::channel::<Answers>();
    let new_key = Key {
        input: new.clone(),
        ..key
    };
    let ctx = h.ctx.clone();
    {
        let app = h.state_mut();
        let project = Arc::make_mut(app.project.as_mut().unwrap());
        let Input::Ready { path, .. } = &mut project.plans[plan].input else {
            panic!();
        };
        path.clone_from(&new);
        app.checks.insert(
            new_key.clone(),
            Look::start(&ctx, move |_| rx.recv().unwrap_or_default()),
        );
    }
    h.step();

    let during = h.get_by_label("Allow this run").rect();
    assert!(
        same_rect(before, during),
        "Allow this run moved from {before:?} to {during:?} while checking"
    );
    assert!(
        h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled(),
        "Allow this run must be off while checking"
    );
    h.get_by_label("Checking whether the engine can run it…");

    // Release must not start a run on unchecked files.
    h.event(pointer(at, false));
    h.step();
    assert!(
        !h.state().busy() && h.state().runs.is_empty(),
        "a run started while files were still being checked"
    );
    assert!(h.state().agent.ask.is_some());

    // Let the engine assess the valid replacement; finishing the check must not start a run by itself.
    {
        let app = h.state_mut();
        app.checks.remove(&new_key);
        app.check(new_key, &ctx);
    }
    wait(&mut h, "recheck done", |a| {
        let ask = a.agent.ask.as_ref().unwrap();
        matches!(a.answer(&ask.key, ask.solver), Some(Ok(ans)) if ans.supported)
    });
    assert!(
        !h.state().busy() && h.state().runs.is_empty(),
        "run started by itself after recheck finished"
    );
    let after = h.get_by_label("Allow this run").rect();
    assert!(
        same_rect(before, after),
        "Allow this run moved from {before:?} to {after:?} after checking"
    );
    assert!(
        !h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled()
    );

    // Pressing again starts exactly one written run.
    press(&mut h, "Allow this run");
    assert!(h.state().busy() || !h.state().runs.is_empty());
    wait(&mut h, "run end", |a| !a.busy());
    assert_eq!(
        h.state().runs.len(),
        1,
        "expected exactly one run, got {}",
        h.state().runs.len()
    );
    assert_eq!(
        h.state().runs[0].status,
        Status::Written,
        "expected written run, got {:?}: {:?}",
        h.state().runs[0].status,
        h.state().runs[0].message
    );
    drop(h);
    remove(dir);
}

#[test]
fn agent_allow_stays_in_place_when_recheck_starts_just_before_press() {
    let _window = one_window();
    for (size, pixels) in [([1360.0, 860.0], 1.0), ([900.0, 560.0], 2.0)] {
        let (mut app, dir) = with_hec_ras(&format!("agent-recheck-before-{pixels}"));
        app.hold_maps = true;
        let mut h = sized(app, size, pixels);
        allow_slow_clicks(&mut h);
        wait(&mut h, "assessment", checked);
        let plan = h.state().selected;
        let number = h.state().plan().unwrap().number.clone();
        let key = h.state().key().unwrap();
        h.state_mut().agent.ask = Some(super::agent::Ask {
            plan: number,
            solver: Solver::Faer,
            threads: 1,
            follow_ras: false,
            key: key.clone(),
        });
        h.run_steps(4);
        let before = h.get_by_label("Allow this run").rect();
        assert!(h.ctx.content_rect().contains_rect(before));
        if pixels == 2.0 {
            picture(&mut h, "press-agent-ready-900x560-200");
        }

        // Recheck begins just before the press on a valid replacement HDF.
        let new = dir.join("M.p02.new.hdf");
        std::fs::write(&new, prepared::hdf("02", "ok")).unwrap();
        let (_tx, rx) = std::sync::mpsc::channel::<Answers>();
        let new_key = Key {
            input: new.clone(),
            ..key
        };
        let ctx = h.ctx.clone();
        {
            let app = h.state_mut();
            let project = Arc::make_mut(app.project.as_mut().unwrap());
            let Input::Ready { path, .. } = &mut project.plans[plan].input else {
                panic!();
            };
            path.clone_from(&new);
            app.checks.insert(
                new_key.clone(),
                Look::start(&ctx, move |_| rx.recv().unwrap_or_default()),
            );
        }
        h.step();
        let during = h.get_by_label("Allow this run").rect();
        assert!(
            same_rect(before, during),
            "{size:?}@{pixels}: Allow this run moved from {before:?} to {during:?}"
        );
        assert!(
            h.get_by_label("Allow this run")
                .accesskit_node()
                .is_disabled()
        );
        h.get_by_label("Checking whether the engine can run it…");
        if pixels == 2.0 {
            picture(&mut h, "press-agent-checking-900x560-200");
        }

        // Clicking while disabled does nothing.
        let at = before.center();
        h.event(egui::Event::PointerMoved(at));
        h.event(pointer(at, true));
        h.step();
        h.event(pointer(at, false));
        h.step();
        assert!(!h.state().busy() && h.state().runs.is_empty());

        {
            let app = h.state_mut();
            app.checks.remove(&new_key);
            app.check(new_key, &ctx);
        }
        wait(&mut h, "recheck done", |a| {
            let ask = a.agent.ask.as_ref().unwrap();
            matches!(a.answer(&ask.key, ask.solver), Some(Ok(ans)) if ans.supported)
        });
        assert!(!h.state().busy() && h.state().runs.is_empty());
        let after = h.get_by_label("Allow this run").rect();
        assert!(same_rect(before, after));
        h.event(egui::Event::PointerMoved(at));
        h.event(pointer(at, true));
        h.step();
        h.event(pointer(at, false));
        h.step();
        assert!(h.state().busy() || !h.state().runs.is_empty());
        wait(&mut h, "run end", |a| !a.busy());
        assert_eq!(
            h.state().runs.len(),
            1,
            "{size:?}@{pixels}: expected 1 run, got {}",
            h.state().runs.len()
        );
        assert_eq!(
            h.state().runs[0].status,
            Status::Written,
            "{size:?}@{pixels}: expected written run, got {:?}: {:?}",
            h.state().runs[0].status,
            h.state().runs[0].message
        );
        drop(h);
        remove(dir);
    }
}

#[test]
fn agent_allow_skips_recheck_when_files_did_not_change() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("agent-unchanged");
    app.hold_maps = true;
    let fake = app.engine.as_ref().unwrap().exe.clone();
    let noting = dir.join(format!("noting-agent{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&fake, &noting).unwrap();
    app.engine = Some(Engine::new(noting.clone()));
    let looks_file = noting.with_file_name("looks.txt");
    let count_looks = || {
        std::fs::read_to_string(&looks_file)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("p02"))
            .count()
    };

    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let number = h.state().plan().unwrap().number.clone();
    let key = h.state().key().unwrap();
    h.state_mut().agent.ask = Some(super::agent::Ask {
        plan: number,
        solver: Solver::Faer,
        threads: 1,
        follow_ras: false,
        key,
    });
    h.run_steps(4);
    h.get_by_label("The engine can run this plan.");
    let before_looks = count_looks();
    assert!(before_looks > 0);

    // Refresh the project without changing p02's files: must not check p02 again.
    read_again(&mut h);
    wait(&mut h, "verification done", |a| {
        let ask = a.agent.ask.as_ref().unwrap();
        a.agent.ask_verify.is_none() && a.answer(&ask.key, ask.solver).is_some()
    });
    assert!(
        !h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled(),
        "button turned off although files did not change"
    );
    assert_eq!(
        count_looks(),
        before_looks,
        "engine was called again although p02's files did not change"
    );

    // Now replace p02's input in place (same path, different bytes): must recheck and refuse.
    does(&dir, "02", "refuse");
    read_again(&mut h);
    wait(&mut h, "recheck after in-place change", |a| {
        let ask = a.agent.ask.as_ref().unwrap();
        matches!(a.answer(&ask.key, ask.solver), Some(Ok(ans)) if !ans.supported)
    });
    assert!(count_looks() > before_looks);
    assert!(
        h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled()
    );
    drop(h);
    remove(dir);
}

#[test]
fn late_notice_during_press_does_not_move_leave_or_questions() {
    let _window = one_window();
    let (app, dir) = waiting_project("notice-during-leave");
    let mut h = harness(app);
    allow_slow_clicks(&mut h);
    h.run_steps(4);

    // 1. "Leave them there" in the Runs drawer.
    let before = h.get_by_label("Leave them there").rect();
    let at = before.center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    let late = "Snapshot: not saved — the snapshot folder is unavailable or in use.";
    h.state_mut().report(Notice::Project, late.into());
    h.step();
    let after = h.get_by_label("Leave them there").rect();
    assert!(
        same_rect(before, after),
        "Leave them there moved from {before:?} to {after:?}"
    );
    // The notice itself is visible (not hidden).
    h.get_by_label(late);
    h.event(pointer(at, false));
    h.step();
    assert!(
        h.state().make.settling.is_some(),
        "click on Leave them there was lost when notice appeared"
    );
    wait(&mut h, "settle", |a| {
        a.make.settling.is_none() && a.make.refresh.is_none()
    });
    h.state_mut().notices.clear();
    h.run_steps(2);

    // 2. Open modal questions and floating windows stay steady and never hide notices for good.
    // Agent approval modal.
    wait(&mut h, "assessment", checked);
    let key = h.state().key().unwrap();
    let number = h.state().plan().unwrap().number.clone();
    h.state_mut().agent.ask = Some(super::agent::Ask {
        plan: number,
        solver: Solver::Faer,
        threads: 1,
        follow_ras: false,
        key,
    });
    h.run_steps(4);
    let before = h.get_by_label("Decline").rect();
    let at = before.center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    h.state_mut()
        .report(Notice::General, "Notice during agent card.".into());
    h.step();
    assert!(same_rect(before, h.get_by_label("Decline").rect()));
    h.event(pointer(at, false));
    h.step();
    assert!(h.state().agent.ask.is_none(), "Decline click lost");
    // Notice is still there after the modal closes (not hidden for good).
    h.get_by_label("Notice during agent card.");
    h.state_mut().notices.clear();
    h.run_steps(2);

    // Close question modal (only stays open while work is in progress).
    let (_hold, rx) = std::sync::mpsc::channel();
    h.state_mut().make.refresh = Some(Job::Working(rx));
    h.state_mut().confirm_close = true;
    h.run_steps(3);
    let before = h.get_by_label("Keep running").rect();
    let at = before.center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    h.state_mut()
        .report(Notice::General, "Notice during close question.".into());
    h.step();
    assert!(same_rect(before, h.get_by_label("Keep running").rect()));
    h.event(pointer(at, false));
    h.step();
    assert!(!h.state().confirm_close, "Keep running click lost");
    h.state_mut().make.refresh = None;
    h.get_by_label("Notice during close question.");
    h.state_mut().notices.clear();
    h.run_steps(2);

    // Before-run question modal (plan 04 is not prepared -> opens before_question).
    let ctx = h.ctx.clone();
    h.state_mut().ask_runs(&[3], &[Solver::Faer], &ctx);
    wait(&mut h, "before question", |a| a.question().is_some());
    let before = h.get_by_label("Cancel").rect();
    let at = before.center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    h.state_mut()
        .report(Notice::General, "Notice during before question.".into());
    h.step();
    assert!(same_rect(before, h.get_by_label("Cancel").rect()));
    h.event(pointer(at, false));
    h.step();
    assert!(h.state().before.is_none(), "Cancel click lost");
    h.get_by_label("Notice during before question.");
    h.state_mut().notices.clear();
    h.run_steps(2);

    // Agent step modal.
    let ask = Command::parse("start_run", &json!({"step": "geometry", "plan": "p04"})).unwrap();
    h.state_mut().perform(ask, &ctx).unwrap();
    wait(&mut h, "step ready", |a| {
        a.agent
            .step
            .as_ref()
            .is_some_and(|(_, _, j)| j.ready().is_some())
    });
    let before = h.get_by_label("Decline").rect();
    let at = before.center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    h.state_mut()
        .report(Notice::General, "Notice during agent step.".into());
    h.step();
    assert!(same_rect(before, h.get_by_label("Decline").rect()));
    h.event(pointer(at, false));
    h.step();
    assert!(h.state().agent.step.is_none(), "step Decline click lost");
    h.get_by_label("Notice during agent step.");
    drop(h);
    remove(dir);
}

#[test]
fn late_notice_just_before_press_does_not_move_leave_or_cover_at_900x560() {
    let _window = one_window();
    for (size, pixels) in [
        ([1360.0, 860.0], 1.0),
        ([900.0, 560.0], 1.0),
        ([900.0, 560.0], 2.0),
    ] {
        let (app, dir) = waiting_project(&format!("notice-before-leave-{}-{}", size[0], pixels));
        let mut h = sized(app, size, pixels);
        allow_slow_clicks(&mut h);
        h.run_steps(5);
        let window = h.ctx.content_rect();
        let before = h.get_by_label("Leave them there").rect();
        assert!(
            window.contains_rect(before),
            "{before:?} outside {window:?}"
        );
        if size == [900.0, 560.0] && pixels == 2.0 {
            picture(&mut h, "press-leave-no-notice-900x560-200");
        }

        // Notice arrives just before the press.
        let late = "Snapshot: not saved — the snapshot folder is unavailable or in use.";
        h.state_mut().report(Notice::Project, late.into());
        h.step();
        h.run_steps(2);

        let after = h.get_by_label("Leave them there").rect();
        assert!(
            same_rect(before, after),
            "{size:?}@{pixels}: Leave them there moved from {before:?} to {after:?}"
        );
        let dismiss = h.get_by_label("Dismiss").rect();
        let notice = h.get_by_label(late).rect();
        assert!(window.contains_rect(after), "Leave cut off: {after:?}");
        assert!(
            window.contains_rect(dismiss),
            "Dismiss cut off: {dismiss:?}"
        );
        assert!(window.contains_rect(notice), "Notice cut off: {notice:?}");
        assert!(
            !after.intersects(notice) && !after.intersects(dismiss),
            "Notice overlaps Leave them there: {after:?} vs {notice:?}"
        );
        assert_eq!(
            h.ctx.layer_id_at(after.center()),
            Some(egui::LayerId::background()),
            "Leave them there is covered"
        );
        if size == [900.0, 560.0] && pixels == 2.0 {
            picture(&mut h, "press-leave-with-notice-900x560-200");
        }

        // Press at the position seen before the notice arrived.
        let at = before.center();
        h.event(egui::Event::PointerMoved(at));
        h.event(pointer(at, true));
        h.step();
        h.event(pointer(at, false));
        h.step();
        assert!(
            h.state().make.settling.is_some(),
            "{size:?}@{pixels}: click at previous position missed Leave them there"
        );
        wait(&mut h, "settle", |a| {
            a.make.settling.is_none() && a.make.refresh.is_none()
        });
        drop(h);
        remove(dir);
    }
}

fn map_with_waiting_run(name: &str) -> (App, PathBuf) {
    let (mut app, dir) = waiting_project(name);
    let prj = dir.join("M.prj");
    let run = super::runs_tests::earlier(
        &prj,
        "p02",
        "p02-faer",
        "written",
        super::runs_tests::input_of(&prj, "p02"),
    );
    let layers = ras_gui_core::layers::Layers {
        layers: vec![line_layer("Cross sections", &[[0.0, 0.0], [100.0, 50.0]])],
        ..ras_gui_core::layers::Layers::default()
    };
    let made = map::make(
        &run,
        Some(layers),
        ras_gui_core::mapper::Mapper::default(),
        wish("EPSG:2965", "ft"),
    )
    .unwrap();
    app.map.show(run, made).unwrap();
    let _ = app.map.set_streets(true);
    app.map_job = None;
    (app, dir)
}

#[test]
fn agent_allow_hold_across_changed_companion_does_not_start_run() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("agent-hold-changed-b02");
    app.hold_maps = true;
    let mut h = harness(app);
    allow_slow_clicks(&mut h);
    wait(&mut h, "assessment", checked);
    let number = h.state().plan().unwrap().number.clone();
    let key = h.state().key().unwrap();
    let old_looked_at = h
        .state()
        .answer(&key, Solver::Faer)
        .unwrap()
        .as_ref()
        .unwrap()
        .looked_at;
    h.state_mut().agent.ask = Some(super::agent::Ask {
        plan: number,
        solver: Solver::Faer,
        threads: 1,
        follow_ras: false,
        key,
    });
    h.run_steps(4);
    let at = h.get_by_label("Allow this run").rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();

    // Change the plan title byte T to U in M.b02 while preserving file size and timestamp.
    let b02 = dir.join("M.b02");
    let mtime = std::fs::metadata(&b02).unwrap().modified().unwrap();
    let text = std::fs::read_to_string(&b02).unwrap();
    let changed = text.replacen("\nT\n", "\nU\n", 1);
    assert_ne!(changed, text);
    assert_eq!(changed.len(), text.len());
    {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&b02)
            .unwrap();
        file.write_all(changed.as_bytes()).unwrap();
        file.set_modified(mtime).unwrap();
    }

    // Refresh and wait for the new assessment to finish while the pointer is still held down.
    read_again(&mut h);
    wait(&mut h, "new assessment after b02 edit", |a| {
        let Some(ask) = a.agent.ask.as_ref() else {
            return false;
        };
        a.agent.ask_verify.is_none()
            && matches!(
                a.answer(&ask.key, ask.solver),
                Some(Ok(ans)) if ans.supported && ans.looked_at != old_looked_at
            )
    });

    // Releasing the old press must not approve the new files.
    h.event(pointer(at, false));
    h.run_steps(3);
    assert!(
        !h.state().busy() && h.state().runs.is_empty(),
        "releasing a press started on old files approved changed files"
    );
    assert!(h.state().agent.ask.is_some());

    // Pressing again starts exactly one written run.
    press(&mut h, "Allow this run");
    wait(&mut h, "run end", |a| !a.busy());
    assert_eq!(h.state().runs.len(), 1);
    assert_eq!(h.state().runs[0].status, Status::Written);
    drop(h);
    remove(dir);
}

#[test]
fn agent_allow_drops_accesskit_click_aimed_at_disabled_button_on_both_cards() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("agent-a11y-disabled");
    app.hold_maps = true;
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let number = h.state().plan().unwrap().number.clone();
    let key = h.state().key().unwrap();
    let ready_answers = h
        .state()
        .checks
        .get(&key)
        .unwrap()
        .job
        .ready()
        .unwrap()
        .clone();

    // 1. Engine approval card: queue AccessKit Click while disabled, finish check before next frame.
    let (tx, rx) = std::sync::mpsc::channel::<Answers>();
    let ctx = h.ctx.clone();
    {
        let app = h.state_mut();
        app.checks.insert(
            key.clone(),
            Look::start(&ctx, move |_| rx.recv().unwrap_or_default()),
        );
        app.agent.ask = Some(super::agent::Ask {
            plan: number,
            solver: Solver::Faer,
            threads: 1,
            follow_ras: false,
            key: key.clone(),
        });
    }
    h.run_steps(3);
    let node = h.get_by_label("Allow this run");
    assert!(node.accesskit_node().is_disabled());
    let disabled_id = node_id(&node);
    tx.send(ready_answers).unwrap();
    // Wait briefly for the background Look thread to receive and settle into the channel.
    std::thread::sleep(Duration::from_millis(20));
    h.event(egui::Event::AccessKitActionRequest(
        egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: disabled_id,
            data: None,
        },
    ));
    h.run_steps(4);
    assert!(
        !h.state().busy() && h.state().runs.is_empty(),
        "AccessKit click aimed at disabled Allow this run started an engine run"
    );
    assert!(h.state().agent.ask.is_some());
    assert!(
        !h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled()
    );
    // A fresh AccessKit click on the now-enabled button works and produces one Written run.
    let enabled_id = node_id(&h.get_by_label("Allow this run"));
    h.event(egui::Event::AccessKitActionRequest(
        egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: enabled_id,
            data: None,
        },
    ));
    h.run_steps(3);
    wait(&mut h, "run end", |a| !a.busy());
    assert_eq!(h.state().runs.len(), 1);
    assert_eq!(h.state().runs[0].status, Status::Written);

    // 2. HEC-RAS step card: same rule for AccessKit click aimed at disabled Allow this run.
    let (tx, rx) = std::sync::mpsc::channel();
    let prj = dir.join("M.prj");
    let texts = ras_gui_core::native::Texts::of(&prj, &dir.join("M.p04"));
    h.state_mut().agent.step = Some(("p04".into(), super::steps::STEPS[0], Job::Working(rx)));
    h.run_steps(3);
    let node = h.get_by_label("Allow this run");
    assert!(node.accesskit_node().is_disabled());
    let disabled_step_id = node_id(&node);
    tx.send(texts).unwrap();
    h.event(egui::Event::AccessKitActionRequest(
        egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: disabled_step_id,
            data: None,
        },
    ));
    h.run_steps(4);
    assert!(
        h.state().agent.step.is_some() && h.state().make.work.is_none(),
        "AccessKit click aimed at disabled Allow this run started a HEC-RAS step"
    );
    drop(h);
    remove(dir);
}

#[test]
fn agent_allow_keeps_focus_on_unchanged_verify_and_blocks_disabled_touch_and_keys() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("agent-focus-touch-keys");
    app.hold_maps = true;
    let mut h = harness(app);
    allow_slow_clicks(&mut h);
    wait(&mut h, "assessment", checked);
    let number = h.state().plan().unwrap().number.clone();
    let key = h.state().key().unwrap();
    h.state_mut().agent.ask = Some(super::agent::Ask {
        plan: number,
        solver: Solver::Faer,
        threads: 1,
        follow_ras: false,
        key: key.clone(),
    });
    h.run_steps(4);
    let before = h.get_by_label("Allow this run").rect();
    h.get_by_label("Allow this run").focus();
    h.step();
    assert!(
        h.get_by_label("Allow this run")
            .accesskit_node()
            .is_focused()
    );

    // Refresh without changing files: button keeps place and keyboard focus after verification.
    read_again(&mut h);
    wait(&mut h, "verified unchanged", |a| {
        let ask = a.agent.ask.as_ref().unwrap();
        a.agent.ask_verify.is_none() && a.answer(&ask.key, ask.solver).is_some()
    });
    h.run_steps(2);
    let after = h.get_by_label("Allow this run").rect();
    assert!(same_rect(before, after));
    assert!(
        h.get_by_label("Allow this run")
            .accesskit_node()
            .is_focused(),
        "Allow this run lost keyboard focus when unchanged files were verified"
    );

    // Touch press started while disabled must not fire after check completes.
    let key = h.state().agent.ask.as_ref().unwrap().key.clone();
    let ready_answers = h
        .state()
        .checks
        .get(&key)
        .unwrap()
        .job
        .ready()
        .unwrap()
        .clone();
    let (tx, rx) = std::sync::mpsc::channel::<Answers>();
    let ctx = h.ctx.clone();
    h.state_mut().checks.insert(
        key.clone(),
        Look::start(&ctx, move |_| rx.recv().unwrap_or_default()),
    );
    h.run_steps(2);
    let at = h.get_by_label("Allow this run").rect().center();
    assert!(
        h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled()
    );
    h.event(egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase: egui::TouchPhase::Start,
        pos: at,
        force: None,
    });
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    tx.send(ready_answers).unwrap();
    wait(&mut h, "re-enabled", |a| {
        let ask = a.agent.ask.as_ref().unwrap();
        a.answer(&ask.key, ask.solver).is_some()
    });
    h.event(egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase: egui::TouchPhase::End,
        pos: at,
        force: None,
    });
    h.event(pointer(at, false));
    h.run_steps(2);
    assert!(
        !h.state().busy() && h.state().runs.is_empty(),
        "touch press started while disabled triggered run"
    );

    // Fresh Space press on focused enabled button starts exactly one written run.
    h.get_by_label("Allow this run").focus();
    h.step();
    h.event(egui::Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    wait(&mut h, "run end", |a| !a.busy());
    assert_eq!(h.state().runs.len(), 1);
    assert_eq!(h.state().runs[0].status, Status::Written);
    drop(h);
    remove(dir);
}

#[test]
fn unverified_answer_stays_private_while_hashing_and_after_decline() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("unverified-private");
    app.hold_maps = true;
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let number = h.state().plan().unwrap().number.clone();
    let key = h.state().key().unwrap();
    h.state_mut().agent.ask = Some(super::agent::Ask {
        plan: number,
        solver: Solver::Faer,
        threads: 1,
        follow_ras: false,
        key,
    });
    h.run_steps(4);
    assert!(
        !h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled()
    );

    // Replace p02 with a refused file and start verification while holding the hash job.
    does(&dir, "02", "refuse");
    let ctx = h.ctx.clone();
    let (_hold_tx, hold_rx) = std::sync::mpsc::channel::<bool>();
    {
        let app = h.state_mut();
        app.forget_keeping_agent(&ctx);
        app.agent.ask_verify.as_mut().unwrap().job = Job::Working(hold_rx);
    }
    h.step();

    // While verifying, the old answer must be private: Checking shown, Allow disabled.
    assert!(
        h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled(),
        "Allow this run must be disabled while files are being hashed again"
    );
    h.get_by_label("Checking whether the engine can run it…");

    // Decline and ask again: the new request must NOT reuse the unverified answer.
    press(&mut h, "Decline");
    h.run_steps(2);
    let ask = Command::parse("start_run", &json!({"plan": "p02"})).unwrap();
    let res = h.state_mut().perform(ask, &ctx);
    assert!(res.is_ok(), "new start_run should wait for check: {res:?}");
    h.step();
    assert!(
        h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled(),
        "Allow this run enabled from unverified cache after Decline and new start_run"
    );
    // Once the engine checks the replaced file, it refuses.
    wait(&mut h, "refused", |a| {
        let ask = a.agent.ask.as_ref().unwrap();
        matches!(a.answer(&ask.key, ask.solver), Some(Ok(ans)) if !ans.supported)
    });
    assert!(
        h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled()
    );

    // Changing engine bytes, version, solver, threads, or HEC-RAS release must never reuse the
    // pending cached answer.
    does(&dir, "02", "ok");
    let fake = h.state().engine.as_ref().unwrap().exe.clone();
    let copy_exe = dir.join(format!("noting-copy{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&fake, &copy_exe).unwrap();
    let looks_file = copy_exe.with_file_name("looks.txt");
    let count_looks = || {
        std::fs::read_to_string(&looks_file)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("p02"))
            .count()
    };
    {
        let app = h.state_mut();
        app.agent.clear_ask();
        app.engine = Some(Engine::new(copy_exe.clone()));
        app.about = None;
        app.forget_answers();
        app.check_selected(&ctx);
    }
    wait(&mut h, "re-assessed on copy_exe", checked);
    let key = h.state().key().unwrap();
    h.state_mut().agent.ask = Some(super::agent::Ask {
        plan: "p02".into(),
        solver: Solver::Faer,
        threads: 1,
        follow_ras: false,
        key,
    });
    h.run_steps(3);
    let looks_before = count_looks();
    assert!(looks_before > 0);
    // Append a trailing zero byte to the copy of the executable (same path, different file bytes).
    {
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&copy_exe)
            .unwrap();
        f.write_all(&[0u8]).unwrap();
    }
    read_again(&mut h);
    wait(&mut h, "rechecked after engine bytes changed", |a| {
        let ask = a.agent.ask.as_ref().unwrap();
        a.agent.ask_verify.is_none() && a.answer(&ask.key, ask.solver).is_some()
    });
    assert!(
        count_looks() > looks_before,
        "engine was not asked again after its executable bytes changed in place"
    );

    // Changing threads, solver, engine version or HEC-RAS release while verifying discards the cache.
    {
        let app = h.state_mut();
        let selected = app.selected;
        Arc::make_mut(app.project.as_mut().unwrap()).plans[selected].two_d = Some(true);
    }
    for kind in ["threads", "solver", "version", "release"] {
        let looks_now = count_looks();
        let (tx, rx) = std::sync::mpsc::channel::<bool>();
        {
            let app = h.state_mut();
            app.forget_keeping_agent(&ctx);
            app.agent.ask_verify.as_mut().unwrap().job = Job::Working(rx);
            match kind {
                "threads" => app.agent.ask.as_mut().unwrap().threads += 1,
                "solver" => app.agent.ask.as_mut().unwrap().solver = Solver::Amg,
                "version" => {
                    if let Some(Job::Ready(Ok(desc))) = app.about.as_mut() {
                        desc.version = "9.9.8".into();
                    }
                }
                "release" => {
                    app.agent.ask.as_mut().unwrap().key.version = Some(Version::V70);
                }
                _ => unreachable!(),
            }
        }
        tx.send(true).unwrap();
        wait(&mut h, &format!("rechecked after {kind}"), |a| {
            let ask = a.agent.ask.as_ref().unwrap();
            a.agent.ask_verify.is_none() && a.answer(&ask.key, ask.solver).is_some()
        });
        assert!(
            count_looks() > looks_now,
            "cached answer was reused although {kind} changed"
        );
        // Restore ask and version for next iteration.
        {
            let app = h.state_mut();
            if let Some(Job::Ready(Ok(desc))) = app.about.as_mut() {
                desc.version = "9.9.9".into();
            }
        }
        let key = h.state().key().unwrap();
        h.state_mut().agent.ask = Some(super::agent::Ask {
            plan: "p02".into(),
            solver: Solver::Faer,
            threads: 1,
            follow_ras: false,
            key,
        });
        wait(&mut h, "restored", |a| {
            let ask = a.agent.ask.as_ref().unwrap();
            a.answer(&ask.key, ask.solver).is_some()
        });
    }
    drop(h);
    remove(dir);
}

#[test]
fn tall_drawer_and_map_pointer_do_not_move_when_notices_arrive() {
    let _window = one_window();
    let (mut app, dir) = map_with_waiting_run("tall-drawer-map-press");
    app.settings.drawer_height = Some(480.0);
    let mut h = sized(app, [900.0, 560.0], 2.0);
    allow_slow_clicks(&mut h);
    h.run_steps(5);

    let leave_before = h.get_by_label("Leave them there").rect();
    let (map_before, _) = h.state().map.drawn_at().expect("map drawn");

    // 1. Five notices at tall drawer height 480 must not move Leave them there or the map.
    for i in 1..=5 {
        h.state_mut().report(
            Notice::Project,
            format!("Notice {i}: snapshot folder is busy."),
        );
    }
    h.run_steps(4);
    let leave_after = h.get_by_label("Leave them there").rect();
    let (map_after, _) = h.state().map.drawn_at().expect("map drawn");
    assert!(
        same_rect(leave_before, leave_after),
        "Leave them there moved from {leave_before:?} to {leave_after:?} with tall drawer"
    );
    assert_eq!(
        map_after, map_before,
        "map moved or resized from {map_before:?} to {map_after:?} when notices arrived"
    );
    // Notices float over the top edge of the map, at most 3 rows high.
    let newest = h.get_by_label("Notice 5: snapshot folder is busy.").rect();
    assert!(
        newest.top() >= map_before.top() && newest.top() <= map_before.top() + 20.0,
        "notice not floating at top of map: {newest:?} vs {map_before:?}"
    );
    assert!(
        h.query_by_label("2 more").is_none(),
        "floating map notices should scroll inside instead of using a '2 more' menu"
    );

    // 2. Press on map center, add a notice, draw twice, release: ground point must not move.
    h.state_mut().notices.clear();
    h.run_steps(4);
    let (map_clean, _) = h.state().map.drawn_at().unwrap();
    assert_eq!(map_clean, map_before);
    let center = map_clean.center();
    let ground_before = h.state().map.ground_at(center).expect("ground before");
    h.event(egui::Event::PointerMoved(center));
    h.event(pointer(center, true));
    h.step();
    h.state_mut()
        .report(Notice::Project, "Late notice during map press.".into());
    h.step();
    h.step();
    let (map_during, _) = h.state().map.drawn_at().unwrap();
    let ground_during = h.state().map.ground_at(center).expect("ground during");
    assert_eq!(map_during, map_clean, "map rect changed during press");
    assert!(
        (ground_during[0] - ground_before[0]).abs() < 1e-6
            && (ground_during[1] - ground_before[1]).abs() < 1e-6,
        "ground under pointer moved from {ground_before:?} to {ground_during:?}"
    );
    h.event(pointer(center, false));
    h.step();

    // 3. When the map is hidden (enlarged drawer), notices fall back below and remain dismissible.
    h.state_mut().enlarged = true;
    h.run_steps(3);
    h.get_by_label("Late notice during map press.");
    press(&mut h, "Dismiss");
    h.run_steps(2);
    assert!(h.state().notices.is_empty());
    drop(h);
    remove(dir);
}

#[test]
fn map_floating_notices_pictures_light_and_dark() {
    let _window = one_window();
    for (size, pixels, size_tag) in [
        ([900.0, 560.0], 2.0, "900x560-200"),
        ([1280.0, 720.0], 1.0, "1280x720"),
    ] {
        for (dark, theme_tag) in [(false, "light"), (true, "dark")] {
            let (mut app, dir) = map_with_waiting_run(&format!("pic-{size_tag}-{theme_tag}"));
            app.settings.dark = dark;
            let mut h = sized(app, size, pixels);
            h.run_steps(5);
            let (map_0, _) = h.state().map.drawn_at().expect("map drawn");

            // One notice.
            h.state_mut().report(
                Notice::Project,
                "Snapshot: not saved — the snapshot folder is unavailable or in use.".into(),
            );
            wait(&mut h, "map drawn for 1 notice", |a| {
                !a.map.drawing() && !a.map.busy()
            });
            h.run_steps(4);
            let (map_1, _) = h.state().map.drawn_at().unwrap();
            assert_eq!(
                map_1, map_0,
                "{size_tag}-{theme_tag}: map moved on 1 notice"
            );
            picture(&mut h, &format!("map-1-notice-{size_tag}-{theme_tag}"));

            // With one notice at 900x560@200%, the north arrow ("N") must lie below the notice bar.
            let dismiss_1 = h.get_by_label("Dismiss").rect();
            let texts = look::tests::texts(&h.output().shapes);
            let north = texts
                .iter()
                .find(|(t, _)| t.galley.text() == "N" && map_1.contains(t.pos))
                .map(|(t, _)| t.pos)
                .expect("north arrow N not painted on map");
            assert!(
                north.y > dismiss_1.bottom(),
                "{size_tag}-{theme_tag}: north arrow at {north:?} covered by notice ending at {}",
                dismiss_1.bottom()
            );

            // Four notices (at most 3 rows high, scrollable inside, all 3 visible rows unclipped).
            for i in 2..=4 {
                h.state_mut().report(
                    Notice::Settings,
                    format!("Notice {i}: another warning while looking at the map."),
                );
            }
            wait(&mut h, "map drawn for 4 notices", |a| {
                !a.map.drawing() && !a.map.busy()
            });
            h.run_steps(4);
            let (map_4, _) = h.state().map.drawn_at().unwrap();
            assert_eq!(
                map_4, map_0,
                "{size_tag}-{theme_tag}: map moved on 4 notices"
            );
            let visible_rows: Vec<_> = h.get_all_by_label("Dismiss").map(|n| n.rect()).collect();
            assert!(
                visible_rows.len() >= 3
                    && visible_rows[2].bottom() - map_4.top() <= 96.0
                    && visible_rows[2].height() >= 20.0,
                "{size_tag}-{theme_tag}: 3rd row clipped or wrong height: {visible_rows:?} vs {map_4:?}"
            );
            picture(&mut h, &format!("map-4-notices-{size_tag}-{theme_tag}"));
            drop(h);
            remove(dir);
        }
    }
}

#[test]
fn validate_missing_permission_binds_answer_and_survives_late_notice() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("validate-missing-press");
    let plan = dir.join("M.p02");
    let text = std::fs::read_to_string(&plan).unwrap();
    std::fs::write(
        &plan,
        format!("{text}Then=breach, compare\nFake=whole\nFake=slow\n"),
    )
    .unwrap();
    std::fs::remove_file(dir.join("M.p02.tmp.hdf")).unwrap();
    app.hold_maps = true;
    open(&mut app, &dir.join("M.prj"));
    let mut h = sized(app, [1280.0, 720.0], 1.0);
    allow_slow_clicks(&mut h);
    press(&mut h, "Validate");
    let start = std::time::Instant::now();
    while !h
        .query_by_label("Run and compare")
        .is_some_and(|n| !n.accesskit_node().is_disabled())
    {
        assert!(start.elapsed() < Duration::from_secs(20), "validate scan");
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }

    // Start a batch that prepares p02 first and then asks permission inline ("Allow and run" / "Leave it out").
    press(&mut h, "Run and compare");
    wait(&mut h, "start question", |a| {
        a.before.is_some() && a.question().is_some()
    });
    press(&mut h, "Start runs");
    wait(&mut h, "permission shown", |a| {
        a.batch.as_ref().is_some_and(|b| b.asks("p02"))
    });
    h.run_steps(3);

    // 1. Late notice during press on "Leave it out" must not move it or lose the click, and a
    //    press held across a changed assessment must not approve the new answer.
    let allow_before = h.get_by_label("Allow and run").rect();
    let leave_before = h.get_by_label("Leave it out").rect();
    let at = allow_before.center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    // Simulate a different assessment arriving while holding Allow and run.
    if let Some(b) = h.state_mut().batch.as_mut()
        && let Some(Ok(a)) = b.permission_mut()
    {
        a.looked_at = Some(a.looked_at.unwrap_or(0).wrapping_add(1));
    }
    h.step();
    h.event(pointer(at, false));
    h.run_steps(3);
    assert!(
        h.state().batch.as_ref().is_some_and(|b| b.asks("p02")),
        "releasing a press started on an older assessment approved a different Validate permission"
    );

    // 2. Late notice appearing while pressing "Leave it out" must neither move nor drop the click.
    let at = leave_before.center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    h.state_mut()
        .report(Notice::Project, "Late notice in Validate.".into());
    h.step();
    let leave_after = h.get_by_label("Leave it out").rect();
    assert!(
        same_rect(leave_before, leave_after),
        "Leave it out moved from {leave_before:?} to {leave_after:?}"
    );
    h.event(pointer(at, false));
    h.run_steps(3);
    assert!(
        h.state().batch.is_none(),
        "Leave it out click was lost when a notice arrived in Validate"
    );
    drop(h);
    remove(dir);
}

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
    let ready_answer = h.state().answer(&key, Solver::Faer).unwrap().clone();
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

    // New files arrive for the plan and a held check begins before release.
    let new = dir.join("M.p02.new.hdf");
    std::fs::write(&new, "ok").unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<Answers>();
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

    // Finishing the check must not start a run by itself; the person presses again.
    tx.send(vec![(Solver::Faer, ready_answer)]).unwrap();
    wait(&mut h, "recheck done", |a| {
        let ask = a.agent.ask.as_ref().unwrap();
        a.answer(&ask.key, ask.solver).is_some()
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

    // Pressing again starts the run.
    press(&mut h, "Allow this run");
    assert!(h.state().busy() || !h.state().runs.is_empty());
    wait(&mut h, "run end", |a| !a.busy());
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
        let ready_answer = h.state().answer(&key, Solver::Faer).unwrap().clone();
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

        // Recheck begins just before the press.
        let new = dir.join("M.p02.new.hdf");
        std::fs::write(&new, "ok").unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<Answers>();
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
                new_key,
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

        tx.send(vec![(Solver::Faer, ready_answer)]).unwrap();
        wait(&mut h, "recheck done", |a| {
            let ask = a.agent.ask.as_ref().unwrap();
            a.answer(&ask.key, ask.solver).is_some()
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
    h.run_steps(10);
    std::thread::sleep(Duration::from_millis(200));
    h.run_steps(6);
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
    wait(&mut h, "settle", |a| a.make.settling.is_none());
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
        wait(&mut h, "settle", |a| a.make.settling.is_none());
        drop(h);
        remove(dir);
    }
}

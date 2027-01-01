//! A press on a button must not be lost when a notice appears or disappears, or while a plan is
//! checked again.

use super::small_window_tests::{sized, wheel};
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

fn a11y_click(target_node: egui::accesskit::NodeId) -> egui::Event {
    egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node,
        data: None,
    })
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

fn edit_b02_same_size_and_mtime(dir: &Path) {
    let b02 = dir.join("M.b02");
    let mtime = std::fs::metadata(&b02).unwrap().modified().unwrap();
    let text = std::fs::read_to_string(&b02).unwrap();
    let changed = text.replacen("\nT\n", "\nU\n", 1);
    assert_ne!(changed, text);
    assert_eq!(changed.len(), text.len());
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&b02)
        .unwrap();
    file.write_all(changed.as_bytes()).unwrap();
    file.set_modified(mtime).unwrap();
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
    let mut cells = ras_gui_core::layers::Shapes::default();
    for i in 0..4u32 {
        let (x, y) = (f64::from(i % 2) * 50.0, f64::from(i / 2) * 25.0);
        cells.push([[[x, y], [x + 50.0, y], [x + 50.0, y + 25.0], [x, y + 25.0]]]);
    }
    let depths =
        ras_gui_core::layers::Column::Number(vec![Some(1.0), Some(3.0), Some(5.0), Some(7.0)]);
    let mesh = ras_gui_core::layers::Layer {
        name: "Cell Faces".into(),
        kind: ras_gui_core::layers::LayerKind::Cells,
        columns: vec![("max_depth".into(), depths)],
        shapes: cells,
    };
    let layers = ras_gui_core::layers::Layers {
        layers: vec![
            line_layer("Cross sections", &[[0.0, 0.0], [100.0, 50.0]]),
            mesh,
        ],
        results: true,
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

fn north_arrow_pos(h: &Window, map: egui::Rect) -> egui::Pos2 {
    let texts = look::tests::texts(&h.output().shapes);
    texts
        .iter()
        .find(|(t, _)| t.galley.text() == "N" && map.contains(t.pos))
        .map(|(t, _)| t.pos)
        .expect("north arrow N not painted on map")
}

fn open_validate_compare(name: &str) -> (Window, PathBuf) {
    let (mut app, dir) = with_hec_ras(name);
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
    press(&mut h, "Run and compare");
    wait(&mut h, "start question", |a| {
        a.before.is_some() && a.question().is_some()
    });
    h.run_steps(2);
    (h, dir)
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
fn agent_allow_unchanged_read_again_during_mouse_and_enter() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("agent-unchanged-mouse-enter");
    app.hold_maps = true;
    let mut h = sized(app, [900.0, 560.0], 2.0);
    allow_slow_clicks(&mut h);
    wait(&mut h, "assessment", checked);
    let number = h.state().plan().unwrap().number.clone();
    let key = h.state().key().unwrap();

    // 1. Mouse press held while unchanged files are read again: button stays on, in place, and
    //    shows "Checking the files again", then release starts exactly one Written run.
    h.state_mut().agent.ask = Some(super::agent::Ask {
        plan: number.clone(),
        solver: Solver::Faer,
        threads: 1,
        follow_ras: false,
        key,
        shown: None,
    });
    h.run_steps(4);
    let before = h.get_by_label("Allow this run").rect();
    assert!(
        !h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled()
    );
    let at = before.center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();

    // Refresh without changing files and hold the new check so rechecking is observed mid-press.
    read_again(&mut h);
    let (_hold_tx, hold_rx) = std::sync::mpsc::channel::<Answers>();
    let ask_key = h.state().agent.ask.as_ref().unwrap().key.clone();
    h.state_mut().checks.get_mut(&ask_key).unwrap().job = Job::Working(hold_rx);
    h.step();

    let during = h.get_by_label("Allow this run").rect();
    assert!(
        same_rect(before, during),
        "Allow this run moved from {before:?} to {during:?} while checking again"
    );
    assert!(
        !h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled(),
        "Allow this run turned off while rechecking unchanged files"
    );
    h.get_by_label("Checking the files again");
    picture(&mut h, "press-agent-rechecking-900x560-200");

    // Releasing approves the kept answer and runs cleanly on the unchanged files.
    h.event(pointer(at, false));
    h.step();
    assert!(h.state().busy() || !h.state().runs.is_empty());
    wait(&mut h, "mouse run end", |a| !a.busy());
    assert_eq!(h.state().runs.len(), 1);
    assert_eq!(
        h.state().runs[0].status,
        Status::Written,
        "got {:?}: {:?}",
        h.state().runs[0].status,
        h.state().runs[0].message
    );

    // 2. Same with Enter: focus survives unchanged refresh while rechecking and after it finishes.
    read_again(&mut h);
    wait(&mut h, "re-assessed", checked);
    let key = h.state().key().unwrap();
    h.state_mut().agent.ask = Some(super::agent::Ask {
        plan: number,
        solver: Solver::Faer,
        threads: 1,
        follow_ras: false,
        key,
        shown: None,
    });
    h.run_steps(4);
    h.get_by_label("Allow this run").focus();
    h.step();
    assert!(
        h.get_by_label("Allow this run")
            .accesskit_node()
            .is_focused()
    );

    read_again(&mut h);
    let (_hold_tx2, hold_rx2) = std::sync::mpsc::channel::<Answers>();
    let ask_key = h.state().agent.ask.as_ref().unwrap().key.clone();
    h.state_mut().checks.get_mut(&ask_key).unwrap().job = Job::Working(hold_rx2);
    h.step();
    h.get_by_label("Checking the files again");
    assert!(
        h.get_by_label("Allow this run")
            .accesskit_node()
            .is_focused(),
        "Allow this run lost keyboard focus during recheck"
    );
    h.event(egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    wait(&mut h, "enter run end", |a| !a.busy());
    assert_eq!(h.state().runs.len(), 2);
    assert_eq!(
        h.state().runs[0].status,
        Status::Written,
        "got {:?}: {:?}",
        h.state().runs[0].status,
        h.state().runs[0].message
    );

    // 3. Before first answer, on not_now, on refused, or after Decline: button is off.
    read_again(&mut h);
    wait(&mut h, "ready again", checked);
    let key = h.state().key().unwrap();
    let (_tx3, rx3) = std::sync::mpsc::channel::<Answers>();
    {
        let app = h.state_mut();
        app.checks.get_mut(&key).unwrap().job = Job::Working(rx3);
        app.agent.ask = Some(super::agent::Ask {
            plan: "p02".into(),
            solver: Solver::Faer,
            threads: 1,
            follow_ras: false,
            key: key.clone(),
            shown: None,
        });
    }
    h.run_steps(2);
    assert!(
        h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled(),
        "Allow this run must be off before the first answer"
    );
    drop(h);
    remove(dir);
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
        shown: None,
    });
    h.run_steps(4);
    let at = h.get_by_label("Allow this run").rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();

    // Change M.b02 preserving size and mtime, refresh, and let the new answer arrive before release.
    edit_b02_same_size_and_mtime(&dir);
    read_again(&mut h);
    wait(&mut h, "new assessment after b02 edit", |a| {
        let Some(ask) = a.agent.ask.as_ref() else {
            return false;
        };
        matches!(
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

    // A fresh press approves the new files and starts one Written run.
    press(&mut h, "Allow this run");
    wait(&mut h, "run end", |a| !a.busy());
    assert_eq!(h.state().runs.len(), 1);
    assert_eq!(h.state().runs[0].status, Status::Written);
    drop(h);
    remove(dir);
}

#[test]
fn agent_allow_on_kept_answer_after_file_change_refuses_to_start() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("agent-kept-changed");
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
        key,
        shown: None,
    });
    h.run_steps(4);
    assert!(h.state().agent.ask.as_ref().unwrap().shown.is_some());

    // Change M.b02 in place, start a refresh, and hold the recheck so the card shows the kept answer.
    edit_b02_same_size_and_mtime(&dir);
    read_again(&mut h);
    let (_hold_tx, hold_rx) = std::sync::mpsc::channel::<Answers>();
    let ask_key = h.state().agent.ask.as_ref().unwrap().key.clone();
    h.state_mut().checks.get_mut(&ask_key).unwrap().job = Job::Working(hold_rx);
    h.step();
    h.get_by_label("Checking the files again");

    // Pressing Allow this run on the kept answer refuses to start and states the reason.
    press(&mut h, "Allow this run");
    wait(&mut h, "refused start", |a| !a.busy() && !a.runs.is_empty());
    assert_eq!(h.state().runs.len(), 1);
    assert_eq!(h.state().runs[0].status, Status::Failed);
    assert!(h.state().runs[0].output.is_none());
    let reason = h.state().runs[0].message.as_deref().unwrap_or("");
    assert!(
        reason.contains("The plan's files changed after the engine looked at them"),
        "expected fingerprint mismatch reason, got: {reason:?}"
    );
    drop(h);
    remove(dir);
}

#[test]
fn agent_allow_blocks_when_follow_ras_is_lost_during_recheck() {
    let _window = one_window();
    for held in [true, false] {
        let (mut app, dir) = with_hec_ras(&format!("follow-lost-{held}"));
        std::fs::write(
            dir.join("M.g01"),
            "Geom Title=Before\nStorage Area Is2D=-1\n",
        )
        .unwrap();
        app.hold_maps = true;
        open(&mut app, &dir.join("M.prj"));
        let mut h = harness(app);
        allow_slow_clicks(&mut h);
        wait(&mut h, "assessment", checked);
        let plan = h.state().plan().unwrap();
        assert!(h.state().can_follow(plan), "fixture must allow Follow");
        let number = plan.number.clone();
        let key = h.state().key().unwrap();
        h.state_mut().agent.ask = Some(super::agent::Ask {
            plan: number,
            solver: Solver::Faer,
            threads: 1,
            follow_ras: true,
            key,
            shown: None,
        });
        h.run_steps(4);
        assert!(h.state().agent.ask.as_ref().unwrap().shown.is_some());
        let at = h.get_by_label("Allow this run").rect().center();
        if held {
            h.event(egui::Event::PointerMoved(at));
            h.event(pointer(at, true));
            h.step();
        }

        if !held {
            // No engine description or no plan is no loss of Follow, and the card says which.
            let off = |h: &Harness<'static, App>, why: &str| {
                h.get_by_label(why);
                assert!(h.query_by_label_contains("can no longer follow").is_none());
                let allow = h.get_by_label("Allow this run");
                assert!(allow.accesskit_node().is_disabled(), "{why}");
            };
            let (_hold, later) = std::sync::mpsc::channel();
            let about = h.state_mut().about.replace(Job::Working(later));
            h.step();
            let why = "The engine has not said whether it can follow HEC-RAS exactly.";
            off(&h, why);
            h.state_mut().about = about;
            let ask = h.state_mut().agent.ask.as_mut().unwrap();
            let plan = std::mem::replace(&mut ask.plan, "p99".into());
            h.step();
            off(&h, "The plan is not in the project any more.");
            h.state_mut().agent.ask.as_mut().unwrap().plan = plan;
            h.run_steps(2);
            let allow = h.get_by_label("Allow this run");
            assert!(!allow.accesskit_node().is_disabled());
        }

        // Remove the 2D declaration, refresh, and hold the new assessment.
        std::fs::write(dir.join("M.g01"), "Geom Title=Before\n").unwrap();
        read_again(&mut h);
        let (_hold_tx, hold_rx) = std::sync::mpsc::channel::<Answers>();
        let ask_key = h.state().agent.ask.as_ref().unwrap().key.clone();
        h.state_mut().checks.get_mut(&ask_key).unwrap().job = Job::Working(hold_rx);
        h.step();

        h.get_by_label("This plan can no longer follow HEC-RAS exactly. Ask for the run again.");
        assert!(
            h.get_by_label("Allow this run")
                .accesskit_node()
                .is_disabled(),
            "held={held}: Allow this run stayed on after Follow became impossible"
        );
        assert!(
            h.state().agent.ask.as_ref().unwrap().shown.is_none(),
            "held={held}: kept answer was not cleared when Follow became impossible"
        );
        if held {
            h.event(pointer(at, false));
            h.run_steps(3);
        } else {
            h.event(egui::Event::PointerMoved(at));
            h.event(pointer(at, true));
            h.step();
            h.event(pointer(at, false));
            h.run_steps(3);
        }
        assert!(
            !h.state().busy() && h.state().runs.is_empty(),
            "held={held}: a run started without Follow after 2D was removed"
        );
        drop(h);
        remove(dir);
    }
}

#[test]
fn step_card_binds_hec_ras_release() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("step-release-bind");
    app.hold_maps = true;
    if let Some(Job::Ready(t)) = &mut app.make.tools {
        t.releases = ["6.6", "7.0.2"]
            .into_iter()
            .map(|name| ras_gui_core::native::Release {
                name: name.into(),
                exe: PathBuf::new(),
            })
            .collect();
    }
    let prj = dir.join("M.prj");
    let texts = ras_gui_core::native::Texts::of(&prj, &dir.join("M.p04"));
    app.agent.step = Some(("p04".into(), super::steps::STEPS[0], Job::Ready(texts)));
    let mut h = harness(app);
    allow_slow_clicks(&mut h);
    h.run_steps(4);
    h.get_by_label("Geometry preprocessor · HEC-RAS 6.6");
    let at = h.get_by_label("Allow this run").rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    // Change the plan so the runner switches to HEC-RAS 7.0.2 while Allow this run is held.
    Arc::make_mut(h.state_mut().project.as_mut().unwrap()).plans[3].not_as_66 = Some("7.0.2 only");
    h.step();
    h.get_by_label("Geometry preprocessor · HEC-RAS 7.0.2");
    h.event(pointer(at, false));
    h.run_steps(3);
    assert!(
        h.state().agent.step.is_some() && h.state().make.work.is_none(),
        "releasing a press started on HEC-RAS 6.6 started a HEC-RAS 7.0.2 step"
    );
    drop(h);
    remove(dir);
}

#[test]
fn disabled_accesskit_click_dropped_on_all_four_approval_buttons() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("a11y-disabled-all-four");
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

    // 1. Engine run card ("Allow this run").
    let (tx, rx) = std::sync::mpsc::channel::<Answers>();
    {
        let app = h.state_mut();
        app.checks.get_mut(&key).unwrap().job = Job::Working(rx);
        app.agent.ask = Some(super::agent::Ask {
            plan: number,
            solver: Solver::Faer,
            threads: 1,
            follow_ras: false,
            key: key.clone(),
            shown: None,
        });
    }
    h.run_steps(3);
    let node = h.get_by_label("Allow this run");
    assert!(node.accesskit_node().is_disabled());
    let disabled_id = node_id(&node);
    tx.send(ready_answers).unwrap();
    h.event(a11y_click(disabled_id));
    h.run_steps(3);
    assert!(
        !h.state().busy() && h.state().runs.is_empty() && h.state().agent.ask.is_some(),
        "AccessKit click aimed at disabled Allow this run started an engine run"
    );
    h.state_mut().agent.ask = None;
    h.step();

    // 2. Agent step card ("Allow this run").
    let (tx, rx) = std::sync::mpsc::channel();
    let prj = dir.join("M.prj");
    let texts = ras_gui_core::native::Texts::of(&prj, &dir.join("M.p04"));
    h.state_mut().agent.step = Some(("p04".into(), super::steps::STEPS[0], Job::Working(rx)));
    h.run_steps(3);
    let node = h.get_by_label("Allow this run");
    assert!(node.accesskit_node().is_disabled());
    let disabled_id = node_id(&node);
    tx.send(texts.clone()).unwrap();
    h.event(a11y_click(disabled_id));
    h.run_steps(4);
    assert!(
        h.state().agent.step.is_some() && h.state().make.work.is_none(),
        "AccessKit click aimed at disabled Allow this run started a HEC-RAS step"
    );
    h.state_mut().agent.step = None;
    h.step();

    // 3. Single-step modal ("Start job" in before.rs).
    let ctx = h.ctx.clone();
    let (_hold_tx, hold_rx) = std::sync::mpsc::channel();
    {
        let app = h.state_mut();
        Arc::make_mut(app.project.as_mut().unwrap()).plans[3].two_d = Some(true);
        app.make.refresh = Some(Job::Working(hold_rx));
        let p4 = app.project.as_ref().unwrap().plans[3].clone();
        app.ask_step(&[&p4], ras_gui_core::native::Task::Geometry, false, &ctx);
    }
    wait(&mut h, "start job ready to read", |a| a.before.is_some());
    h.run_steps(4);
    let node = h.get_by_label("Start job");
    assert!(
        node.accesskit_node().is_disabled(),
        "Start job should be disabled while project is being read"
    );
    let disabled_id = node_id(&node);
    h.state_mut().make.refresh = None;
    drop(_hold_tx);
    h.event(a11y_click(disabled_id));
    h.run_steps(4);
    assert!(
        h.state().before.is_some() && h.state().make.work.is_none(),
        "AccessKit click aimed at disabled Start job started a step"
    );
    h.state_mut().before = None;
    drop(h);
    remove(dir);

    // 4. Run-and-compare modal ("Start runs" in before.rs).
    let (mut h, dir) = open_validate_compare("a11y-disabled-start-runs");
    let (_hold_tx, hold_rx) = std::sync::mpsc::channel();
    h.state_mut().make.refresh = Some(Job::Working(hold_rx));
    h.run_steps(3);
    let node = h.get_by_label("Start runs");
    assert!(
        node.accesskit_node().is_disabled(),
        "Start runs should be disabled while project is being read"
    );
    let disabled_id = node_id(&node);
    h.state_mut().make.refresh = None;
    h.event(a11y_click(disabled_id));
    h.run_steps(4);
    assert!(
        h.state().question().is_some() && h.state().batch.is_none(),
        "AccessKit click aimed at disabled Start runs started the batch"
    );
    drop(h);
    remove(dir);
}

#[test]
fn project_state_hides_kept_answer_and_checking_ends() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("project-state-private");
    app.hold_maps = true;
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);

    // Tick an unselected plan, let its look run, and ask to run the selected plan via start_run.
    let unselected = h
        .state()
        .project
        .as_ref()
        .unwrap()
        .plans
        .iter()
        .find(|p| p.number != h.state().plan().unwrap().number)
        .unwrap()
        .number
        .clone();
    h.state_mut().ticked.insert(unselected);
    h.run_steps(4);
    let ctx = h.ctx.clone();
    let ask = Command::parse("start_run", &json!({"plan": "p02"})).unwrap();
    h.state_mut().perform(ask, &ctx).unwrap();
    h.run_steps(4);
    assert!(h.state().agent.ask.as_ref().unwrap().shown.is_some());

    // Refresh unchanged files and hold the recheck job.
    read_again(&mut h);
    let (_hold_tx, hold_rx) = std::sync::mpsc::channel::<Answers>();
    let ask_key = h.state().agent.ask.as_ref().unwrap().key.clone();
    h.state_mut().checks.get_mut(&ask_key).unwrap().job = Job::Working(hold_rx);
    h.step();
    h.get_by_label("Checking the files again");

    // While rechecking, project_state must report checking=true and must NOT expose the kept answer.
    let state = h
        .state_mut()
        .perform(Command::ProjectState, &ctx)
        .unwrap()
        .value;
    assert_eq!(state["checking"], true, "state={state}");
    assert!(
        state["solvers"].as_array().unwrap().is_empty(),
        "project_state leaked the kept answer while rechecking: {state}"
    );

    // Let the real check run to completion: project_state["checking"] must return to false.
    {
        let app = h.state_mut();
        app.checks.remove(&ask_key);
        app.check(ask_key.clone(), &ctx);
    }
    wait(&mut h, "recheck complete", |a| {
        a.answer(&ask_key, Solver::Faer).is_some()
    });
    let state = h
        .state_mut()
        .perform(Command::ProjectState, &ctx)
        .unwrap()
        .value;
    assert_eq!(state["checking"], false, "checking never ended: {state}");
    assert!(
        !state["solvers"].as_array().unwrap().is_empty(),
        "solvers missing after check finished: {state}"
    );

    // Decline clears the kept answer; a new start_run while checking has the button off.
    press(&mut h, "Decline");
    h.run_steps(2);
    assert!(h.state().agent.ask.is_none());
    let (_tx2, rx2) = std::sync::mpsc::channel::<Answers>();
    h.state_mut().checks.get_mut(&ask_key).unwrap().job = Job::Working(rx2);
    let ask = Command::parse("start_run", &json!({"plan": "p02"})).unwrap();
    h.state_mut().perform(ask, &ctx).unwrap();
    h.run_steps(2);
    assert!(
        h.get_by_label("Allow this run")
            .accesskit_node()
            .is_disabled(),
        "Allow this run reused an earlier kept answer after Decline"
    );
    drop(h);
    remove(dir);
}

#[test]
fn mesh_choice_change_during_press_cancels_start_job_and_start_runs() {
    let _window = one_window();
    // 1. Start job (single-step modal in before.rs).
    let (mut app, dir) = with_hec_ras("mesh-change-start-job");
    app.hold_maps = true;
    Arc::make_mut(app.project.as_mut().unwrap()).plans[3].two_d = Some(true);
    let mut h = harness(app);
    allow_slow_clicks(&mut h);
    let ctx = h.ctx.clone();
    let p4 = h.state().project.as_ref().unwrap().plans[3].clone();
    h.state_mut()
        .ask_step(&[&p4], ras_gui_core::native::Task::Geometry, false, &ctx);
    wait(&mut h, "start job enabled", |a| a.before.is_some());
    for _ in 0..40 {
        h.step();
        if !h.get_by_label("Start job").accesskit_node().is_disabled() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    h.get_by_label("Keep the 2D mesh");
    assert!(!h.get_by_label("Start job").accesskit_node().is_disabled());

    let at = h.get_by_label("Start job").rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    // Change mesh choice while holding Start job.
    {
        let before = h.state_mut().before.as_mut().unwrap();
        before.keep_mesh = Some(before.keep_mesh != Some(true));
    }
    h.step();
    h.event(pointer(at, false));
    h.run_steps(3);
    assert!(
        h.state().before.is_some() && h.state().make.work.is_none(),
        "changing mesh choice during press on Start job still started the step"
    );
    drop(h);
    remove(dir);

    // 2. Start runs (Run and compare modal in before.rs).
    let (mut h, dir) = open_validate_compare("mesh-change-start-runs");
    if let Some(p) = Arc::make_mut(h.state_mut().project.as_mut().unwrap())
        .plans
        .iter_mut()
        .find(|p| p.number == "p02")
    {
        p.two_d = Some(true);
    }
    h.run_steps(2);
    h.get_by_label("Keep the 2D mesh");
    assert!(!h.get_by_label("Start runs").accesskit_node().is_disabled());
    let at = h.get_by_label("Start runs").rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
    {
        let b = h
            .state_mut()
            .before
            .as_mut()
            .unwrap()
            .compare
            .as_mut()
            .unwrap();
        b.keep_mesh = Some(b.keep_mesh != Some(true));
    }
    h.step();
    h.event(pointer(at, false));
    h.run_steps(3);
    assert!(
        h.state().question().is_some() && h.state().batch.is_none(),
        "changing mesh choice during press on Start runs still started the batch"
    );
    drop(h);
    remove(dir);
}

#[test]
fn validate_missing_permission_binds_answer_and_survives_late_notice() {
    let _window = one_window();
    let (mut h, dir) = open_validate_compare("validate-missing-press");
    press(&mut h, "Start runs");
    wait(&mut h, "permission shown", |a| {
        a.batch.as_ref().is_some_and(|b| b.asks("p02"))
    });
    h.run_steps(3);

    // 1. Press held across a changed assessment must not approve the new answer.
    let allow_before = h.get_by_label("Allow and run").rect();
    let leave_before = h.get_by_label("Leave it out").rect();
    let at = allow_before.center();
    h.event(egui::Event::PointerMoved(at));
    h.event(pointer(at, true));
    h.step();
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

#[test]
fn notices_keep_map_drawer_legend_and_arrow_in_place() {
    let _window = one_window();
    let (mut app, dir) = map_with_waiting_run("notices-steady-map-legend");
    app.settings.drawer_height = Some(480.0);
    let mut h = sized(app, [900.0, 560.0], 2.0);
    allow_slow_clicks(&mut h);
    h.run_steps(5);

    let leave_before = h.get_by_label("Leave them there").rect();
    let range_before = h.get_by_label("Range…").rect();
    let (map_before, _) = h.state().map.drawn_at().expect("map drawn");
    let arrow_before = north_arrow_pos(&h, map_before);

    // 1. Add 1 notice, then 4 more: map, tall drawer, legend's Range… and north arrow stay put.
    for count in [1usize, 5] {
        while h.state().notices.len() < count {
            let n = h.state().notices.len() + 1;
            h.state_mut().report(
                Notice::Project,
                format!("Notice {n}: snapshot folder is busy."),
            );
        }
        h.run_steps(4);
        let (map_now, _) = h.state().map.drawn_at().unwrap();
        let leave_now = h.get_by_label("Leave them there").rect();
        let range_now = h.get_by_label("Range…").rect();
        let arrow_now = north_arrow_pos(&h, map_now);
        assert_eq!(map_now, map_before, "count={count}: map moved");
        assert!(
            same_rect(leave_before, leave_now),
            "count={count}: drawer moved from {leave_before:?} to {leave_now:?}"
        );
        assert!(
            same_rect(range_before, range_now),
            "count={count}: legend Range… moved from {range_before:?} to {range_now:?}"
        );
        assert_eq!(arrow_now, arrow_before, "count={count}: north arrow moved");
    }
    assert!(
        h.query_by_label("2 more").is_none(),
        "floating map notices should scroll inside instead of using '2 more'"
    );

    // 1b. Clicking Range… on the legend must not lift the legend above the notice bar.
    let notices_layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("map notices"));
    let bar = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("map notices")))
        .expect("map notices area");
    let legend_rect = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("legend")))
        .expect("legend area");
    let overlap = bar.intersect(legend_rect);
    assert!(
        overlap.is_positive(),
        "expected notice bar and legend to overlap"
    );
    press(&mut h, "Range…");
    h.run_steps(2);
    assert_eq!(
        h.ctx.layer_id_at(overlap.center()),
        Some(notices_layer),
        "clicking Range… lifted legend above the notice bar"
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(2);

    // 2. Dismissing all notices keeps map, drawer, legend Range… and north arrow in place.
    h.state_mut().notices.clear();
    h.run_steps(4);
    let (map_clean, _) = h.state().map.drawn_at().unwrap();
    assert_eq!(map_clean, map_before);
    assert!(same_rect(
        leave_before,
        h.get_by_label("Leave them there").rect()
    ));
    assert!(same_rect(range_before, h.get_by_label("Range…").rect()));
    assert_eq!(north_arrow_pos(&h, map_clean), arrow_before);

    // 3. Pressing on the map while a notice arrives keeps the ground point unchanged.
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
    assert_eq!(map_during, map_clean);
    assert!(
        (ground_during[0] - ground_before[0]).abs() < 1e-6
            && (ground_during[1] - ground_before[1]).abs() < 1e-6,
        "ground under pointer moved from {ground_before:?} to {ground_during:?}"
    );
    h.event(pointer(center, false));
    h.step();

    // 4. Hidden map (enlarged drawer) falls back below, stays dismissible, and does not loop discards.
    h.state_mut().enlarged = true;
    h.run_steps(3);
    h.get_by_label("Late notice during map press.");
    let frames_before = h.ctx.cumulative_frame_nr();
    h.step();
    assert_eq!(
        h.ctx.cumulative_frame_nr(),
        frames_before + 1,
        "fallback bottom notice panel triggered extra discard passes"
    );
    press(&mut h, "Dismiss");
    h.run_steps(2);
    assert!(h.state().notices.is_empty());

    // 5. Shrinking to 320 and 260 heights with 5 notices, tall drawer, and legend must not panic.
    h.state_mut().enlarged = false;
    for n in 1..=5 {
        h.state_mut().report(
            Notice::Project,
            format!("Notice {n}: low-window fallback check."),
        );
    }
    for height in [560.0, 320.0, 560.0, 260.0, 560.0] {
        h.set_size([900.0, height].into());
        h.run_steps(4);
    }
    drop(h);
    remove(dir);
}

#[test]
fn map_notice_bar_absorbs_drag_and_wheel_at_edges_supports_keyboard_and_scroll() {
    let _window = one_window();
    let (app, dir) = map_with_waiting_run("notice-bar-edges-kbd-scroll");
    let mut h = sized(app, [1280.0, 720.0], 1.0);
    allow_slow_clicks(&mut h);
    h.run_steps(5);
    let (map_rect, _) = h.state().map.drawn_at().expect("map drawn");

    // Verify drag and wheel 2 points inside every edge leave the camera unchanged (1 and 4 notices).
    for count in [1usize, 4] {
        while h.state().notices.len() < count {
            let n = h.state().notices.len() + 1;
            h.state_mut().report(
                Notice::Project,
                format!("Notice {n}: keep clicks and wheel off the map."),
            );
        }
        h.run_steps(4);
        let bar = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("map notices")))
            .expect("map notices area rect");
        assert!(
            (bar.left() - map_rect.left()).abs() <= 1.0
                && (bar.right() - map_rect.right()).abs() <= 1.0
                && (bar.top() - map_rect.top()).abs() <= 1.0,
            "count={count}: bar {bar:?} not flush with top of map {map_rect:?}"
        );
        let edges = [
            ("top", egui::pos2(bar.center().x, bar.top() + 2.0)),
            ("bottom", egui::pos2(bar.center().x, bar.bottom() - 2.0)),
            ("left", egui::pos2(bar.left() + 2.0, bar.center().y)),
            ("right", egui::pos2(bar.right() - 2.0, bar.center().y)),
        ];
        for (edge, at) in edges {
            let cam_before = h.state().map.camera();
            // Drag starting 2 pt inside the edge into the map.
            h.event(egui::Event::PointerMoved(at));
            h.event(pointer(at, true));
            h.step();
            let to = egui::pos2(at.x + 40.0, (at.y + 40.0).min(map_rect.bottom() - 10.0));
            h.event(egui::Event::PointerMoved(to));
            h.step();
            h.event(pointer(to, false));
            h.run_steps(2);
            let cam_after_drag = h.state().map.camera();
            assert_eq!(
                cam_after_drag, cam_before,
                "count={count} edge={edge}: drag at {at:?} moved the map camera"
            );

            // Wheel 2 pt inside the edge.
            wheel(&mut h, at, 120.0);
            let cam_after_wheel = h.state().map.camera();
            assert_eq!(
                cam_after_wheel, cam_before,
                "count={count} edge={edge}: wheel at {at:?} zoomed the map camera"
            );
        }
    }

    // With 4 notices (newest first: Notice 4, 3, 2, 1), scroll down to reach the 4th notice (Notice 1).
    let bar = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("map notices")))
        .unwrap();
    let fourth_before = h
        .get_by_label("Notice 1: keep clicks and wheel off the map.")
        .rect();
    assert!(
        fourth_before.bottom() > bar.bottom() + 1.0,
        "4th notice {fourth_before:?} should lie below 3-row bar {bar:?} before scrolling"
    );
    wheel(&mut h, bar.center(), -240.0);
    let fourth_after = h
        .get_by_label("Notice 1: keep clicks and wheel off the map.")
        .rect();
    assert!(
        fourth_after.top() >= bar.top() && fourth_after.bottom() <= bar.bottom() + 1.0,
        "4th notice {fourth_after:?} not scrolled into bar {bar:?}"
    );
    // Dismiss the 4th notice by clicking the Dismiss button on its row.
    let dismiss_fourth = h
        .get_all_by_label("Dismiss")
        .find(|n| (n.rect().center().y - fourth_after.center().y).abs() < 6.0)
        .expect("Dismiss button for 4th notice")
        .rect()
        .center();
    h.event(egui::Event::PointerMoved(dismiss_fourth));
    h.event(pointer(dismiss_fourth, true));
    h.step();
    h.event(pointer(dismiss_fourth, false));
    h.run_steps(2);
    assert_eq!(h.state().notices.len(), 3, "4th notice was not dismissed");
    assert!(
        h.query_by_label("Notice 1: keep clicks and wheel off the map.")
            .is_none()
    );

    // Dismiss by keyboard (focus + Enter).
    h.get_all_by_label("Dismiss").next().unwrap().focus();
    h.step();
    h.event(egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(2);
    assert_eq!(
        h.state().notices.len(),
        2,
        "Dismiss by keyboard Enter did not remove notice"
    );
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
            let arrow_0 = north_arrow_pos(&h, map_0);
            let range_0 = h.get_by_label("Range…").rect();

            // One notice: map, north arrow, and legend stay in place under the opaque bar.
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
            assert_eq!(
                north_arrow_pos(&h, map_1),
                arrow_0,
                "{size_tag}-{theme_tag}: north arrow moved on 1 notice"
            );
            assert!(same_rect(range_0, h.get_by_label("Range…").rect()));
            picture(&mut h, &format!("map-1-notice-{size_tag}-{theme_tag}"));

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
            assert_eq!(
                north_arrow_pos(&h, map_4),
                arrow_0,
                "{size_tag}-{theme_tag}: north arrow moved on 4 notices"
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

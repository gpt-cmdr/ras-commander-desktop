use super::tests::*;
use super::*;
use egui::Key as K;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ras_gui_core::commands::{Command, StartRun};
use ras_gui_core::find::Found;
use ras_gui_core::native::Tools;

fn window(name: &str) -> Harness<'static, App> {
    let (file, _) = small_project(name);
    let mut app = App::new(Settings::default());
    app.engine = None;
    app.make.tools = Some(Job::Ready(Tools::default()));
    app.project = Some(Arc::new(Project::open(&file).unwrap()));
    app.hold_maps = true;
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    harness(app)
}

// The harness advances a quarter second per frame.
fn held(h: &mut Harness<'static, App>, text: &str, name: &str) {
    h.run_steps(2);
    assert!(h.query_by_label(text).is_none(), "flashed: {text}");
    h.run_steps(2);
    picture(h, name);
    assert!(h.query_by_label(text).is_some(), "missing: {text}");
}

fn gone(h: &mut Harness<'static, App>, text: &str) {
    h.step();
    assert!(h.query_by_label(text).is_none(), "still shown: {text}");
}

#[test]
fn opening_does_not_flash_or_move_the_start_page() {
    let _window = one_window();
    let mut h = harness(App::new(Settings::default()));
    h.set_size(egui::vec2(900.0, 560.0));
    h.run_steps(4);
    let at = |h: &Harness<'static, App>| h.get_by_label("Choose a .prj file…").rect();
    let idle = at(&h);
    let (send, rx) = channel();
    h.state_mut().opening = Some(("Stream.prj".into(), Job::Working(rx)));
    held(&mut h, "Opening Stream.prj…", "opening");
    assert_eq!(at(&h), idle);
    send.send(Err("Missing".into())).unwrap();
    gone(&mut h, "Opening Stream.prj…");
}

#[test]
fn the_start_page_cannot_replace_an_opening_project() {
    let _window = one_window();
    let mut app = App::new(Settings::default());
    app.settings.last_project = Some("Other.prj".into());
    let (_send, rx) = channel();
    app.opening = Some(("Stream.prj".into(), Job::Working(rx)));
    let mut h = harness(app);
    h.run_steps(4);
    picture(&mut h, "opening-recent");
    for name in ["Reopen Other.prj", "Choose a .prj file…", "Open project…"] {
        let button = h.get_by_label(name);
        assert!(button.accesskit_node().is_disabled(), "{name} enabled");
        button.hover();
        h.run_steps(5);
        h.get_by_label("A project is already opening.");
    }
    h.get_by_label("Opening Stream.prj…");
    h.key_press_modifiers(egui::Modifiers::COMMAND, K::O);
    h.step();
    assert!(h.state().pick.is_none());
}

#[test]
fn checking_the_selected_plan_ends_with_its_answer() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("check-wait");
    app.map_job = None;
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let key = h.state().key().unwrap();
    let (send, rx) = channel();
    let look = h.state_mut().checks.get_mut(&key).unwrap();
    let Job::Ready(answers) = std::mem::replace(&mut look.job, Job::Working(rx)) else {
        unreachable!()
    };
    held(&mut h, "Checking the selected plan…", "checking");
    send.send(answers).unwrap();
    gone(&mut h, "Checking the selected plan…");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reading_the_map_ends_when_the_layers_arrive() {
    let _window = one_window();
    let mut h = window("read-wait");
    let (send, rx) = channel();
    h.state_mut().map_job = Some(("Stream".into(), Job::Working(rx)));
    held(&mut h, "Reading map data…", "reading-map");
    send.send(Err("No layers.".into())).unwrap();
    gone(&mut h, "Reading map data…");
}

#[test]
fn drawing_the_map_ends_when_the_picture_arrives() {
    let _window = one_window();
    let mut h = window("draw-wait");
    h.state_mut().map.hold_drawing = true;
    held(&mut h, "Drawing the map…", "drawing-map");
    h.state_mut().map.hold_drawing = false;
    gone(&mut h, "Drawing the map…");
}

#[test]
fn the_search_ends_when_the_folder_has_been_read() {
    let _window = one_window();
    let mut h = harness(App::new(Settings::default()));
    let (send, rx) = channel();
    h.state_mut().offer = Some(Job::Working(rx));
    held(&mut h, "Searching the folder…", "searching");
    send.send(Err("No project.".into())).unwrap();
    gone(&mut h, "Searching the folder…");
}

#[test]
fn the_project_is_read_again_after_hec_ras() {
    let _window = one_window();
    let mut h = window("refresh-wait");
    let (send, rx) = channel();
    h.state_mut().make.refresh = Some(Job::Working(rx));
    held(&mut h, "Reading the project again…", "reading-again");
    send.send(Err("In use".into())).unwrap();
    gone(&mut h, "Reading the project again…");
}

#[test]
fn the_other_waits_are_on_hover() {
    let _window = one_window();
    let mut h = window("together");
    let (_send, rx) = channel();
    h.state_mut().offer = Some(Job::Working(rx));
    h.state_mut().map.hold_drawing = true;
    h.run_steps(4);
    assert!(h.query_by_label("Drawing the map…").is_none());
    h.get_by_label("Searching the folder…").hover();
    h.run_steps(5);
    h.get_by_label("Drawing the map…");
    picture(&mut h, "other-waits");
}

#[test]
fn a_shortened_wait_says_everything_on_hover() {
    let _window = one_window();
    let mut h = harness(App::new(Settings::default()));
    let long = format!("{}.prj", "Stream with a very long name ".repeat(12));
    let path = PathBuf::from("models").join(&long);
    let (_send, rx) = channel();
    let (_sent, searched) = channel();
    h.state_mut().opening = Some((path.clone(), Job::Working(rx)));
    h.state_mut().offer = Some(Job::Working(searched));
    h.run_steps(4);
    let line = format!("Opening {long}…");
    h.get_by_label(&line).hover();
    h.run_steps(5);
    picture(&mut h, "long-wait");
    h.get_by_label(&path.display().to_string());
    h.get_by_label("Searching the folder…");
    assert_eq!(h.query_all_by_label(&line).count(), 1, "two hovers");
}

#[test]
fn escape_keeps_the_window_open() {
    let _window = one_window();
    let mut h = window("stay");
    let (_send, rx) = channel();
    h.state_mut().make.refresh = Some(Job::Working(rx));
    h.state_mut().confirm_close = true;
    h.run_steps(3);
    h.get_by_label("Keep running");
    h.key_press(K::Escape);
    h.step();
    assert!(!h.state().confirm_close);
    assert!(h.state().make.working());
    h.get_by_label("Project: Small");
}

#[test]
fn escape_declines_the_agents_run() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("decline");
    app.map_job = None;
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let ctx = egui::Context::default();
    let ask = Command::StartRun(StartRun::default());
    h.state_mut().perform(ask, &ctx).unwrap();
    h.run_steps(4);
    h.get_by_label("Allow this run");
    h.key_press(K::Escape);
    h.step();
    let status = h
        .state_mut()
        .perform(Command::RunStatus { run: None }, &ctx)
        .unwrap();
    let declined = serde_json::json!({"state": "declined", "comparing": 0});
    assert_eq!(status.value, declined);
    assert!(!h.state().busy() && h.state().runs.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_unwritable_log_does_not_hide_the_decline_or_the_failure() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("decline-log");
    app.map_job = None;
    // The parent is a regular file.
    app.agent = agent::Agent::new(Some(dir.join("M.prj").join("calls")));
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let ctx = egui::Context::default();
    let ask = Command::StartRun(StartRun::default());
    h.state_mut().perform(ask, &ctx).unwrap();
    h.run_steps(3);
    h.key_press(K::Escape);
    h.step();
    assert!(!h.state().busy() && h.state().agent.ask.is_none());
    for _ in 0..100 {
        if h.state().error().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        h.step();
    }
    assert!(h.state().error().is_some_and(|s| s.contains("agent log")));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn escape_cancels_before_they_run() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("cancel-before");
    does(&dir, "03", "refuse");
    app.ticked = ["p03".to_owned()].into();
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    press(&mut h, "Run 1 ticked plan");
    wait(&mut h, "question", |a| {
        a.question().is_some() || a.before.is_none()
    });
    h.get_by_label("Run 1 plan?");
    h.key_press(K::Escape);
    h.step();
    assert!(h.state().before.is_none() && !h.state().busy() && !h.state().make.working());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn escape_closes_engine_files() {
    let _window = one_window();
    let mut h = window("files");
    press_engine(&mut h);
    assert!(h.state().engine_files);
    h.key_press(K::Escape);
    h.step();
    assert!(!h.state().engine_files);
}

#[test]
fn escape_closes_agent_access_without_turning_it_on() {
    let _window = one_window();
    let mut h = harness(App::new(Settings::default()));
    press(&mut h, "Agent access: off");
    assert!(h.state().agent.shown);
    h.key_press(K::Escape);
    h.step();
    assert!(!h.state().agent.shown && h.state().agent.server.is_none());
}

#[test]
fn escape_closes_only_the_front_window() {
    let _window = one_window();
    // A line of each window that lies free of the other one.
    let lines = [
        ("Stays on until you turn it off", false),
        ("The Fast Unsteady Engine, fast-unsteady.exe.", true),
    ];
    for (front, agent_stays) in lines {
        let mut h = window("front");
        press_engine(&mut h);
        h.state_mut().agent.shown = true;
        h.run_steps(3);
        assert!(h.state().engine_files && h.state().agent.shown);
        h.get_by_label_contains(front).click();
        h.run_steps(2);
        // The map legend is at the same level and may lie above both.
        let legend = egui::Id::unique("legend");
        h.ctx
            .move_to_top(egui::LayerId::new(egui::Order::Middle, legend));
        h.step();
        picture(
            &mut h,
            if agent_stays {
                "front-engine"
            } else {
                "front-agent"
            },
        );
        h.key_press(K::Escape);
        h.step();
        let left = (h.state().agent.shown, h.state().engine_files);
        assert_eq!(left, (agent_stays, !agent_stays), "{front} was in front");
    }
}

#[test]
fn escape_in_a_text_field_only_leaves_the_field() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("escape-field");
    app.map_job = None;
    app.crs = "123".into();
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let ask = Command::StartRun(StartRun::default());
    let into_the_field = |h: &mut Harness<'static, App>| {
        h.get_by_role_and_label(egui::Role::TextInput, "Coordinate system")
            .focus();
        h.run_steps(2);
        assert!(h.ctx.text_edit_focused());
    };
    into_the_field(&mut h);
    let ctx = egui::Context::default();
    h.state_mut().perform(ask, &ctx).unwrap();
    h.step();
    h.key_press(K::Escape);
    h.step();
    assert!(!h.ctx.text_edit_focused());
    assert!(h.state().agent.ask.is_some(), "the run was declined too");
    h.key_press(K::Escape);
    h.step();
    assert!(h.state().agent.ask.is_none());
    h.state_mut().engine_files = true;
    into_the_field(&mut h);
    for open in [true, false] {
        h.key_press(K::Escape);
        h.step();
        assert_eq!(h.state().engine_files, open);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_field_that_goes_away_leaves_the_next_escape_to_the_window() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("escape-gone");
    app.map_job = None;
    app.crs = "1".into();
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    h.state_mut().engine_files = true;
    // Emptied, it is not asked for any more.
    h.get_by_role_and_label(egui::Role::TextInput, "Coordinate system")
        .focus();
    h.run_steps(2);
    assert!(h.ctx.text_edit_focused());
    h.key_press(K::End);
    h.key_press(K::Backspace);
    // The very next frame after it went: the window may draw no other one until a key comes.
    while h.query_by_label("Coordinate system").is_some() {
        h.step();
    }
    h.key_press(K::Escape);
    h.step();
    assert!(!h.state().engine_files, "of the text field");

    // HEC-RAS has no such number.
    h.get_by_role_and_label(egui::Role::SpinButton, "At once")
        .focus();
    h.run_steps(2);
    assert!(h.ctx.text_edit_focused());
    h.state_mut().engine_files = true;
    h.state_mut().hec_ras = true;
    h.step();
    assert!(h.query_by_label("At once").is_none());
    h.key_press(K::Escape);
    h.step();
    assert!(!h.state().engine_files, "of the number");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_open_list_takes_the_keys_before_the_window() {
    let _window = one_window();
    let mut h = window("list-open");
    let found = Found {
        path: "Other.prj".into(),
        title: "Other".into(),
    };
    for offered in [false, true] {
        h.query_all_by(|n| n.role() == egui::Role::ComboBox)
            .next()
            .unwrap()
            .click();
        h.run_steps(2);
        assert!(egui::Popup::is_any_open(&h.ctx));
        h.state_mut().engine_files = true;
        h.step();
        if offered {
            h.state_mut().offer = Some(Job::Ready(Ok(vec![found.clone()])));
        }
        h.key_press_modifiers(egui::Modifiers::COMMAND, K::O);
        h.key_press(K::F5);
        h.step();
        assert!(h.state().pick.is_none() && h.state().opening.is_none());
        assert!(egui::Popup::is_any_open(&h.ctx));
        h.key_press(K::Escape);
        h.step();
        assert!(!egui::Popup::is_any_open(&h.ctx));
        assert_eq!(h.state().offer.is_some(), offered);
        if offered {
            h.key_press(K::Escape);
            h.step();
            assert!(h.state().offer.is_none());
        }
        assert!(h.state().engine_files);
        h.key_press(K::Escape);
        h.step();
        assert!(!h.state().engine_files);
    }
}

#[test]
fn a_question_that_is_hidden_behind_another_keeps_no_keys() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("hidden-offer");
    does(&dir, "03", "refuse");
    app.ticked = ["p03".to_owned()].into();
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    press(&mut h, "Run 1 ticked plan");
    wait(&mut h, "question", |a| a.question().is_some());
    let offer = |h: &mut Harness<'static, App>| {
        h.state_mut().offer = Some(Job::Ready(Ok(vec![Found {
            path: "Other.prj".into(),
            title: "Other".into(),
        }])));
        h.step();
        assert!(!h.state().offer_is_shown());
        h.key_press(K::Escape);
        h.run_steps(2);
        assert!(h.state().offer_is_shown());
        h.get_by_label("Cancel").hover();
        h.run_steps(5);
        h.get_by_label("Esc");
        h.key_press(K::Escape);
        h.step();
        assert!(h.state().offer.is_none());
    };
    h.get_by_label("Run 1 plan?");
    offer(&mut h);
    assert!(h.state().before.is_none());
    let run = Command::StartRun(StartRun::default());
    let ctx = egui::Context::default();
    h.state_mut().perform(run, &ctx).unwrap();
    offer(&mut h);
    assert!(h.state().agent.ask.is_none());
    // The question before closing goes by itself when nothing runs.
    let app = h.state_mut();
    app.offer = Some(Job::Ready(Ok(Vec::new())));
    assert!(app.offer_is_shown());
    app.confirm_close = true;
    assert!(!app.offer_is_shown());
    (app.confirm_close, app.closing) = (false, true);
    assert!(!app.offer_is_shown());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ctrl_o_asks_for_a_project_on_the_start_page() {
    let _window = one_window();
    let mut h = harness(App::new(Settings::default()));
    let (_hold, rx) = channel();
    h.state_mut().pick_answer = Some(rx);
    h.key_press_modifiers(egui::Modifiers::COMMAND, K::O);
    h.step();
    assert!(matches!(h.state().pick, Some((Pick::Project, _))));
}

#[test]
fn f5_reads_the_open_project_again() {
    let _window = one_window();
    let (file, _) = small_project("reload-key");
    let mut app = App::new(Settings::default());
    app.engine = None;
    app.hold_maps = true;
    let mut project = Project::open(&file).unwrap();
    project.title.clear();
    app.project = Some(Arc::new(project));
    let mut h = harness(app);
    h.key_press(K::F5);
    h.step();
    wait(&mut h, "reload", |a| a.opening.is_none());
    assert_eq!(h.state().project.as_ref().unwrap().title, "Small");
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[test]
fn a_slow_settings_write_does_not_hold_up_the_window_or_pass_a_later_write() {
    let _window = one_window();
    let mut h = window("saving");
    let ctx = egui::Context::default();
    let (sent, received) = channel();
    let (release, hold) = channel();
    let app = h.state_mut();
    app.settings.save_blocked = true;
    app.saving = Some(Writes::new(&ctx, move |s: Settings| {
        sent.send(s.python.is_some()).unwrap();
        if s.python.is_none() {
            hold.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        s.save()
    }));
    app.save_settings(&ctx);
    app.settings.python = Some("p.exe".into());
    app.save_settings(&ctx);
    assert!(!received.recv_timeout(Duration::from_secs(5)).unwrap());
    press(&mut h, "Runs and results");
    assert_eq!(h.state().below, Some(Tab::Runs));
    assert!(received.try_recv().is_err());
    release.send(()).unwrap();
    assert!(received.recv_timeout(Duration::from_secs(5)).unwrap());
    h.run_steps(2);
    h.get_by_label_contains("Your choices will not be saved");
}

#[test]
fn a_writer_that_dies_has_the_window_look() {
    let ctx = egui::Context::default();
    let (woke, wakes) = channel();
    ctx.set_request_repaint_callback(move |_| {
        let _ = woke.send(());
    });
    let mut writes = Some(Writes::new(&ctx, |()| panic!("on purpose")));
    writes.as_ref().unwrap().queue.send(()).unwrap();
    wakes.recv_timeout(Duration::from_secs(5)).unwrap();
    let said = Writes::error(&mut writes);
    assert_eq!(said.as_deref(), Some("Saving stopped unexpectedly."));
}

#[test]
fn a_choice_made_just_before_the_end_is_saved_unless_the_drive_hangs() {
    let ctx = egui::Context::default();
    let ends = |takes: Duration| {
        let mut app = App::new(Settings::default());
        app.settings.file = Some("not-written.json".into());
        let (saved, last) = channel();
        app.saving = Some(Writes::new(&ctx, move |s: Settings| {
            std::thread::sleep(takes);
            let _ = saved.send(s.python.is_some());
            Err("a failure before the last one does not end the wait".into())
        }));
        for python in [None, Some("p.exe".into())] {
            app.settings.python = python;
            app.save_settings(&ctx);
        }
        let start = Instant::now();
        drop(app);
        (last.try_iter().collect::<Vec<_>>(), start.elapsed())
    };
    assert_eq!(ends(Duration::from_millis(100)).0, [false, true]);
    let (saved, waited) = ends(Duration::from_secs(20));
    assert!(saved.is_empty() && waited < Duration::from_secs(15));
}

#[test]
fn arrows_select_and_space_ticks_only_in_the_plan_list() {
    let _window = one_window();
    let mut h = window("list-keys");
    h.run_steps(3);
    h.get_by_label("Tick Small storm").focus();
    h.run_steps(2);
    for (key, i) in [(K::ArrowDown, 1), (K::ArrowDown, 2), (K::ArrowUp, 1)] {
        h.key_press(key);
        h.step();
        assert_eq!(h.state().selected, i);
    }
    h.key_press(K::Space);
    h.step();
    assert_eq!(h.state().ticked, HashSet::from(["p02".into()]));
    h.query_all_by_label_contains("Small storm")
        .find(|row| row.accesskit_node().role() == egui::Role::Button)
        .unwrap()
        .click();
    h.run_steps(2);
    assert_eq!(h.state().selected, 0);
    h.key_press(K::ArrowDown);
    h.step();
    assert_eq!(h.state().selected, 1);
    h.state_mut().crs = "123".into();
    h.run_steps(2);
    h.get_by_role_and_label(egui::Role::TextInput, "Coordinate system")
        .click();
    h.run_steps(2);
    h.key_press(K::ArrowDown);
    h.key_press(K::Space);
    h.event(egui::Event::Text(" 4".into()));
    h.step();
    assert!(h.state().crs.contains(" 4"));
    assert_eq!(h.state().selected, 1);
    assert_eq!(h.state().ticked, HashSet::from(["p02".into()]));
}

fn fail(h: &mut Harness<'static, App>, message: &str) {
    h.state_mut().projection = Some(Job::Ready(Some(Err(message.into()))));
    h.run_steps(2);
}

#[test]
fn messages_are_distinct_newest_first_and_dismissed_separately() {
    let _window = one_window();
    let mut h = window("messages");
    for text in [
        "No projection.",
        "Cannot read the file.",
        "Cannot read the file.",
    ] {
        fail(&mut h, text);
    }
    picture(&mut h, "messages");
    let first = h.get_by_label("Cannot read the file.");
    let second = h.get_by_label("No projection.");
    assert!(first.rect().top() < second.rect().top());
    press(&mut h, "Dismiss");
    h.get_by_label("No projection.");
    assert!(h.query_by_label("Cannot read the file.").is_none());
}

#[test]
fn older_messages_are_available_to_the_user_and_the_agent() {
    let _window = one_window();
    let mut h = window("more");
    for text in ["First", "Second", "Third", "Fourth", "Fifth"] {
        fail(&mut h, text);
    }
    picture(&mut h, "more");
    assert_eq!(h.query_all_by_label("Dismiss").count(), 3);
    assert!(h.query_by_label("Second").is_none());
    let ctx = egui::Context::default();
    let state = h
        .state_mut()
        .perform(Command::ProjectState, &ctx)
        .unwrap()
        .value;
    assert_eq!(state["error"], "Fifth");
    assert_eq!(
        state["errors"],
        serde_json::json!(["Fifth", "Fourth", "Third", "Second", "First"])
    );
    press(&mut h, "2 more");
    h.run_steps(3);
    h.get_by_label("First");
    h.get_by_label("Second");
    picture(&mut h, "older-messages");
    h.get_all_by_label("Dismiss").last().unwrap().click();
    h.run_steps(3);
    h.get_by_label("1 more");
    let state = h
        .state_mut()
        .perform(Command::ProjectState, &ctx)
        .unwrap()
        .value;
    assert_eq!(
        state["errors"],
        serde_json::json!(["Fifth", "Fourth", "Third", "Second"])
    );
}

#[test]
fn a_new_plan_clears_the_old_maps_error_even_under_a_newer_message() {
    let _window = one_window();
    let mut h = window("map-notice");
    h.state_mut().map_job = Some(("Stream".into(), Job::Ready(Err("No layers.".into()))));
    h.step();
    fail(&mut h, "No projection.");
    h.get_by_label("No layers.");
    h.state_mut().select(1, &egui::Context::default());
    h.run_steps(3);
    assert!(h.query_by_label("No layers.").is_none());
    h.get_by_label("No projection.");
}

#[test]
fn changing_projects_removes_only_the_old_projects_messages() {
    let _window = one_window();
    let mut h = window("old-project");
    h.state_mut().offer = Some(Job::Ready(Err("No projects found.".into())));
    h.step();
    fail(&mut h, "No projection.");
    let (file, _) = small_project("new-project");
    let project = Project::open(&file).unwrap();
    h.state_mut().opening = Some((file.clone(), Job::Ready(Ok((project, Vec::new(), None)))));
    h.run_steps(3);
    assert!(h.query_by_label("No projection.").is_none());
    h.get_by_label("No projects found.");
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[test]
fn a_project_that_opens_takes_away_that_another_one_could_not() {
    let _window = one_window();
    let mut h = window("could-not-open");
    let (file, _) = small_project("could-open");
    let text = "Could not open Gone.prj: It is not there.";
    // The second time it is the project that is open already.
    for _ in 0..2 {
        let gone = PathBuf::from("Gone.prj");
        h.state_mut().opening = Some((gone, Job::Ready(Err("It is not there.".into()))));
        h.run_steps(3);
        h.get_by_label(text);
        let project = Project::open(&file).unwrap();
        h.state_mut().opening = Some((file.clone(), Job::Ready(Ok((project, Vec::new(), None)))));
        h.run_steps(3);
        assert!(h.query_by_label(text).is_none());
    }
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[test]
fn reload_takes_away_that_the_project_could_not_be_read_again() {
    let _window = one_window();
    let (file, _) = small_project("read-again");
    let mut app = App::new(Settings::default());
    app.engine = None;
    app.hold_maps = true;
    app.project = Some(Arc::new(Project::open(&file).unwrap()));
    let mut h = harness(app);
    for by_key in [true, false] {
        h.state_mut().make.refresh = Some(Job::Ready(Err("In use".into())));
        h.run_steps(3);
        h.get_by_label_contains("The project could not be read again: In use.");
        if by_key {
            h.key_press(K::F5);
        } else {
            // By itself, when it can be read again.
            let new = Project::open(&file).unwrap();
            h.state_mut()
                .refreshed(new, None, &egui::Context::default());
        }
        h.step();
        wait(&mut h, "reload", |a| a.opening.is_none());
        h.run_steps(2);
        assert!(h.state().error().is_none(), "{:?}", h.state().error());
    }
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

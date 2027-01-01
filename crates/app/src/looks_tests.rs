//! What the engine said of a plan: for which files it holds, and what becomes of a look that ends badly.

use super::checks::STOPPED;
use super::runs_tests::*;
use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ras_gui_core::native::Tools;
use ras_gui_core::turns;
use std::sync::Arc;

fn window(prj: &Path, engine: Engine) -> Harness<'static, App> {
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, prj);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    h
}

fn key(h: &Harness<'static, App>, plan: usize) -> Key {
    let app = h.state();
    let plans = &app.project.as_ref().unwrap().plans;
    app.key_of(&plans[plan]).unwrap()
}

fn ask_runs(h: &mut Harness<'static, App>, plans: &[usize]) {
    let ctx = h.ctx.clone();
    h.state_mut().ask_runs(plans, &[Solver::Faer], &ctx);
}

/// Files are replaced by others of the same size and time.
#[test]
fn nothing_the_engine_said_outlives_another_reading_of_the_project() {
    let _window = one_window();
    let (prj, engine) = small_project("other-files");
    let dir = prj.parent().unwrap().to_owned();
    let replace = |file: &Path, new: &dyn Fn()| {
        let about = |f: &Path| {
            let about = std::fs::metadata(f).unwrap();
            (about.len(), about.modified().unwrap())
        };
        let before = about(file);
        new();
        let opened = std::fs::File::options().write(true).open(file).unwrap();
        opened.set_modified(before.1).unwrap();
        drop(opened);
        assert_eq!(about(file), before);
    };
    let unprepared = dir.join("M.p04");
    let text = std::fs::read_to_string(&unprepared).unwrap();
    std::fs::write(&unprepared, format!("{text}Fake=never xxxx\n")).unwrap();
    does(&dir, "01", "ok    ");
    let mut h = window(&prj, engine);
    super::early_tests::looked(&mut h);
    h.state_mut().ticked.insert("p01".into());
    wait(&mut h, "look", |a| {
        a.looks.values().any(|l| l.job.ready().is_some())
    });
    h.get_by_label("Small storm Ready");
    let early = |h: &Harness<'static, App>| {
        let plans = &h.state().project.as_ref().unwrap().plans;
        h.state().early(&plans[3]).is_some()
    };
    assert!(!early(&h));

    let hdf = dir.join("M.p01.tmp.hdf");
    replace(&hdf, &|| does(&dir, "01", "refuse"));
    let never = format!("{text}Fake=never runs\n");
    replace(&unprepared, &|| {
        std::fs::write(&unprepared, &never).unwrap()
    });
    read_again(&mut h);
    h.step();
    assert_eq!(h.query_all_by_label("Small storm Ready").count(), 0);
    ask_runs(&mut h, &[0]);
    wait(&mut h, "question", |a| a.question().is_some());
    assert!(h.state().running.is_empty() && h.state().runs.is_empty());
    press(&mut h, "Cancel");
    super::early_tests::looked(&mut h);
    h.run_steps(3);
    h.get_by_label("Small storm Can't run");
    assert!(early(&h));
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The engine looks deeper when it runs a plan than when it is only asked about it.
#[test]
fn a_plan_whose_run_was_refused_is_not_called_ready() {
    let _window = one_window();
    let (prj, engine) = small_project("refused-run");
    let dir = prj.parent().unwrap().to_owned();
    does(&dir, "01", "refuse when run");
    let mut h = window(&prj, engine);
    choose(&mut h, 0);
    wait(&mut h, "assessment", checked);
    h.get_by_label("Small storm Ready");
    ask_runs(&mut h, &[0]);
    wait(&mut h, "run", |a| a.before.is_none() && !a.busy());
    assert_eq!(h.state().runs[0].status, Status::Refused);
    h.run_steps(3);
    h.get_by_label("Small storm Can't run");
    read_again(&mut h);
    wait(&mut h, "assessment", checked);
    h.run_steps(3);
    h.get_by_label("Small storm Can't run");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What HEC-RAS said can be long. Why the plan can't run, and what can be done about it, come first.
#[test]
fn a_refusal_stands_above_what_hec_ras_said() {
    let _window = one_window();
    let (prj, engine) = small_project("refused-with-messages");
    let dir = prj.parent().unwrap().to_owned();
    does(&dir, "01", "refuse");
    let mut h = window(&prj, engine);
    choose(&mut h, 0);
    wait(&mut h, "assessment", checked);
    let project = h.state_mut().project.as_mut().unwrap();
    let plan = &mut Arc::make_mut(project).plans[0];
    plan.input_messages = Some("RAS: Warning of the preparation".into());
    plan.messages = Some("RAS: Warning of the run".into());
    plan.not_kept = Some("Two.dss (in use)".into());
    plan.also_written = vec![dir.join("made").join("Out.dss")];
    h.run_steps(3);
    let refused = h.get_by_label("Why?").rect();
    let solvers = h.get_by_label("Solvers").rect();
    for said in [
        "Warning of the preparation",
        "Warning of the run",
        "Two.dss (in use)",
        "HEC-RAS also wrote Out.dss",
    ] {
        let said = h.get_by_label_contains(said).rect();
        assert!(said.top() >= refused.bottom() && said.top() >= solvers.bottom());
    }
    picture(&mut h, "refused with messages");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_answer_that_comes_late_does_not_replace_one_asked_for_since() {
    let _window = one_window();
    let (prj, engine) = small_project("late-answer");
    let dir = prj.parent().unwrap().to_owned();
    does(&dir, "03", "refuse");
    let mut h = window(&prj, engine);
    choose(&mut h, 0);
    wait(&mut h, "assessment", checked);
    let place = key(&h, 0);
    // The selected plan's answer is under way when the plan is to be run.
    let (send, held) = channel();
    let look = h.state_mut().checks.get_mut(&place).unwrap();
    let Job::Ready(said) = std::mem::replace(&mut look.job, Job::Working(held)) else {
        unreachable!()
    };
    does(&dir, "01", "refuse");
    ask_runs(&mut h, &[0, 2]);
    wait(&mut h, "question", |a| a.question().is_some());
    press(&mut h, "Cancel");
    send.send(said).unwrap();
    wait(&mut h, "assessment", checked);
    h.run_steps(3);
    h.get_by_label("Small storm Can't run");
    assert!(!h.state().able().contains(&Solver::Faer));
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_latest_answer_counts() {
    let _window = one_window();
    let (prj, engine) = small_project("latest-answer");
    let dir = prj.parent().unwrap().to_owned();
    does(&dir, "01", "refuse");
    does(&dir, "03", "refuse");
    let mut h = window(&prj, engine);
    choose(&mut h, 0);
    wait(&mut h, "assessment", checked);
    h.get_by_label("Small storm Can't run");
    // Nobody has noticed yet that there are other files.
    does(&dir, "01", "ok");
    ask_runs(&mut h, &[0, 2]);
    wait(&mut h, "question", |a| a.question().is_some());
    press(&mut h, "Cancel");
    h.run_steps(3);
    h.get_by_label("Small storm Ready");
    assert!(h.state().able().contains(&Solver::Faer));
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_look_that_breaks_down_is_over() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("broken-look");
    let prj = dir.join("M.prj");
    let engine = app.engine.take().unwrap();
    let mut h = window(&prj, engine);
    super::early_tests::looked(&mut h);
    fn broken<T>() -> Job<T> {
        Job::Working(channel().1)
    }
    let stopped = |h: &Harness<'static, App>, plan| {
        let answer = h.state().answer(&key(h, plan), Solver::Faer);
        answer.is_some_and(|a| a.as_ref().is_err_and(|e| e == STOPPED))
    };

    let (selected, ticked) = (key(&h, 1), key(&h, 0));
    h.state_mut().checks.get_mut(&selected).unwrap().job = broken();
    h.step();
    assert!(stopped(&h, 1), "the selected plan");

    h.state_mut().ticked.insert("p01".into());
    let mut look = Look::done(Err(String::new()), 0);
    look.job = broken();
    h.state_mut().looks.insert((ticked, Solver::Faer), look);
    h.step();
    assert!(stopped(&h, 0), "a ticked plan");
    h.state_mut().ticked.clear();

    let count = Arc::new(());
    let held = (0..turns::LOOKS.at_once)
        .map(|_| turns::LOOKS.turn(false, &Arc::downgrade(&count)).unwrap());
    let held: Vec<_> = held.collect();
    ask_runs(&mut h, &[2]);
    for job in h.state_mut().looks_before() {
        *job = broken();
    }
    h.run_steps(2);
    assert!(h.state().question().is_some(), "a plan that is to be run");
    assert!(stopped(&h, 2));
    press(&mut h, "Cancel");

    // One that is not prepared.
    h.state_mut().forget_early();
    h.step();
    let going = &mut h.state_mut().early.going;
    assert!(!going.is_empty());
    going.values_mut().for_each(|look| look.job = broken());
    h.step();
    assert_eq!(h.state().early_going(), 0);
    drop(held);
    h.state_mut().make.tools = Some(Job::Ready(Tools::default()));
    choose(&mut h, 3);
    h.run_steps(3);
    let said = h.query_all_by_label_contains("could not say yet whether it can run this plan");
    assert!(said.count() > 0);
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn many_plans_to_be_run_wait_without_a_thread_each() {
    let _window = one_window();
    let (prj, engine, more) = many_plans("many-runs");
    let mut h = window(&prj, engine);
    let line = &turns::LOOKS;
    let count = Arc::new(());
    let held = (0..line.at_once).map(|_| line.turn(false, &Arc::downgrade(&count)).unwrap());
    let held: Vec<_> = held.collect();
    // The last ones are refused, so that none is started.
    let dir = prj.parent().unwrap().to_owned();
    does(&dir, "11", "refuse");
    let plans: Vec<usize> = (4..4 + more).collect();
    ask_runs(&mut h, &plans);
    h.run_steps(3);
    assert_eq!(h.state_mut().looks_before().len(), line.at_once);
    drop(held);
    wait(&mut h, "question", |a| a.question().is_some());
    assert_eq!(h.state().looks.len(), more, "some were not looked at");
    press(&mut h, "Cancel");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_look_ends_when_the_user_goes_past_the_plan_or_unticks_it() {
    let _window = one_window();
    let (prj, engine) = small_project("gone-past");
    let dir = prj.parent().unwrap().to_owned();
    let hang = dir.join(format!("hang{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&engine.exe, &hang).unwrap();
    // Windows does not let anybody write to a program that runs. Nor does it start one that somebody
    // writes to, so this is only asked about one that has begun.
    let runs = || std::fs::File::options().write(true).open(&hang).is_err();
    let started = hang.with_extension("started");
    let mut h = window(&prj, engine.clone());
    h.state_mut().solver = Solver::Faer;
    h.state_mut().ticked.clear();
    // The plan that is not prepared is looked at whatever the user does.
    super::early_tests::looked(&mut h);
    let ctx = h.ctx.clone();
    for ticked in [false, true] {
        h.state_mut().engine = Some(Engine::new(hang.clone()));
        if ticked {
            h.state_mut().ticked = ["p03".to_owned()].into();
        } else {
            choose(&mut h, 0);
        }
        wait(&mut h, "the engine to hang", |_| started.exists());
        std::fs::remove_file(&started).unwrap();
        assert!(runs());
        h.state_mut().engine = Some(engine.clone());
        if ticked {
            assert_eq!(h.state().looks.len(), 1);
            h.state_mut().ticked.clear();
        } else {
            // This one is not prepared, so nothing is asked about it.
            h.state_mut().select(3, &ctx);
        }
        h.step();
        let mut left = h.state().checks.values().map(|l| l.job.ready().is_none());
        assert!(!left.any(|left| left) && h.state().looks.is_empty());
        wait(&mut h, "the engine to end", |_| !runs());
    }
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

//! Plans that no solver runs, before they are prepared, and runs that follow HEC-RAS exactly.

use super::runs_tests::leading;
use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ras_gui_core::commands::{Command, StartRun};
use ras_gui_core::native::{Release, Tools};
use ras_gui_core::turns;

/// Adds a line to the text of a plan, which tells the stand-in engine what to find in it.
fn tell(dir: &Path, plan: &str, line: &str) {
    let file = dir.join(format!("M.p{plan}"));
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(file, format!("{text}{line}\n")).unwrap();
}

/// The window on a project whose plans 04, 05 and 06 are not prepared, with a line for some of them.
fn unprepared(name: &str, lines: &[(&str, &str)]) -> (Harness<'static, App>, PathBuf) {
    let (mut app, dir) = with_hec_ras(name);
    for (plan, line) in lines {
        tell(&dir, plan, line);
    }
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    looked(&mut h);
    (h, dir)
}

/// Waits until the engine has looked at every plan that is not prepared.
pub(super) fn looked(h: &mut Harness<'static, App>) {
    wait(h, "early check", |a| {
        let plans = &a.project.as_ref().unwrap().plans;
        a.description().is_some() && !plans.iter().any(|p| a.early_waits(p))
    });
}

/// Fails unless these words are in the window.
fn shows(h: &Harness<'static, App>, text: &str) {
    let found = h.query_all_by_label_contains(text).count();
    assert!(found > 0, "{text:?} is not shown");
}

fn select(h: &mut Harness<'static, App>, plan: usize) {
    let ctx = h.ctx.clone();
    h.state_mut().select(plan, &ctx);
    h.run_steps(3);
}

fn ask(h: &mut Harness<'static, App>, run: StartRun) -> Result<serde_json::Value, String> {
    let ctx = h.ctx.clone();
    let answer = h.state_mut().perform(Command::StartRun(run), &ctx);
    answer.map(|reply| reply.value)
}

#[test]
fn a_plan_no_solver_runs_says_so_before_it_is_prepared() {
    let _window = one_window();
    let (mut h, dir) = unprepared("early", &[("04", "Fake=never runs")]);
    select(&mut h, 3);
    picture(&mut h, "early");
    shows(&h, "Preparing this plan would not help");
    shows(&h, "An SA/2D connection has a weir, gate or culvert setup");
    shows(&h, "The geometry was edited after RAS Mapper");
    shows(&h, "Prepare it anyway");
    assert!(h.query_by_label_contains("Run as").is_none());
    let app = h.state();
    let plans = app.project.as_ref().unwrap().plans.clone();
    assert!(app.early(&plans[3]).is_some() && app.early(&plans[4]).is_none());

    // An agent is told why, for the plan and when it asks for a run.
    let ctx = h.ctx.clone();
    let state = h.state_mut().perform(Command::ProjectState, &ctx).unwrap();
    let why = |i: usize| state.value["plans"][i]["cannot_run_even_if_prepared"].clone();
    let reasons = ["geometry.same_mesh_connection: Dam: radial gate"];
    assert_eq!(why(3)["because"], serde_json::json!(reasons));
    assert_eq!(why(3)["as_hec_ras"], "6.6");
    assert!(why(3)["nothing_found_as_hec_ras"].is_null());
    assert!(why(4).is_null());
    assert_eq!(state.value["checking"], false);
    let refusal = ask(&mut h, StartRun::default()).unwrap_err();
    assert!(refusal.contains("Dam: radial gate"), "{refusal}");
    assert!(refusal.ends_with("HEC-RAS can run it."), "{refusal}");
    assert_eq!(state.value["hec_ras_ready"], true);
    assert_eq!(leading(&mut h), ["Use HEC-RAS"]);
    // The version that was chosen can go and come back. The window and the agent say the same.
    let all = h.state().make.tools.as_ref().unwrap().ready().unwrap();
    let all = all.clone();
    h.state_mut().make.release = Some("7.0.2".into());
    let gone = "HEC-RAS 7.0.2 is not found any more. Choose another version";
    for (left, says) in [
        (2, format!("Only HEC-RAS can run it. {gone}.")),
        (3, "HEC-RAS can run it.".into()),
    ] {
        h.state_mut().make.tools = Some(Job::Ready(Tools {
            releases: all.releases[..left].to_vec(),
            ..all.clone()
        }));
        h.run_steps(3);
        h.get_by_label(&says);
        assert_eq!(leading(&mut h), ["Use HEC-RAS"]);
        let refusal = ask(&mut h, StartRun::default()).unwrap_err();
        assert!(refusal.ends_with(&says), "{refusal}");
        let state = h.state_mut().perform(Command::ProjectState, &ctx).unwrap();
        let (ready, why) = (left == 3, &state.value["hec_ras_not_ready_because"]);
        assert_eq!(state.value["hec_ras_ready"], ready);
        assert_eq!(why.as_str(), (!ready).then_some(gone));
        if !ready {
            picture(&mut h, "early, a version that is gone");
        }
    }
    h.state_mut().make.release = None;
    // Where Python did not answer, the agent is told what the window says.
    let missing = Job::Ready(Tools {
        releases: vec![Release {
            name: "6.6".into(),
            exe: PathBuf::new(),
        }],
        python_too_slow: true,
        ..Tools::default()
    });
    let found = h.state_mut().make.tools.replace(missing);
    let refusal = ask(&mut h, StartRun::default()).unwrap_err();
    let why = "HEC-RAS is here, but Python, which is needed for this, did not answer in time";
    let said = format!("Only HEC-RAS can run it. {why}");
    assert!(refusal.contains(&said), "{refusal}");
    let state = h.state_mut().perform(Command::ProjectState, &ctx).unwrap();
    assert_eq!(state.value["hec_ras_ready"], false);
    let because = state.value["hec_ras_not_ready_because"].as_str().unwrap();
    assert!(because.starts_with(why), "{because}");
    assert!(leading(&mut h).is_empty());
    let again = h.query_all_by_label("Look for HEC-RAS again").count();
    assert_eq!(again, 1, "it is offered twice, or not at all");
    picture(&mut h, "early without HEC-RAS");
    h.state_mut().make.tools = found;
    h.run_steps(3);

    // HEC-RAS is offered, and then runs the plan.
    press(&mut h, "Use HEC-RAS");
    assert!(h.state().hec_ras);
    h.run_steps(3);
    // One nothing was found against is offered as before.
    select(&mut h, 4);
    shows(&h, "Create them");
    assert!(h.query_by_label("Prepare it anyway").is_none());
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_plan_that_was_edited_is_looked_at_again() {
    let _window = one_window();
    let (mut h, dir) = unprepared("early-edited", &[]);
    let early = |h: &Harness<'static, App>| {
        let plans = &h.state().project.as_ref().unwrap().plans;
        h.state().early(&plans[3]).is_some()
    };
    assert!(!early(&h));
    tell(&dir, "04", "Fake=never runs");
    read_again(&mut h);
    looked(&mut h);
    assert!(early(&h), "what was found before still counts");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_plan_another_version_may_run_is_offered_that_version() {
    let _window = one_window();
    let (mut h, dir) = unprepared("early-version", &[("04", "Fake=not as 6.6")]);
    select(&mut h, 3);
    shows(&h, "No solver of the engine can run this plan as 6.6:");
    shows(&h, "Nothing was found against running it as 7.0.2.");
    // An agent is told of the other version too.
    let ctx = h.ctx.clone();
    let state = h.state_mut().perform(Command::ProjectState, &ctx).unwrap();
    let found = &state.value["plans"][3]["cannot_run_even_if_prepared"];
    assert_eq!(found["as_hec_ras"], "6.6");
    assert_eq!(found["nothing_found_as_hec_ras"], "7.0.2");
    let refusal = ask(&mut h, StartRun::default()).unwrap_err();
    assert!(
        refusal.contains("could run it as HEC-RAS 6.6") && refusal.contains("running it as 7.0.2"),
        "{refusal}"
    );
    assert_eq!(leading(&mut h), ["Run as 7.0.2"]);
    press(&mut h, "Run as 7.0.2");
    looked(&mut h);
    assert_eq!(h.state().version, Some(Version::V70));
    let kept = h.state().settings.choices.solve_as();
    assert_eq!(kept, Some(Version::V70), "it is no choice");
    shows(&h, "Create them");
    assert!(
        h.query_by_label_contains("No solver of the engine")
            .is_none()
    );
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Nothing else asks the engine what it can do when there is no plan to check in full.
#[test]
fn a_project_without_a_prepared_plan_is_looked_at_too() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("early-only");
    for n in ["01", "02", "03"] {
        std::fs::remove_file(dir.join(format!("M.p{n}"))).unwrap();
    }
    let project = std::fs::read_to_string(dir.join("M.prj")).unwrap();
    let lines = project.lines().filter(|l| {
        let gone = ["p01", "p02", "p03"];
        !gone.iter().any(|n| l.ends_with(n))
    });
    let lines: Vec<&str> = lines.collect();
    std::fs::write(dir.join("M.prj"), lines.join("\n")).unwrap();
    tell(&dir, "05", "Fake=never runs");
    app.about = None;
    open(&mut app, &dir.join("M.prj"));
    let plans = app.project.as_ref().unwrap().plans.clone();
    assert_eq!(plans.len(), 3);
    assert!(plans.iter().all(|p| p.number != "p01"));
    assert!(plans.iter().all(|p| app.early_waits(p)), "not known yet");
    let mut h = harness(app);
    looked(&mut h);
    let app = h.state();
    let found = plans.iter().filter(|p| app.early(p).is_some());
    let found: Vec<&str> = found.map(|p| p.number.as_str()).collect();
    assert_eq!(found, ["p05"]);
    shows(&h, "Create the files of 2 plans");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What was found before is not said of a plan that has its files now.
#[test]
fn a_plan_prepared_all_the_same_is_left_to_the_full_check() {
    let _window = one_window();
    let (mut h, dir) = unprepared("early-anyway", &[("04", "Fake=never runs")]);
    select(&mut h, 3);
    h.get_all_by_label("Prepare it anyway")
        .next()
        .unwrap()
        .click();
    wait(&mut h, "files", |a| {
        !a.make.working() && matches!(a.plan().unwrap().input, Input::Ready { .. })
    });
    let plan = h.state().plan().unwrap().clone();
    assert!(h.state().early(&plan).is_none() && !h.state().early_waits(&plan));
    // The choice to prepare such plans is not carried to another project.
    h.state_mut().make.all_the_same = true;
    let (_, other) = with_hec_ras("early-another");
    open(h.state_mut(), &other.join("M.prj"));
    assert!(!h.state().make.all_the_same);
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&other).unwrap();
}

#[test]
fn plans_no_solver_runs_are_left_out_when_all_are_prepared() {
    let _window = one_window();
    let never = "Fake=never runs";
    let (mut h, dir) = unprepared("early-all", &[("04", never), ("06", never)]);
    shows(&h, "No solver of the engine can run 2 of the plans");
    shows(&h, "Create the files of 1 plan");
    press(&mut h, "Prepare those 2 all the same");
    shows(&h, "Create the files of 3 plans");
    press(&mut h, "Prepare those 2 all the same");
    press(&mut h, "Create the files of 1 plan");
    wait(&mut h, "files", |a| !a.make.working());
    // Plan 05 is the one the stand-in for HEC-RAS cannot do. The others were not tried.
    let failed: Vec<_> = h.state().make.failed.keys().cloned().collect();
    assert_eq!(failed, ["p05"]);
    let missing = |n: usize| {
        let plans = &h.state().project.as_ref().unwrap().plans;
        matches!(plans[n].input, Input::Missing { .. })
    };
    assert!(missing(3) && missing(5));
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_engine_without_the_early_check_is_not_asked() {
    let _window = one_window();
    let (mut h, dir) = unprepared("early-none", &[("04", "Fake=never runs")]);
    let Some(Job::Ready(Ok(about))) = &mut h.state_mut().about else {
        panic!("no description")
    };
    (about.early_check, about.follow_ras) = (false, false);
    h.state_mut().forget_early();
    select(&mut h, 3);
    let plan = h.state().plan().unwrap().clone();
    assert!(!h.state().early_waits(&plan) && h.state().early(&plan).is_none());
    shows(&h, "Create them");
    assert!(!h.state().can_follow(&plan));
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_run_can_follow_hec_ras_where_steps_do_not_converge() {
    let _window = one_window();
    let (prj, engine) = small_project("follow");
    let dir = prj.parent().unwrap().to_owned();
    // The first geometry has a 2D area, the second has none.
    let area = "Geom Title=Before\nStorage Area=Area ,1,1\nStorage Area Is2D=-1\n";
    std::fs::write(dir.join("M.g01"), area).unwrap();
    does(&dir, "02", "steps");
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let run = |h: &mut Harness<'static, App>| {
        press(h, "Run plan");
        wait(h, "start", |a| a.before.is_none());
        wait(h, "run", |a| !a.busy());
        // The stand-in's results can't be drawn. That is said a moment later, and moves what is below.
        wait(h, "word of its snapshot", |a| {
            a.notices.iter().any(|(_, t)| t.starts_with("Snapshot: "))
        });
        h.state_mut().notices.clear();
        h.state_mut().below = Some(Tab::Runs);
        h.run_steps(3);
        h.state().runs[0].clone()
    };
    let first = run(&mut h);
    assert!(!first.follows_ras());
    assert_eq!((first.steps_redone(), first.steps_not_converged()), (3, 0));
    shows(&h, "3 time steps did not converge and were taken again");

    press(&mut h, plans::FOLLOW);
    let second = run(&mut h);
    assert!(second.follows_ras());
    assert_eq!(
        (second.steps_redone(), second.steps_not_converged()),
        (0, 3)
    );
    picture(&mut h, "follow");
    shows(&h, "3 time steps did not converge and were kept");
    let named = results_panel::run_name(&second);
    assert!(named.ends_with(", as HEC-RAS steps)"), "{named}");
    // One that broke down before it had a folder is called by its plan.
    let mut lost = second.clone();
    lost.folder = PathBuf::new();
    let named = results_panel::run_name(&lost);
    assert!(named.starts_with(&lost.plan), "{named}");

    // An agent can set it for its own run, and is told how a run went.
    let without = StartRun {
        follow_hec_ras_exactly: Some(false),
        ..StartRun::default()
    };
    ask(&mut h, without).unwrap();
    assert!(!h.state().agent.ask.as_ref().unwrap().follow_ras);
    h.state_mut().agent.ask = None;
    ask(&mut h, StartRun::default()).unwrap();
    assert!(
        h.state().agent.ask.as_ref().unwrap().follow_ras,
        "as the window"
    );
    h.run_steps(3);
    assert_eq!(h.get_all_by_label(plans::FOLLOW).count(), 2, "it is shown");
    h.state_mut().agent.ask = None;
    let ctx = h.ctx.clone();
    let status = Command::RunStatus { run: None };
    let status = h.state_mut().perform(status, &ctx).unwrap().value;
    assert_eq!(status["latest"]["followed_hec_ras_exactly"], true);
    assert_eq!(status["latest"]["steps_kept_unconverged"], 3);

    // Steps can be left that do not converge in the smallest pieces either.
    does(&dir, "02", "steps left");
    press(&mut h, plans::FOLLOW);
    let left = run(&mut h);
    press(&mut h, plans::FOLLOW);
    assert_eq!((left.steps_redone(), left.steps_not_converged()), (2, 1));
    shows(&h, "2 time steps did not converge and were taken again");
    shows(&h, "1 time step did not converge and was kept, even in the");

    // The third plan has no 2D area.
    h.state_mut().ticked.clear();
    select(&mut h, 2);
    wait(&mut h, "assessment", checked);
    assert!(h.query_by_label(plans::FOLLOW).is_none());
    let third = run(&mut h);
    assert!(!third.follows_ras());
    let with = StartRun {
        follow_hec_ras_exactly: Some(true),
        ..StartRun::default()
    };
    assert!(ask(&mut h, with).unwrap_err().contains("2D areas"));
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A project can have hundreds of plans that are not prepared. HEC-RAS and the solvers need the
/// computer too.
#[test]
fn plans_are_looked_at_a_few_at_a_time_and_only_while_somebody_wants_to_know() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("early-many");
    let (text, plan) = (dir.join("M.prj"), dir.join("M.p04"));
    let (mut text, plan) = [text, plan]
        .map(|f| std::fs::read_to_string(f).unwrap())
        .into();
    for n in 10..20 {
        std::fs::write(
            dir.join(format!("M.p{n}")),
            plan.replace("04", &n.to_string()),
        )
        .unwrap();
        text += &format!("Plan File=p{n}\n");
    }
    std::fs::write(dir.join("M.prj"), text).unwrap();
    let noting = dir.join(format!("noting{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&app.engine.as_ref().unwrap().exe, &noting).unwrap();
    app.engine = Some(Engine::new(noting.clone()));
    let looks = || std::fs::read_to_string(dir.join("looks.txt")).unwrap_or_default();
    let early = || looks().lines().filter(|l| l.ends_with(" early")).count();

    // Others look at plans, as many as may.
    let line = &turns::LOOKS;
    let count = Arc::new(());
    let held = (0..line.at_once).map(|_| line.turn(false, &Arc::downgrade(&count)).unwrap());
    let held: Vec<_> = held.collect();
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    wait(&mut h, "engine", |a| a.description().is_some());
    h.run_steps(5);
    assert_eq!(h.state().early_going(), line.at_once);
    // Without an engine nobody can be asked again.
    h.state_mut().engine = None;
    h.state_mut().forget_early();
    drop(held);
    std::thread::sleep(Duration::from_millis(300));
    h.run_steps(2);
    assert_eq!(
        early(),
        0,
        "a plan nobody wants to know about was looked at"
    );

    h.state_mut().engine = Some(Engine::new(noting));
    looked(&mut h);
    assert_eq!(early(), 13, "each of them once");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

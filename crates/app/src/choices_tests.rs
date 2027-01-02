//! What was chosen in the window is there again at the next start.

use super::before_tests::hinted;
use super::tests::*;
use super::*;
use eframe::egui::{Key as K, Role, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ras_gui_core::commands::{Command, StartRun};
use ras_gui_core::native::Tools;
use ras_gui_core::turns;
use serde_json::Value;
use std::sync::mpsc::Sender;

fn saved(dir: &Path) -> Settings {
    settings::load_from(Some(dir.join("choices")))
}

fn save(dir: &Path, text: &str) {
    let own = dir.join("choices/ras-commander-desktop");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("settings.json"), text).unwrap();
}

/// The next start of the program, with the choices that are kept in the folder.
fn start(dir: &Path, (engine, tools): &(Engine, Tools)) -> Harness<'static, App> {
    let mut app = App::new(saved(dir));
    app.engine = Some(engine.clone());
    app.make.tools = Some(Job::Ready(tools.clone()));
    app.hold_maps = true;
    let mut h = harness(app);
    h.run_steps(3);
    h
}

fn opens(h: &mut Harness<'static, App>, dir: &Path) {
    let ctx = h.ctx.clone();
    h.state_mut().open_project(&dir.join("M.prj"), &ctx);
    wait(h, "project", |a| a.opening.is_none());
    wait(h, "assessment", checked);
}

/// The project, where only the plans of the first geometry have a 2D area, and what runs plans.
fn with_2d(name: &str) -> ((Engine, Tools), PathBuf) {
    let (mut app, dir) = with_hec_ras(name);
    std::fs::write(dir.join("M.g01"), "Geom Title=A\nStorage Area Is2D=-1\n").unwrap();
    let Some(Job::Ready(tools)) = app.make.tools.take() else {
        panic!("no tools")
    };
    ((app.engine.clone().unwrap(), tools), dir)
}

/// Types a number into its field.
fn number(h: &mut Harness<'static, App>, field: &str, n: usize) {
    h.get_by_role_and_label(Role::SpinButton, field).focus();
    h.run_steps(2);
    h.event(egui::Event::Text(n.to_string()));
    h.run_steps(2);
    h.key_press(K::Enter);
    h.run_steps(2);
}

#[test]
fn what_was_chosen_is_there_at_the_next_start() {
    let _window = one_window();
    let (runs, dir) = with_2d("choices");
    let mut h = start(&dir, &runs);
    opens(&mut h, &dir);
    let nothing = settings::Choices::default();
    assert_eq!(h.state().settings.choices, nothing, "nothing was chosen");
    // An engine that is too old to say what it can do keeps the choice too.
    let about = h.state_mut().about.replace(Job::Ready(Err("old".into())));
    pick(&mut h, "Pure Rust", &hinted(Solver::Amg));
    h.state_mut().about = about;
    h.run_steps(2);
    pick(&mut h, "as 6.6", "HEC-RAS 7.0.2");
    press(&mut h, plans::FOLLOW);
    number(&mut h, "At once", 1);
    // More than the next start would take is not offered.
    number(&mut h, "Threads each", 64);
    let most = plans::cores().min(64);
    assert_eq!(h.state().threads, most);
    let two = most.min(2);
    number(&mut h, "Threads each", two);
    press(&mut h, "Layers");
    press(&mut h, "Plan");
    // The program takes another solver for a plan without a 2D area. Nobody chose that.
    let ctx = h.ctx.clone();
    h.state_mut().select(2, &ctx);
    h.run_steps(3);
    assert_eq!(h.state().solver, Solver::Faer);
    h.get_by_label_contains(
        "The chosen solver Multigrid can't be used: Only for 2D flow areas. Pure Rust takes",
    );
    drop(h);

    let mut h = start(&dir, &runs);
    opens(&mut h, &dir);
    let a = h.state();
    assert_eq!((a.solver, a.version), (Solver::Amg, Some(Version::V70)));
    assert_eq!((a.follow_ras, a.at_once, a.threads), (true, 1, two));
    assert!(!a.plan_panel && !a.layer_panel && !a.hec_ras);
    picture(&mut h, "started again");
    // Taken by a person, what the program took for the other plan is a choice.
    h.state_mut().select(2, &ctx);
    press(&mut h, "Plan");
    // The answer of the engine moves what is below it.
    wait(&mut h, "assessment", checked);
    h.run_steps(2);
    press(&mut h, "Solvers");
    h.run_steps(20);
    h.get_by_role_and_label(Role::RadioButton, "Pure Rust")
        .click_accesskit();
    h.run_steps(3);
    h.state_mut().select(1, &ctx);
    h.run_steps(2);
    assert_eq!(h.state().solver, Solver::Faer);
    drop(h);
    let kept = saved(&dir).choices;
    assert_eq!((kept.solver(), kept.no_plan), (Some(Solver::Faer), false));
    remove(&dir);
}

/// What an agent is told of the window.
fn told(h: &mut Harness<'static, App>) -> Value {
    let ctx = h.ctx.clone();
    let state = h.state_mut().perform(Command::ProjectState, &ctx);
    state.unwrap().value
}

/// An agent asks for a run.
fn asks(h: &mut Harness<'static, App>, plan: &str, solver: Option<&str>) -> Result<Value, String> {
    asks_to_follow(h, plan, solver, None)
}

fn asks_to_follow(
    h: &mut Harness<'static, App>,
    plan: &str,
    solver: Option<&str>,
    follow: Option<bool>,
) -> Result<Value, String> {
    let ctx = h.ctx.clone();
    let run = StartRun {
        plan: Some(plan.into()),
        solver: solver.map(Into::into),
        follow_hec_ras_exactly: follow,
        ..StartRun::default()
    };
    let answer = h.state_mut().perform(Command::StartRun(run), &ctx);
    h.run_steps(3);
    answer.map(|a| a.value)
}

fn enabled(h: &Harness<'static, App>, button: &str) -> bool {
    !h.get_by_label(button).accesskit_node().is_disabled()
}

/// Whether the agent's question can be answered with yes, after some time for the engine to look.
fn can_allow(h: &mut Harness<'static, App>) -> bool {
    let end = Instant::now() + Duration::from_secs(20);
    while !enabled(h, "Allow this run") && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    enabled(h, "Allow this run")
}

/// Picks something in a list with the keyboard only, after a change of mind.
fn pick_by_keys(h: &mut Harness<'static, App>, list: &str, item: &str, step: K) {
    // What lies under a question takes the keyboard only some frames after it is gone.
    h.run_steps(3);
    for end in [K::Escape, K::Enter] {
        h.get(list_that_shows(list)).focus();
        h.run_steps(2);
        h.key_press(K::Enter);
        h.run_steps(3);
        assert!(egui::Popup::is_any_open(&h.ctx), "{list} does not open");
        for _ in 0..12 {
            if h.get_all_by_label(item).any(|n| n.is_focused()) {
                break;
            }
            h.key_press(step);
            h.run_steps(2);
        }
        let there = h.get_all_by_label(item).any(|n| n.is_focused());
        assert!(there, "{item} is not reached");
        h.key_press(end);
        h.run_steps(3);
        assert!(!egui::Popup::is_any_open(&h.ctx), "{list} stays open");
        assert_eq!(h.query(list_that_shows(list)).is_some(), end == K::Escape);
    }
}

/// Nothing starts, and everything that could start it says why.
fn nothing_runs(h: &mut Harness<'static, App>, why: &str) {
    for button in ["Run, Compute", "Run 1 ticked plan"] {
        assert!(!enabled(h, button), "{button}, {why}");
    }
    let (tone, word, hint) = h.state().engine_state(SIZE[0]);
    assert!(tone == Tone::Bad && hint.contains(why), "{word}: {hint}");
    assert!(h.query_all_by_label_contains(why).count() > 0, "{why}");
    // The page of the plan and its line in the list. No plan is said to be ready.
    h.get_by_label("Choose again");
    assert!(h.query_all_by_label_contains(" Choose again").count() > 0);
    assert_eq!(h.query_all_by_label_contains(" Ready").count(), 0);
    let refusal = asks(h, "p02", None).unwrap_err();
    assert!(refusal.contains(why), "{refusal}");
}

#[test]
fn a_kept_choice_that_nobody_knows_stops_every_run_until_there_is_another() {
    let _window = one_window();
    let (runs, dir) = with_2d("choices gone");
    let nearest = "Nearest to each plan's version";
    let faer = hinted(Solver::Faer);
    let v66 = Some(vec![Version::V66]);
    // What is saved, the versions the engine offers, what is said, the list and what is picked there.
    let cases = [
        (
            "solver",
            "future",
            None,
            "saved solver future",
            "future",
            &*faer,
        ),
        (
            "solve_as",
            "9.9",
            None,
            "version 9.9 is not",
            "as 9.9",
            nearest,
        ),
        (
            "solve_as",
            "7.0",
            Some(vec![]),
            "not offer HEC-RAS version 7.0.2",
            "as 7.0.2",
            nearest,
        ),
        (
            "solve_as",
            "7.0",
            v66,
            "not offer HEC-RAS version 7.0.2",
            "as 7.0.2",
            "HEC-RAS 6.6",
        ),
    ];
    for (n, (field, name, offered, says, list, other)) in cases.into_iter().enumerate() {
        for step in [None, Some(K::Tab), Some(K::ArrowDown)] {
            // A wrong number costs only itself.
            let odd = r#""python":"p.exe","threads":-3,"at_once":1e40,"window":[-1,"x"]"#;
            save(&dir, &format!(r#"{{"{field}":"{name}",{odd}}}"#));
            let mut h = start(&dir, &runs);
            assert_eq!(h.state().settings.python, Some("p.exe".into()));
            assert_eq!(h.state().threads, 1);
            opens(&mut h, &dir);
            if let (Some(all), Some(Job::Ready(Ok(about)))) = (&offered, &mut h.state_mut().about) {
                about.versions.clone_from(all);
            }
            h.run_steps(3);
            nothing_runs(&mut h, says);
            // No solver has refused the plan, so nobody is sent to HEC-RAS.
            assert!(h.query_by_label("Use HEC-RAS").is_none());
            let state = told(&mut h);
            let [solver, version] = [
                ("selected_solver", "selected_solver_unavailable_because"),
                ("solved_as_hec_ras", "solve_as_unavailable_because"),
            ]
            .map(|(what, why)| (state[what].is_null(), state[why].as_str()));
            let (own, rest) = match field {
                "solver" => (solver, version),
                _ => (version, solver),
            };
            assert!(own.0 && own.1.unwrap().contains(says), "{state}");
            assert!(!rest.0 && rest.1.is_none(), "{state}");
            if field == "solver" {
                // It is no obstacle to one that an agent names.
                asks(&mut h, "p02", Some("faer")).unwrap();
                assert!(can_allow(&mut h), "no answer with the question open");
                press(&mut h, "Decline");
            }
            // Another choice leaves it in the file.
            if step.is_none() {
                picture(&mut h, &format!("a kept choice that is not there, {n}"));
                press(&mut h, "Layers");
                wait(&mut h, "saving", |_| saved(&dir).choices.no_layers);
                let now = saved(&dir).choices;
                let now = if field == "solver" {
                    now.solver
                } else {
                    now.solve_as
                };
                assert_eq!(now.as_deref(), Some(name));
            }
            match step {
                None => pick(&mut h, list, other),
                Some(step) => pick_by_keys(&mut h, list, other, step),
            }
            assert!(enabled(&h, "Run, Compute") && enabled(&h, "Run 1 ticked plan"));
            assert_eq!(h.state().engine_state(SIZE[0]).0, Tone::Good);
            asks(&mut h, "p02", None).unwrap();
            assert!(can_allow(&mut h), "{name}: no answer after another choice");
            press(&mut h, "Decline");
            let app = h.state();
            let answer = app.answer(&app.key().unwrap(), app.solver);
            assert!(answer.is_some_and(|a| a.as_ref().is_ok_and(|a| a.supported)));
            // It is not on its way to the engine any more.
            super::early_tests::looked(&mut h);
        }
    }
    remove(&dir);
}

/// Something else can begin to use that folder while a look goes on.
#[test]
fn a_look_at_a_plan_leaves_the_folder_for_runs_alone() {
    let _window = one_window();
    let (runs, dir) = with_2d("look beside runs");
    let own = dir.join("fast-unsteady-runs");
    assert!(!own.exists());
    let count = std::sync::Arc::new(());
    let turn = |_| turns::LOOKS.turn(false, &std::sync::Arc::downgrade(&count));
    let held: Vec<_> = (0..turns::LOOKS.at_once).map(turn).collect();
    let mut h = start(&dir, &runs);
    let ctx = h.ctx.clone();
    h.state_mut().open_project(&dir.join("M.prj"), &ctx);
    wait(&mut h, "a look", |a| !a.checks.is_empty());
    std::thread::sleep(Duration::from_millis(300));
    std::fs::create_dir(&own).unwrap();
    drop(held);
    wait(&mut h, "assessment", checked);
    super::early_tests::looked(&mut h);
    assert!(own.is_dir());
    let names = std::fs::read_dir(&dir).unwrap();
    let mut names = names.map(|e| e.unwrap().file_name().into_string().unwrap());
    let look = names.find(|n| n.starts_with(ras_gui_core::stage::LOOK));
    assert_eq!(look, None);
    drop(h);
    remove(&dir);
}

/// A program that was ended in the middle of a look had the same number as this one.
#[test]
fn a_look_goes_round_folders_that_another_program_left() {
    let _window = one_window();
    // Make the leftovers before any window can start a look here.
    let (prj, engine) = small_project("look folders left");
    let dir = prj.parent().unwrap();
    std::fs::write(dir.join("M.g01"), "Geom Title=A\nStorage Area Is2D=-1\n").unwrap();
    let left = |n| {
        let name = format!("{}{}-{n}", ras_gui_core::stage::LOOK, std::process::id());
        dir.join(name)
    };
    for n in 0..20 {
        std::fs::create_dir(left(n)).unwrap();
    }
    let tools = stand_in_tools(&engine);
    let mut h = start(dir, &(engine, tools));
    opens(&mut h, dir);
    let app = h.state();
    for (solver, said) in app.answers(&app.key().unwrap()).unwrap() {
        assert!(said.is_ok(), "{solver:?}: {said:?}");
    }
    super::early_tests::looked(&mut h);
    drop(h);
    assert!((0..20).all(|n| left(n).is_dir()));
    assert!(!left(20).exists());
    remove(dir);
}

/// One after the other, with the keyboard only.
#[test]
fn a_solver_and_a_version_that_nobody_knows_can_both_be_replaced() {
    let _window = one_window();
    let (runs, dir) = with_2d("choices both gone");
    save(&dir, r#"{"solver":"future","solve_as":"9.9"}"#);
    let mut h = start(&dir, &runs);
    opens(&mut h, &dir);
    h.run_steps(3);
    nothing_runs(&mut h, "saved solver future");
    pick_by_keys(&mut h, "future", &hinted(Solver::Faer), K::Tab);
    nothing_runs(&mut h, "version 9.9 is not");
    let nearest = "Nearest to each plan's version";
    pick_by_keys(&mut h, "as 9.9", nearest, K::Tab);
    assert!(enabled(&h, "Run, Compute") && enabled(&h, "Run 1 ticked plan"));
    wait(&mut h, "the answer", |a| {
        let answer = a.answer(&a.key().unwrap(), a.solver);
        answer.is_some_and(|a| a.as_ref().is_ok_and(|a| a.supported))
    });
    super::early_tests::looked(&mut h);
    drop(h);
    remove(&dir);
}

/// Neither the solver that stands in for one run nor the yes to that run is kept.
#[test]
fn a_solver_that_is_not_here_any_more_stays_chosen_when_another_one_runs_a_plan() {
    let _window = one_window();
    let (runs, dir) = with_2d("choices not here");
    save(&dir, r#"{"solver":"mkl"}"#);
    let mut h = start(&dir, &runs);
    opens(&mut h, &dir);
    let says = "The chosen solver Intel MKL can't be used: Not in this engine build.";
    h.get_by_label_contains(says);
    let (tone, word, hint) = h.state().engine_state(SIZE[0]);
    assert!(tone == Tone::Bad && word.contains("Intel MKL"), "{word}");
    assert!(hint.contains("Not in this engine build"), "{hint}");
    let state = told(&mut h);
    let why = state["selected_solver_unavailable_because"].as_str();
    assert!(state["selected_solver"].is_null() && why.unwrap().contains("Intel MKL"));
    let refusal = asks(&mut h, "p02", None).unwrap_err();
    assert!(refusal.contains("Not in this engine build"), "{refusal}");
    let before = saved(&dir).choices;
    press(&mut h, "Run, Compute");
    wait(&mut h, "the question", |a| a.question().is_some());
    assert!(h.state().runs.is_empty() && h.state().running.is_empty());
    h.get_by_label("p02: can't run with the Intel MKL solver");
    press(&mut h, "Run 1 plan");
    wait(&mut h, "the run", |a| !a.busy() && !a.runs.is_empty());
    assert_eq!(h.state().runs[0].asked(), Some("faer"));
    assert_eq!(h.state().solver, Solver::Mkl);
    h.get_by_label_contains(says);
    super::early_tests::looked(&mut h);
    drop(h);
    let now = saved(&dir).choices;
    assert_eq!((now.solver.as_deref(), &now), (Some("mkl"), &before));
    remove(&dir);
}

#[test]
fn a_kept_hec_ras_that_is_not_installed_is_named_and_each_plans_own_is_a_way_out() {
    let _window = one_window();
    let (runs, dir) = with_2d("choices native");
    for step in [None, Some(K::ArrowDown)] {
        // What the engine is to do is no obstacle to HEC-RAS.
        save(
            &dir,
            r#"{"hec_ras":true,"hec_ras_version":"5.0.7","solver":"future","solve_as":"9.9"}"#,
        );
        let mut h = start(&dir, &runs);
        opens(&mut h, &dir);
        h.run_steps(3);
        let (tone, _, why) = h.state().engine_state(SIZE[0]);
        assert!(tone == Tone::Bad && !enabled(&h, "Run, Compute"));
        assert!(why.contains("5.0.7 is not found any more"), "{why}");
        // All plans have the same version, and still this is offered.
        let (list, other) = ("5.0.7, not found", "Each plan's version");
        match step {
            None => pick(&mut h, list, other),
            Some(step) => pick_by_keys(&mut h, list, other, step),
        }
        assert!(enabled(&h, "Run, Compute"));
        h.get(list_that_shows("6.4.1"));
        super::early_tests::looked(&mut h);
        drop(h);
        let now = saved(&dir).choices;
        assert_eq!((now.hec_ras, now.hec_ras_version), (true, None));
        assert_eq!(now.solver.as_deref(), Some("future"));
    }
    remove(&dir);
}

#[test]
fn an_agent_that_names_no_solver_gets_the_one_the_window_shows_for_that_plan() {
    let _window = one_window();
    let (runs, dir) = with_2d("choices agent");
    let mut h = start(&dir, &runs);
    opens(&mut h, &dir);
    let agree = |h: &mut Harness<'static, App>, plan: &str, solver: Solver, named: bool| {
        let shown = if named { h.state().solver } else { solver };
        assert_eq!(h.state().plan().unwrap().number, plan);
        assert_eq!(h.state().solver, shown, "{plan}");
        h.get_by_label(&format!("Solver: {}, threads: 1", solver.label()));
        assert!(can_allow(h), "{plan}: {solver:?}");
        let state = told(h);
        assert_eq!(state["selected"], plan);
        assert_eq!(state["selected_solver"], shown.flag());
        press(h, "Decline");
    };
    pick(&mut h, "Pure Rust", &hinted(Solver::Amg));
    for (plan, solver) in [
        ("p03", Solver::Faer),
        ("p01", Solver::Amg),
        ("p03", Solver::Faer),
    ] {
        let answer = asks(&mut h, plan, None).unwrap();
        assert_eq!(answer["solver"], solver.flag(), "{plan}");
        agree(&mut h, plan, solver, false);
    }
    asks(&mut h, "p01", Some("faer")).unwrap();
    agree(&mut h, "p01", Solver::Faer, true);
    super::early_tests::looked(&mut h);
    drop(h);
    remove(&dir);
}

const NOT_YET: &str = "not now: The solver is still being looked at. Ask again in a moment.";

/// The start with these saved choices, where the engine says what it can do when it is told to.
fn waits_for_the_engine(
    (runs, dir): &((Engine, Tools), PathBuf),
    text: &str,
) -> (Harness<'static, App>, Sender<Result<Description, String>>) {
    save(dir, text);
    let mut h = start(dir, runs);
    let (says, hears) = channel();
    h.state_mut().about = Some(Job::Working(hears));
    let ctx = h.ctx.clone();
    h.state_mut().open_project(&dir.join("M.prj"), &ctx);
    wait(&mut h, "project", |a| a.opening.is_none());
    h.run_steps(3);
    (h, says)
}

/// What an agent is told, what the person is asked and what runs are the same.
#[test]
fn an_agent_that_asks_before_the_engine_has_answered_asks_again_and_gets_what_it_is_told() {
    let _window = one_window();
    let all = with_2d("choices early");
    let (multigrid, rust) = (
        r#"{"follow_hec_ras":true,"solver":"amg"}"#,
        r#"{"follow_hec_ras":true,"solver":"faer"}"#,
    );
    // What is saved, the plan that is selected, the one that is asked for with what it says of Follow
    // HEC-RAS exactly, and what comes of it. The third plan has no 2D area.
    let cases = [
        (rust, 0, "p01", None, Solver::Faer, true),
        (rust, 0, "p01", Some(false), Solver::Faer, false),
        (multigrid, 2, "p03", None, Solver::Faer, false),
        (multigrid, 2, "p01", None, Solver::Amg, true),
        (multigrid, 0, "p03", None, Solver::Faer, false),
    ];
    for (n, (text, selected, plan, wish, solver, follows)) in cases.into_iter().enumerate() {
        let (mut h, says) = waits_for_the_engine(&all, text);
        let ctx = h.ctx.clone();
        h.state_mut().select(selected, &ctx);
        let early = asks_to_follow(&mut h, plan, None, wish);
        assert_eq!(early, Err(NOT_YET.into()), "{n}");
        assert!(h.state().agent.ask.is_none() && h.state().selected == selected);
        says.send(all.0.0.describe()).unwrap();
        wait(&mut h, "assessment", checked);

        let told = asks_to_follow(&mut h, plan, None, wish).unwrap();
        assert_eq!(told["solver"], solver.flag(), "{n}");
        assert_eq!(h.state().plan().unwrap().number, plan);
        h.get_by_label(&format!("Solver: {}, threads: 1", solver.label()));
        let ask = h.state().agent.ask.as_ref().unwrap();
        assert_eq!((ask.solver, ask.follow_ras), (solver, follows), "{n}");
        assert!(can_allow(&mut h), "{n}");
        picture(&mut h, &format!("asked again at the start, {n}"));
        press(&mut h, "Allow this run");
        wait(&mut h, "the run", |a| !a.busy() && a.runs.len() > n);
        let run = &h.state().runs[0];
        let follow = run.arguments.iter().any(|a| a == "--follow-ras-exactly");
        assert_eq!((run.status, &*run.plan), (Status::Written, plan), "{n}");
        assert_eq!(run.asked(), Some(solver.flag()), "{n}");
        assert_eq!(follow, follows, "{n}: {:?}", run.arguments);
        super::early_tests::looked(&mut h);
    }
    remove(&all.1);
}

#[test]
fn an_agent_hears_why_the_engine_says_nothing() {
    let _window = one_window();
    let all = with_2d("choices silent");
    let (mut h, says) = waits_for_the_engine(&all, "{}");
    assert_eq!(asks(&mut h, "p01", Some("faer")), Err(NOT_YET.into()));
    // What is wrong with the request itself needs no engine.
    let wrong = asks(&mut h, "p01", Some("fare")).unwrap_err();
    assert!(wrong.contains("no solver named fare"), "{wrong}");
    let wrong = asks(&mut h, "p77", None).unwrap_err();
    assert!(wrong.contains("no plan p77"), "{wrong}");
    says.send(Err("it is blocked".into())).unwrap();
    h.run_steps(3);
    let why = asks(&mut h, "p01", Some("faer")).unwrap_err();
    assert!(why.ends_with("it is blocked"), "{why}");
    h.state_mut().engine = None;
    h.state_mut().about = None;
    let why = asks(&mut h, "p01", None).unwrap_err();
    assert!(why.contains("was not found"), "{why}");
    assert!(h.state().agent.ask.is_none());
    drop(h);
    remove(&all.1);
}

/// HEC-RAS itself needs nothing of the engine.
#[test]
fn hec_ras_runs_a_plan_while_the_engine_has_not_answered() {
    let _window = one_window();
    let all = with_2d("choices native early");
    let (mut h, says) = waits_for_the_engine(&all, r#"{"hec_ras":true,"solver":"amg"}"#);
    // A copy of the whole folder is made for HEC-RAS, and the notes of its run are beside the choices.
    h.state_mut().settings.file = None;
    assert!(enabled(&h, "Run, Compute"));
    press(&mut h, "Run, Compute");
    h.run_steps(4);
    super::steps_tests::ready_to_start(&mut h);
    press_to_start(&mut h, "Start job");
    assert!(
        h.state().before.is_none(),
        "the click did not start the job"
    );
    assert!(h.state().make.working(), "nothing was started");
    assert_eq!(asks(&mut h, "p01", None), Err(NOT_YET.into()));
    wait(&mut h, "HEC-RAS", |a| !a.make.working());
    picture(&mut h, "HEC-RAS before the engine");
    let app = h.state();
    assert!(app.make.failed.is_empty(), "{:?}", app.make.failed);
    assert!(app.description().is_none() && app.runs.is_empty());
    let project = app.project.as_ref().unwrap();
    let [run] = &project.hec_ras_runs[..] else {
        panic!("{:?}", project.hec_ras_runs)
    };
    assert_eq!((&*run.plan, run.status()), ("p02", Status::Written));
    says.send(all.0.0.describe()).unwrap();
    wait(&mut h, "assessment", checked);
    super::early_tests::looked(&mut h);
    drop(h);
    remove(&all.1);
}

/// The solver and whether HEC-RAS runs the plans are one choice: half of it from each window would be
/// something that nobody chose.
#[test]
fn what_runs_the_plans_is_kept_as_it_was_picked_last_in_any_window() {
    let _window = one_window();
    let (runs, dir) = with_2d("choices two windows");
    let (rust, multigrid) = (hinted(Solver::Faer), hinted(Solver::Amg));
    // What was saved, what another window picks then, what is picked here, and what is kept.
    let cases = [
        (("faer", false), ("faer", true), &*multigrid, ("amg", false)),
        // The same one again, where nothing changes in this window.
        (("faer", false), ("amg", true), &*rust, ("faer", false)),
        (
            ("faer", false),
            ("amg", false),
            plans::HEC_RAS,
            ("faer", true),
        ),
    ];
    for (n, (before, other, item, kept)) in cases.into_iter().enumerate() {
        let text = format!(r#"{{"solver":"{}","hec_ras":{}}}"#, before.0, before.1);
        save(&dir, &text);
        let mut h = start(&dir, &runs);
        opens(&mut h, &dir);
        let mut second = saved(&dir);
        second.choices.solver = Some(other.0.into());
        second.choices.hec_ras = other.1;
        second.choices.threads = Some(2);
        second.dark = true;
        second.save().unwrap();
        pick(&mut h, "Pure Rust", item);
        super::early_tests::looked(&mut h);
        drop(h);
        let now = saved(&dir);
        let both = (now.choices.solver.as_deref().unwrap(), now.choices.hec_ras);
        assert_eq!(both, kept, "{n}");
        // Only what was picked.
        assert_eq!((now.choices.threads, now.dark), (Some(2), true), "{n}");
        let again = start(&dir, &runs);
        let app = again.state();
        assert_eq!((app.solver.flag(), app.hec_ras), kept, "{n}");
    }
    remove(dir);
}

/// Windows, as far as the size of a window goes.
struct Desk {
    window: Vec2,
    least: Vec2,
}

impl Desk {
    fn frames(&mut self, h: &mut Harness<'static, App>, screen: [f32; 2], full: bool, seen: bool) {
        let border = vec2(0.0, 30.0);
        for _ in 0..5 {
            let window = if full {
                Vec2::from(screen) - border
            } else {
                self.window
            };
            let root = h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT);
            let v = root.unwrap();
            let of = |s| egui::Rect::from_min_size(egui::Pos2::ZERO, s);
            v.inner_rect = seen.then_some(of(window));
            v.outer_rect = seen.then_some(of(window + border));
            (v.monitor_size, v.maximized) = (Some(screen.into()), Some(full));
            h.step();
            for sent in &h.output().viewport_output[&egui::ViewportId::ROOT].commands {
                match *sent {
                    egui::ViewportCommand::MinInnerSize(least) => {
                        self.least = least;
                        self.window = self.window.max(least);
                    }
                    egui::ViewportCommand::InnerSize(size) => self.window = size.max(self.least),
                    _ => {}
                }
            }
        }
    }
}

#[test]
fn the_window_opens_as_large_as_it_was_and_not_larger_than_its_screen() {
    let _window = one_window();
    let (prj, engine) = small_project("window");
    let (dir, runs) = (prj.parent().unwrap(), (engine, Tools::default()));
    // One of 1920 by 1080 dots at 150 %, 200 % and 100 %. The bar of Windows takes 48 points of it.
    let (middle, small, large) = ([1280.0, 720.0], [960.0, 540.0], [1920.0, 1080.0]);
    let least = vec2(900.0, 560.0);
    // The size a person gives it, the screen, whether it fills that, its size then, and what is kept.
    let first = [
        (None, middle, false, [1280.0, 642.0], None),
        (
            Some([1000.0, 600.0]),
            middle,
            false,
            [1000.0, 600.0],
            Some([1000.0, 600.0]),
        ),
        // A person comes back to the size it was given.
        (
            Some([1280.0, 642.0]),
            middle,
            false,
            [1280.0, 642.0],
            Some([1280.0, 642.0]),
        ),
        (
            Some([1000.0, 600.0]),
            middle,
            false,
            [1000.0, 600.0],
            Some([1000.0, 600.0]),
        ),
        (None, small, false, [960.0, 462.0], Some([1000.0, 600.0])),
        (
            Some([940.0, 462.0]),
            small,
            false,
            [940.0, 462.0],
            Some([940.0, 462.0]),
        ),
        // Here there is room for the least size again.
        (None, large, false, [940.0, 560.0], Some([940.0, 462.0])),
        (
            Some([1300.0, 700.0]),
            large,
            false,
            [1300.0, 700.0],
            Some([1300.0, 700.0]),
        ),
        (None, large, true, [1300.0, 700.0], Some([1300.0, 700.0])),
    ];
    let mut h = start(dir, &runs);
    let opened = viewport(&saved(dir));
    let mut desk = Desk {
        window: opened.inner_size.unwrap(),
        least: opened.min_inner_size.unwrap_or(Vec2::ZERO),
    };
    for (n, &(given, screen, full, size, kept)) in first.iter().enumerate() {
        desk.window = given.map_or(desk.window, Vec2::from);
        desk.frames(&mut h, screen, full, true);
        assert_eq!(desk.window, Vec2::from(size), "{n}");
        assert!(desk.least.x <= least.x && desk.least.y <= least.y.min(screen[1] - 78.0));
        let now = &h.state().settings;
        assert_eq!((now.window, now.fills_screen), (kept, full), "{n}");
    }
    // One that is minimized has no size.
    desk.frames(&mut h, large, false, false);
    assert!(h.state().settings.fills_screen);
    drop(h);
    let next = viewport(&saved(dir));
    assert_eq!(next.inner_size, Some(vec2(1300.0, 700.0)));
    assert_eq!((next.maximized, next.position), (Some(true), None));
    // It fills a smaller screen, and then does not.
    let mut h = start(dir, &runs);
    desk.window = vec2(1300.0, 700.0);
    desk.frames(&mut h, middle, true, true);
    desk.frames(&mut h, middle, false, true);
    assert_eq!(desk.window, vec2(1280.0, 642.0));
    let now = &h.state().settings;
    assert_eq!(
        (now.window, now.fills_screen),
        (Some([1300.0, 700.0]), false)
    );
    drop(h);
    save(dir, r#"{"window":[-9,1],"threads":500}"#);
    let mut h = start(dir, &runs);
    assert_eq!(h.state().threads, plans::cores().min(64));
    desk.window = viewport(&saved(dir)).inner_size.unwrap();
    desk.frames(&mut h, large, false, true);
    assert_eq!((desk.window, desk.least), (least, least));
    drop(h);
    remove(dir);
}

#[test]
fn the_end_of_the_program_waits_8_seconds_at_most_for_another_window_that_saves() {
    let (prj, _) = small_project("end");
    let dir = prj.parent().unwrap();
    save(dir, "{}");
    let mut app = App::new(saved(dir));
    let file = app.settings.file.clone().unwrap();
    let lock = std::fs::File::create(file.with_extension("lock")).unwrap();
    lock.lock().unwrap();
    app.settings.dark = true;
    app.save_settings(&egui::Context::default());
    let start = Instant::now();
    drop(app);
    let waited = start.elapsed().as_secs_f32();
    assert!((7.0..8.5).contains(&waited), "{waited} s");
    assert!(!saved(dir).dark);
    drop(lock);
    // It is still written when the other window lets go in time.
    let end = Instant::now() + Duration::from_secs(20);
    while !saved(dir).dark {
        assert!(Instant::now() < end, "it was not saved");
        std::thread::sleep(Duration::from_millis(20));
    }
    remove(dir);
}

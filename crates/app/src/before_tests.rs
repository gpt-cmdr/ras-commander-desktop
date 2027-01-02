//! The question before a run: what it says of each plan, what the button does, and that both agree.

use super::before::{With, first_reason};
use super::checks::OFFERED;
use super::forced_end_tests::{reading, record};
use super::frame_tests::{computed, pair};
use super::runs_tests::{choose, leading};
use super::small_window_tests::sized;
use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT as _, Queryable as _};
use ras_gui_core::commands::{Command, StartRun};
use ras_gui_core::native::{Release, Tools};
use ras_gui_core::turns;

/// The folder of a project whose plans are all 2D and do as told. Of one that HEC-RAS 6.4.1
/// preprocessed, `6.4.1` comes first.
fn project(name: &str, plans: &[(&str, &str)]) -> (App, PathBuf) {
    let (mut app, dir) = with_hec_ras(name);
    for (geometry, title) in [("M.g01", "Before"), ("M.g02", "After")] {
        let text = format!("Geom Title={title}\nStorage Area Is2D=-1\n");
        std::fs::write(dir.join(geometry), text).unwrap();
    }
    for plan in ["01", "02", "03"] {
        does(&dir, plan, "ok");
    }
    for (plan, what) in plans {
        let old = what.strip_prefix("6.4.1 ");
        does(&dir, plan, old.unwrap_or(what));
        let boundary = format!("M.b{plan}");
        std::fs::write(dir.join(&boundary), prepared::boundary(plan)).unwrap();
        if old.is_some() {
            for file in [format!("M.p{plan}.tmp.hdf"), boundary, "M.x02".into()] {
                let mut bytes = std::fs::read(dir.join(&file)).unwrap();
                if let Some(at) = bytes.windows(10).position(|w| w == b"RAS 6.6 Se") {
                    bytes[at..at + 10].copy_from_slice(b"RAS 6.4.1 ");
                    std::fs::write(dir.join(&file), bytes).unwrap();
                }
            }
        }
    }
    // On a computer with a graphics card, and with mkl as the engine's default.
    let gpu = dir.join(format!("gpu{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&app.engine.as_ref().unwrap().exe, &gpu).unwrap();
    app.engine = Some(Engine::new(gpu));
    app.about = None;
    open(&mut app, &dir.join("M.prj"));
    (app, dir)
}

/// The window on such a project, with the solver on the card chosen.
fn window(name: &str, plans: &[(&str, &str)]) -> (Harness<'static, App>, PathBuf) {
    let (app, dir) = project(name, plans);
    let mut h = harness(app);
    on_the_card(&mut h);
    (h, dir)
}

fn on_the_card(h: &mut Harness<'static, App>) {
    wait(h, "assessment", checked);
    wait(h, "map", |a| a.map_job.is_none());
    chosen(h, Chosen::Solver(Solver::GpuAmg));
    h.run_steps(3);
    assert_eq!(h.state().solver, Solver::GpuAmg);
}

fn end(mut h: Harness<'static, App>, dir: &Path) {
    // Windows does not remove a program that still looks at a plan.
    super::early_tests::looked(&mut h);
    drop(h);
    remove(dir);
}

/// Waits for the question. Fails when the runs start without one.
fn question(h: &mut Harness<'static, App>) {
    wait(h, "the question", |a| {
        a.question().is_some() || a.before.is_none() && a.later.is_empty()
    });
    assert!(h.state().question().is_some(), "nothing was asked");
}

/// Asks to run these plans, up to the question.
fn ask(h: &mut Harness<'static, App>, plans: &[&str]) {
    // What the engine says of other plans comes above the button and moves it.
    super::early_tests::looked(h);
    h.state_mut().ticked = plans.iter().map(|p| (*p).to_owned()).collect();
    h.run_steps(2);
    let s = if plans.len() == 1 { "" } else { "s" };
    press(h, &format!("Run {} ticked plan{s}", plans.len()));
    question(h);
}

/// Each new run's plan, solver and permission, once none is left.
fn ran_since(h: &mut Harness<'static, App>, before: usize) -> Vec<(String, String, bool)> {
    wait(h, "runs", |a| {
        a.before.is_none() && a.later.is_empty() && !a.make.working() && !a.busy()
    });
    let runs = &h.state().runs;
    let new = runs[..runs.len() - before].iter().map(|r| {
        assert_eq!(r.status, Status::Written, "{:?}", r.message);
        let allowed = r.arguments.iter().any(|a| a == "plan.breach");
        (r.plan.clone(), r.asked().unwrap().to_owned(), allowed)
    });
    let mut new: Vec<_> = new.collect();
    new.sort();
    new
}

/// Presses the button, and returns what ran.
fn run(h: &mut Harness<'static, App>, button: &str) -> Vec<(String, String, bool)> {
    let before = h.state().runs.len();
    press(h, button);
    ran_since(h, before)
}

fn ran(plan: &str, solver: &str, allowed: bool) -> (String, String, bool) {
    (plan.into(), solver.into(), allowed)
}

/// A solver in a list, as a screen reader says it.
pub(super) fn hinted(solver: Solver) -> String {
    format!("{} {}", solver.label(), solver.hint())
}

/// Writes other contents of the same size and time.
fn replace(dir: &Path, plan: &str, was: &str, now: &str) {
    let file = dir.join(format!("M.p{plan}.tmp.hdf"));
    let about = || std::fs::metadata(&file).unwrap();
    let before = about();
    does(dir, plan, &format!("{now:<0$}", was.len()));
    let opened = std::fs::File::options().write(true).open(&file).unwrap();
    opened.set_modified(before.modified().unwrap()).unwrap();
    drop(opened);
    let same = (about().len(), about().modified().unwrap());
    assert_eq!(same, (before.len(), before.modified().unwrap()));
}

fn none(h: &Harness<'static, App>, words: &str) {
    assert_eq!(h.query_all_by_label_contains(words).count(), 0, "{words}");
}

#[test]
fn what_the_graphics_card_cannot_run_goes_to_faer_and_not_to_hec_ras() {
    let _window = one_window();
    let plans = [("01", "not on the gpu"), ("03", "not on the gpu")];
    let (mut h, dir) = window("not-on-gpu", &plans);
    let default = h.state().description().unwrap().default_solver();
    assert_eq!(default, Some(Solver::Mkl));
    ask(&mut h, &["p01", "p02", "p03"]);
    h.get_by_label("Run 3 plans?");
    h.get_by_label("p01, p03: can't run with the GPU-assisted solver");
    h.get_by_label("p02: ready with the GPU-assisted solver as 6.6");
    h.get_by_label("Run them with");
    none(&h, "results may differ");
    none(&h, "Compared with HEC-RAS");
    picture(&mut h, "question 1 another solver");
    // The reason is there for whoever wants it, once for both.
    let reason = "A structure in this plan breaches";
    none(&h, reason);
    press(&mut h, "Why?");
    h.run_steps(20);
    assert_eq!(h.query_all_by_label_contains(reason).count(), 1);
    h.get_by_label(&format!("• {reason}. (p01, p03)"));
    h.get_by_label("plan.breach: breach (p01, p03)");
    h.get_by_label("p01  Small storm");
    picture(&mut h, "question 1 why");
    let all = [
        ran("p01", "faer", false),
        ran("p02", "gpu-amg", false),
        ran("p03", "faer", false),
    ];
    assert_eq!(run(&mut h, "Run 3 plans"), all);
    assert_eq!(h.state().solver, Solver::GpuAmg, "the choice changed");
    end(h, &dir);
}

/// The page of a plan that is open behind the question has nothing to do with it.
#[test]
fn the_question_keeps_what_was_picked_in_it() {
    let _window = one_window();
    let plans = [
        ("01", "not on the gpu"),
        ("02", "only amg"),
        ("03", "only amg"),
    ];
    let (mut h, dir) = window("only-amg", &plans);
    assert_eq!(h.state().plan().unwrap().number, "p02");
    ask(&mut h, &["p01", "p03"]);
    h.get(list_that_shows("Pure Rust, 1 of 2 plans"));
    h.get_by_label("p03: left out, can't run with the Pure Rust solver");
    h.get_by_label("Run 1 plan");
    h.run_steps(5);
    picture(&mut h, "question 2 one left out");
    pick(&mut h, "Pure Rust, 1 of 2 plans", &hinted(Solver::Amg));
    none(&h, ": left out");
    h.run_steps(5);
    let both = [ran("p01", "amg", false), ran("p03", "amg", false)];
    assert_eq!(run(&mut h, "Run 2 plans"), both);

    // The next question begins anew, and faer stays when it is picked again.
    ask(&mut h, &["p01"]);
    pick(&mut h, "Pure Rust", &hinted(Solver::Amg));
    pick(&mut h, "Multigrid", &hinted(Solver::Faer));
    h.run_steps(5);
    assert_eq!(run(&mut h, "Run 1 plan"), [ran("p01", "faer", false)]);
    end(h, &dir);
}

/// What the engine said of the plan counts, although it said so before the yes.
#[test]
fn a_run_that_needs_a_permission_is_known_to_report() {
    let _window = one_window();
    let (mut h, dir) = window("permission-reports", &[("01", "breach, told")]);
    ask(&mut h, &["p01"]);
    press(&mut h, "Run 1 plan");
    wait(&mut h, "the start", |a| a.before.is_none() && a.busy());
    let now = h.state().running[0].run.standing();
    assert_eq!(
        (now.reports, &*now.headline()),
        (Some(true), "Reading the model")
    );
    h.state_mut().stop_all();
    wait(&mut h, "stop", |a| !a.busy());
    drop(h);
    remove(&dir);
}

/// How far the results are off differs from solver to solver.
#[test]
fn a_permission_is_for_one_run_with_one_solver() {
    let _window = one_window();
    let (mut h, dir) = window("one-permission", &[("01", "breach")]);
    let off = |by: &str| {
        format!(
            "p01: results may differ from HEC-RAS. In tests on other models: a breach is up to {by} \
             ft off."
        )
    };
    let (cpu, card) = (off("0.10"), off("0.89"));
    ask(&mut h, &["p01"]);
    h.get_by_label("p01: needs your permission with the GPU-assisted solver");
    let faer = |h: &Harness<'static, App>| {
        assert!(h.state().question() == Some(With::Solver(Solver::Faer)));
    };
    faer(&h);
    h.get_by_label(&cpu);
    none(&h, "0.89");
    picture(&mut h, "question 3 a permission");
    assert_eq!(run(&mut h, "Run 1 plan"), [ran("p01", "faer", true)]);

    // The yes to faer is none to the card, and none to faer the next time.
    ask(&mut h, &["p01"]);
    pick(&mut h, "Pure Rust", &hinted(Solver::GpuAmg));
    h.get_by_label(&card);
    none(&h, "0.10");
    assert_eq!(run(&mut h, "Run 1 plan"), [ran("p01", "gpu-amg", true)]);
    chosen(&mut h, Chosen::Solver(Solver::Faer));
    ask(&mut h, &["p01"]);
    faer(&h);
    h.get_by_label(&cpu);
    press(&mut h, "Cancel");
    assert_eq!(h.state().runs.len(), 2);
    end(h, &dir);
}

/// The solver on the card would need a permission for what another one simply runs.
#[test]
fn no_permission_is_asked_for_where_another_solver_needs_none() {
    let _window = one_window();
    let (mut h, dir) = window("no-permission", &[("01", "breach on the gpu")]);
    ask(&mut h, &["p01"]);
    none(&h, "results may differ");
    assert_eq!(run(&mut h, "Run 1 plan"), [ran("p01", "faer", false)]);
    end(h, &dir);
}

#[test]
fn a_run_starts_only_with_the_files_the_question_was_about() {
    let _window = one_window();
    let was = "not on the gpu, breach";
    let (mut h, dir) = window("other-contents", &[("01", was)]);
    ask(&mut h, &["p01"]);
    replace(&dir, "01", was, "ok");
    press(&mut h, "Run 1 plan");
    let failed = |h: &mut Harness<'static, App>, n: usize, plan: &str| {
        wait(h, "the run to end", |a| a.runs.len() == n && !a.busy());
        let run = &h.state().runs[0];
        assert_eq!((&*run.plan, run.status), (plan, Status::Failed));
        let why = run.message.clone().unwrap();
        assert!(why.contains("changed after the engine looked"), "{why}");
        assert!(run.output.is_none());
    };
    failed(&mut h, 1, "p01");
    // It is looked at again for the next run, and now it simply runs on the card.
    assert_eq!(
        run(&mut h, "Run 1 ticked plan"),
        [ran("p01", "gpu-amg", false)]
    );

    // The same for one that waits for another to end.
    does(&dir, "01", "never ends");
    does(&dir, "03", "ok    ");
    read_again(&mut h);
    wait(&mut h, "assessment", checked);
    h.state_mut().at_once = 1;
    h.state_mut().ticked = ["p01", "p03"].map(Into::into).into();
    h.run_steps(2);
    press(&mut h, "Run 2 ticked plans");
    wait(&mut h, "one to run", |a| {
        a.running.len() == 1 && a.queue.len() == 1
    });
    replace(&dir, "03", "ok    ", "refuse");
    h.state().running[0].run.cancel();
    failed(&mut h, 4, "p03");
    // What was known before is not taken for the files that are there now.
    ask(&mut h, &["p03"]);
    h.get_by_label("p03: can't run with any solver");
    press(&mut h, "Cancel");
    end(h, &dir);
}

#[test]
fn a_project_read_again_starts_nothing_while_the_question_is_open() {
    let _window = one_window();
    let (mut h, dir) = window("no-yes", &[("01", "not on the gpu, breach")]);
    ask(&mut h, &["p01", "p02"]);
    h.get_by_label_contains("p01: results may differ");
    does(&dir, "01", "ok");
    read_again(&mut h);
    question(&mut h);
    assert!(h.state().runs.is_empty() && !h.state().busy());
    h.get_by_label("p01, p02: ready with the GPU-assisted solver as 6.6");
    none(&h, "results may differ");
    let both = [ran("p01", "gpu-amg", false), ran("p02", "gpu-amg", false)];
    assert_eq!(run(&mut h, "Run 2 plans"), both);
    end(h, &dir);
}

#[test]
fn a_run_keeps_the_solver_and_version_it_was_asked_for_with() {
    let _window = one_window();
    let (mut h, dir) = window("frozen", &[("01", "not on the gpu")]);
    let count = std::sync::Arc::new(());
    let turn = |_| {
        let wanted = std::sync::Arc::downgrade(&count);
        turns::LOOKS.turn(false, &wanted).unwrap()
    };
    let held: Vec<_> = (0..turns::LOOKS.at_once).map(turn).collect();
    h.state_mut().ticked = ["p01".to_owned()].into();
    h.run_steps(2);
    let off = |h: &Harness<'static, App>| {
        let list = h.get(list_that_shows("GPU-assisted"));
        list.accesskit_node().is_disabled()
    };
    assert!(!off(&h));
    press(&mut h, "Run 1 ticked plan");
    h.run_steps(2);
    assert!(h.state().question().is_none() && off(&h));
    // Whoever changes them all the same changes only what is run next.
    h.state_mut().solver = Solver::Amg;
    h.state_mut().version = Some(Version::V70);
    drop(held);
    question(&mut h);
    h.get_by_label("p01: can't run with the GPU-assisted solver");
    h.get_by_label("as 6.6");
    assert_eq!(run(&mut h, "Run 1 plan"), [ran("p01", "faer", false)]);
    let version = h.state().runs[0].solved_as();
    assert_eq!(version, Some(Version::V66));
    end(h, &dir);
}

#[test]
fn a_check_that_failed_or_is_not_over_is_no_refusal() {
    let _window = one_window();
    let plans = [("01", "error on the gpu"), ("03", "error with faer")];
    let (mut h, dir) = window("no-refusal", &plans);
    let page = |h: &mut Harness<'static, App>, plan: usize, row: &str| {
        choose(h, plan);
        wait(h, "assessment", checked);
        h.run_steps(3);
        h.get_by_label(row);
        none(h, "Can't run");
        none(h, "HEC-RAS can run it");
        assert_eq!(leading(h), ["Run, Compute"]);
    };
    page(&mut h, 0, "Small storm Could not be checked");
    page(&mut h, 2, "Large storm after Not with GPU-assisted");

    ask(&mut h, &["p01", "p03"]);
    h.get_by_label("p01: could not be checked with the GPU-assisted solver");
    h.get_by_label("p03: can't run with the GPU-assisted solver");
    h.get_by_label("p03: left out, could not be checked with the Pure Rust solver");
    none(&h, "any solver");
    picture(&mut h, "question a failed check");
    assert_eq!(run(&mut h, "Run 1 plan"), [ran("p01", "faer", false)]);

    // While only the chosen solver has answered, nothing points to HEC-RAS.
    does(&dir, "02", "refuse");
    read_again(&mut h);
    wait(&mut h, "assessment", checked);
    h.state_mut().ticked = ["p02".to_owned()].into();
    wait(&mut h, "the ticked plan", |a| {
        let p02 = |k: &Key| k.input.ends_with("M.p02.tmp.hdf");
        let mut looks = a.looks.iter();
        looks.any(|((k, _), l)| p02(k) && l.job.ready().is_some())
    });
    let count = std::sync::Arc::new(());
    let turn = |_| {
        let wanted = std::sync::Arc::downgrade(&count);
        turns::LOOKS.turn(false, &wanted).unwrap()
    };
    let held: Vec<_> = (0..turns::LOOKS.at_once).map(turn).collect();
    choose(&mut h, 1);
    h.run_steps(3);
    h.get_by_label("Large storm Not with GPU-assisted");
    none(&h, "HEC-RAS can run it");
    assert_eq!(leading(&mut h), ["Run, Compute"]);
    drop(held);
    wait(&mut h, "assessment", checked);
    h.run_steps(3);
    h.get_by_label("Large storm Can't run");
    assert_eq!(leading(&mut h), ["Use HEC-RAS"]);
    end(h, &dir);
}

#[test]
fn plans_with_and_without_2d_areas_can_be_run_together() {
    let _window = one_window();
    let (mut h, dir) = window("mixed", &[]);
    std::fs::write(dir.join("M.g01"), "Geom Title=Before\n").unwrap();
    choose(&mut h, 2);
    read_again(&mut h);
    on_the_card(&mut h);
    ask(&mut h, &["p01", "p03"]);
    h.get_by_label("p01: can't run with the GPU-assisted solver");
    h.get_by_label("p03: ready with the GPU-assisted solver as 6.6");
    press(&mut h, "Why?");
    h.run_steps(20);
    h.get_by_label("• Only for 2D flow areas (p01)");
    let both = [ran("p01", "faer", false), ran("p03", "gpu-amg", false)];
    assert_eq!(run(&mut h, "Run 2 plans"), both);
    end(h, &dir);
}

#[test]
fn what_no_solver_runs_is_offered_to_hec_ras() {
    let _window = one_window();
    let (app, dir) = project("only-hec-ras", &[("03", "refuse")]);
    let text = std::fs::read_to_string(dir.join("M.p03")).unwrap();
    std::fs::write(dir.join("M.p03"), text + "Then=refuse\n").unwrap();
    let mut h = harness(app);
    on_the_card(&mut h);
    ask(&mut h, &["p02", "p03"]);
    h.get_by_label("p03: can't run with any solver");
    h.get(list_that_shows("HEC-RAS 6.4.1"));
    none(&h, "results may differ");
    press(&mut h, "Keep the 2D mesh");
    picture(&mut h, "question 4 only HEC-RAS");
    let one = [ran("p02", "gpu-amg", false)];
    assert_eq!(run(&mut h, "Run 2 plans"), one);
    let plans = &h.state().project.as_ref().unwrap().plans;
    assert!(plans[2].native_results.is_some());
    assert_eq!(plans[2].result_mesh, Some(true));

    // Where HEC-RAS is not there either, the others can still be run.
    h.state_mut().make.tools = Some(Job::Ready(Tools::default()));
    ask(&mut h, &["p02", "p03"]);
    h.get_by_label("p03: left out. HEC-RAS is not installed on this computer.");
    assert_eq!(run(&mut h, "Run 1 plan"), one);
    end(h, &dir);
}

/// The version that is named is the one that runs, and one that was chosen and is gone is not replaced.
#[test]
fn the_question_names_the_hec_ras_that_runs() {
    let _window = one_window();
    let (app, dir) = project("which-hec-ras", &[("03", "refuse")]);
    let all = app.make.tools.as_ref().unwrap().ready().unwrap().clone();
    let mut h = harness(app);
    on_the_card(&mut h);
    // What Look again finds.
    let found = |h: &mut Harness<'static, App>, releases: usize| {
        h.state_mut().make.tools = Some(Job::Ready(Tools {
            releases: all.releases[..releases].to_vec(),
            ..all.clone()
        }));
        h.run_steps(3);
    };
    h.state_mut().make.release = Some("7.0.2".into());
    ask(&mut h, &["p02", "p03"]);
    h.get(list_that_shows("HEC-RAS 7.0.2"));
    none(&h, ": left out");
    found(&mut h, 2);
    h.get(list_that_shows("HEC-RAS 7.0.2, not found"));
    let why = "HEC-RAS 7.0.2 is not found any more. Choose another version.";
    h.get_by_label(&format!("p03: left out. {why}"));
    picture(&mut h, "question 4 a version that is gone");
    let p02 = [ran("p02", "gpu-amg", false)];
    assert_eq!(run(&mut h, "Run 1 plan"), p02);
    assert!(computed(&dir).is_empty(), "another version ran");
    ask(&mut h, &["p03"]);
    assert!(h.get_by_label("Run").accesskit_node().is_disabled());
    found(&mut h, 3);
    h.get(list_that_shows("HEC-RAS 7.0.2"));
    assert_eq!(run(&mut h, "Run 1 plan"), []);
    assert_eq!(computed(&dir), [pair("p03", "7.0.2")]);
    end(h, &dir);
}

/// The version that a plan is preprocessed as is picked in the question, so none is beside the button.
#[test]
fn no_version_is_beside_a_plan_that_is_preprocessed_first() {
    let _window = one_window();
    let (mut app, dir) = project("beside", &[("03", "6.4.1 lacks a table")]);
    // The two plans of the other geometry.
    for file in ["M.x01", "M.b01", "M.p01.tmp.hdf", "M.b02", "M.p02.tmp.hdf"] {
        let mut bytes = std::fs::read(dir.join(file)).unwrap();
        let at = bytes.windows(7).position(|w| w == b"RAS 6.6").unwrap();
        bytes[at..at + 7].copy_from_slice(b"RAS 7.0");
        std::fs::write(dir.join(file), bytes).unwrap();
    }
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    on_the_card(&mut h);
    h.state_mut().ticked = ["p01".into()].into();
    choose(&mut h, 2);
    wait(&mut h, "assessment", checked);
    h.run_steps(3);
    h.get(list_that_shows("as 7.0.2"));
    h.get_by_label("Large storm after Preprocessed with 6.4.1");
    assert!(h.query_by_label("as 6.6").is_none());
    end(h, &dir);
}

#[test]
fn engine_072_delegated_card_keeps_the_warning_and_threads() {
    let _window = one_window();
    let (mut h, dir) = window("delegated", &[("02", "delegated")]);
    assert_eq!(
        run(&mut h, "Run 1 ticked plan"),
        [ran("p02", "gpu-amg", false)]
    );
    // Keep the execution label on one line so its centre is over the text.
    h.set_size([1920.0, 1080.0].into());
    h.state_mut().below = Some(Tab::Runs);
    h.state_mut().enlarged = true;
    h.run_steps(10);
    h.get_by_label("2 threads");
    h.get_by_label(
        "One or more culvert barrels carry no water because both ends lie in the same cell.",
    );
    h.get_by_label("The engine reported a warning. (2)");
    h.get_by_label("The processor solved all 7 systems.")
        .hover();
    h.run_steps(35);
    h.get_by_label("All systems below threshold.");
    let detail = "Bank: culvert group Drain: barrel 1 begins and ends in the same cell, so it carries no water";
    none(&h, detail);
    press(&mut h, "Why?");
    h.run_steps(20);
    h.get_by_label(detail);
    picture(&mut h, "delegated warning");
    end(h, &dir);
}

/// A person reads names everywhere. The command-line word is under the pointer, and [`picture`] looks for
/// it in every picture.
#[test]
fn a_solver_has_one_name_in_the_whole_window() {
    let _window = one_window();
    let (mut h, dir) = window("names", &[]);
    h.get(list_that_shows("GPU-assisted")).click();
    h.run_steps(5);
    let item = hinted(Solver::GpuAmgVram);
    h.get_all_by_label(&item).last().unwrap().hover();
    h.run_steps(20);
    h.get_by_label(&Solver::GpuAmgVram.about());
    picture(&mut h, "names, under the pointer");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    h.get_by_label("Fast Unsteady Engine, GPU-assisted solver")
        .hover();
    h.run_steps(20);
    let about = Solver::GpuAmg.about();
    h.get_by_label_contains(&format!("Version 9.9.9\n{about}\n"));
    picture(&mut h, "names, the button at the top");
    press(&mut h, "Solvers");
    h.run_steps(20);
    for solver in Solver::ALL {
        let radio = By::new().role(egui::accesskit::Role::RadioButton);
        h.get(radio.label(solver.label()));
    }
    picture(&mut h, "names on the plan's page");
    assert_eq!(run(&mut h, "Run with all 5 solvers").len(), 5);
    h.state_mut().below = Some(Tab::Runs);
    h.run_steps(5);
    // The stand-in always reports the same solver.
    let mut names = h.state().runs.iter().map(results_panel::run_name);
    let title = names
        .find(|s| s.contains("(Pure Rust, asked for Full GPU"))
        .unwrap();
    h.get_by_label(&title);
    assert!(
        h.query_by_label("solver: Pure Rust, asked for Full GPU")
            .is_none()
    );
    picture(&mut h, "names in the runs");

    h.state_mut()
        .report(Notice::General, "p01 with gpu-amg".into());
    h.run_steps(5);
    assert_eq!(bare_words(&h), ["gpu-amg"]);
    end(h, &dir);
}

/// Every list has Pure Rust first and HEC-RAS last, and says in a few words what each solver is for.
#[test]
fn the_lists_of_solvers_say_what_each_is_for() {
    let _window = one_window();
    let (app, dir) = project("hints", &[("01", "not on the gpu"), ("03", "breach")]);
    let mut h = sized(app, [900.0, 560.0], 1.0);
    on_the_card(&mut h);
    let listed = |h: &mut Harness<'static, App>, shows: &str, solvers: &[Solver], last: &str| {
        h.get(list_that_shows(shows)).click();
        h.run_steps(5);
        let mut names: Vec<String> = solvers.iter().map(|s| hinted(*s)).collect();
        names.push(last.into());
        let mut above = 0.0;
        for name in names {
            let item = h.get_all_by_label(&name).last().unwrap().rect();
            let all = h.ctx.content_rect();
            assert!(all.contains_rect(item), "{name} is at {item:?}");
            assert!(item.top() > above, "{name} is not in its place");
            above = item.top();
        }
    };
    listed(&mut h, "GPU-assisted", &OFFERED, "HEC-RAS");
    picture(&mut h, "hints in the run bar");
    h.get_all_by_label(&hinted(Solver::GpuAmg))
        .last()
        .unwrap()
        .click();
    h.run_steps(3);
    ask(&mut h, &["p01"]);
    listed(&mut h, "Pure Rust", &OFFERED[..3], "HEC-RAS 6.4.1");
    picture(&mut h, "hints in the question");
    end(h, &dir);
}

/// Everything that says what runs and how is whole and on one line, with its number beside it.
#[test]
fn the_run_bar_is_whole_in_every_window() {
    let _window = one_window();
    let (app, dir) = project("run-bar", &[]);
    let whole = |h: &Harness<'static, App>, what: &str, words: &[&str]| {
        let texts = look::tests::texts(&h.output().shapes);
        let all = h.ctx.content_rect();
        for word in words {
            let on = texts.iter().filter(|(t, _)| t.galley.text() == *word);
            let on: Vec<_> = on.collect();
            assert!(!on.is_empty(), "{what}: no {word:?}");
            for (t, _) in on {
                let one = t.galley.rows.len() == 1 && !t.galley.elided;
                let place = t.galley.rect.translate(t.pos.to_vec2());
                assert!(
                    one && all.contains_rect(place),
                    "{what}: {word:?} {place:?}"
                );
            }
        }
    };
    let line = |h: &Harness<'static, App>, what: &str, words: &[&str]| {
        let at = |word: &&str| h.get_all_by_label(word).next().unwrap().rect();
        for pair in words.windows(2) {
            let (a, b) = (at(&pair[0]), at(&pair[1]));
            let beside = (a.center().y - b.center().y).abs() < 1.0 && a.right() <= b.left();
            assert!(beside, "{what}: {pair:?} at {a:?} and {b:?}");
        }
    };
    let sizes = [[900.0, 560.0], [1100.0, 700.0], [1366.0, 768.0]];
    let tools = app.make.tools.as_ref().unwrap().ready().unwrap().clone();
    let engine = app.engine.clone();
    drop(app);
    for (pixels, sizes) in [(1.0, &sizes[..]), (2.0, &sizes[..1])] {
        let mut app = App::new(Settings::default());
        app.make.tools = Some(Job::Ready(tools.clone()));
        app.engine = engine.clone();
        open(&mut app, &dir.join("M.prj"));
        let mut h = sized(app, sizes[0], pixels);
        on_the_card(&mut h);
        for dark in [false, true] {
            h.state_mut().settings.dark = dark;
            for size in sizes {
                h.set_size((*size).into());
                h.run_steps(6);
                let scale = if pixels == 2.0 { ", 200 %" } else { "" };
                let what = format!(
                    "{} wide{scale}{}",
                    size[0],
                    if dark { ", dark" } else { "" }
                );
                let words = [
                    "Run 1 ticked plan",
                    "All",
                    "None",
                    "GPU-assisted",
                    "as 6.6",
                    "At once",
                    "Threads each",
                    plans::FOLLOW,
                    "Compute",
                    "Run with all 5 solvers",
                ];
                whole(&h, &what, &words);
                let button = h.get_by_label("Run, Compute").rect();
                assert!(h.ctx.content_rect().contains_rect(button));
                line(&h, &what, &["Run 1 ticked plan", "Steps", "All", "None"]);
                // The word and its number.
                for word in ["At once", "Threads each"] {
                    let label = By::new().role(egui::accesskit::Role::Label).value(word);
                    let (label, number) = (h.get(label).rect(), h.get_by_label(word).rect());
                    let gap = number.left() - label.right();
                    let level = (label.center().y - number.center().y).abs() < 1.0;
                    assert!(level && (0.0..12.0).contains(&gap), "{what}: {word} {gap}");
                }
                picture(&mut h, &format!("run bar, {what}"));
                h.get(list_that_shows("GPU-assisted")).click();
                h.run_steps(5);
                let hints = OFFERED.map(|s| [s.label(), s.hint()]);
                whole(&h, &what, hints.as_flattened());
                picture(&mut h, &format!("run bar, {what}, solvers"));
                h.key_press(egui::Key::Escape);
                h.run_steps(3);
            }
        }
        super::early_tests::looked(&mut h);
    }
    remove(dir);
}

/// What is agreed to is beside the button, however small the window is and whatever is above it.
fn ask_in_the_smallest_window(app: App, pixels: f32, plans: &[String], name: &str) {
    let mut h = sized(app, [900.0, 560.0], pixels);
    on_the_card(&mut h);
    h.state_mut().ticked = plans.iter().cloned().collect();
    h.run_steps(2);
    press(&mut h, &format!("Run {} ticked plans", plans.len()));
    question(&mut h);
    for open in [false, true] {
        if open {
            h.get_all_by_label("Why?").last().unwrap().click();
            h.run_steps(20);
        }
        picture(&mut h, &format!("{name}{}", if open { " why" } else { "" }));
        let all = h.ctx.content_rect();
        let permission = h.get_by_label_contains("results may differ").rect();
        let cancel = h.get_by_label("Cancel").rect();
        let list = h
            .get(list_that_shows(&shown(h.state(), plans.len())))
            .rect();
        for rect in [list, permission, cancel] {
            assert!(all.contains_rect(rect), "{name}: {rect:?} in {all:?}");
        }
        assert!(list.bottom() <= permission.top(), "{name}");
        if open {
            let shapes = h.output().shapes.iter();
            let mut bars = shapes.filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect.width() < 9.0 => Some(r.rect),
                _ => None,
            });
            let at = |x: f32| (x - all.center().x).abs() < 290.0;
            // The list of the plans, behind the question, has one too.
            let above = |r: &egui::Rect| r.height() > 40.0 && r.bottom() <= list.top();
            let bar = bars.find(|r| above(r) && at(r.center().x));
            let bar = bar.expect("nothing to scroll with");
            assert!(!at(bar.center().x + 20.0), "{name}: scrolled at {bar:?}");
        }
        let gap = cancel.top() - permission.bottom();
        assert!((0.0..40.0).contains(&gap), "{name}: {gap} apart");
    }
    press(&mut h, "Cancel");
    h.run_steps(2);
    super::early_tests::looked(&mut h);
}

fn shown(app: &App, plans: usize) -> String {
    assert!(app.question() == Some(With::Solver(Solver::Faer)));
    let (some, all) = if plans == 3 { (1, 3) } else { (66, 99) };
    format!("Pure Rust, {some} of {all} plans")
}

/// The same project in a window of its own.
fn opened_again(dir: &Path) -> App {
    let mut app = App::new(Settings::default());
    app.make.tools = Some(Job::Ready(Tools::default()));
    let gpu = dir.join(format!("gpu{}", std::env::consts::EXE_SUFFIX));
    app.engine = Some(Engine::new(gpu));
    open(&mut app, &dir.join("M.prj"));
    app
}

const FEW: [(&str, &str); 3] = [
    ("01", "breach at length"),
    ("02", "only amg"),
    ("03", "refuse"),
];

#[test]
fn a_permission_is_in_view_in_the_smallest_window() {
    let _window = one_window();
    let (mut app, dir) = project("in-view", &FEW);
    let three = ["p01", "p02", "p03"].map(String::from);
    app.ticked.clear();
    ask_in_the_smallest_window(app, 1.0, &three, "question small");
    ask_in_the_smallest_window(opened_again(&dir), 2.0, &three, "question small 200");
    remove(dir);
}

#[test]
fn a_permission_is_in_view_with_99_plans_too() {
    let _window = one_window();
    let (_, dir) = project("in-view-99", &FEW);
    let mut listed = std::fs::read_to_string(dir.join("M.prj")).unwrap();
    let text = std::fs::read_to_string(dir.join("M.p02")).unwrap();
    let mut all = Vec::new();
    for n in 1..100 {
        let plan = format!("{n:02}");
        if n > 6 {
            listed += &format!("Plan File=p{plan}\n");
            std::fs::write(dir.join(format!("M.p{plan}")), &text).unwrap();
        }
        let what = ["breach", "not on the gpu", "only amg"][n % 3];
        does(&dir, &plan, what);
        let boundary = dir.join(format!("M.b{plan}"));
        std::fs::write(boundary, prepared::boundary(&plan)).unwrap();
        all.push(format!("p{plan}"));
    }
    std::fs::write(dir.join("M.prj"), listed).unwrap();
    ask_in_the_smallest_window(opened_again(&dir), 1.0, &all, "question 99 plans");
    ask_in_the_smallest_window(opened_again(&dir), 2.0, &all, "question 99 plans 200");
    remove(dir);
}

#[test]
fn a_comparison_of_solvers_asks_for_all_its_permissions_at_once() {
    let _window = one_window();
    let (mut h, dir) = window("compare", &[("01", "breach")]);
    choose(&mut h, 0);
    wait(&mut h, "assessment", checked);
    h.run_steps(3);
    press(&mut h, "Run with all 5 solvers");
    question(&mut h);
    h.get_by_label("Run p01 with 5 solvers?");
    let of = h.query_all_by_label_contains(": needs your permission");
    assert_eq!(of.count(), 1);
    h.get_by_label_contains("Pure Rust, Intel MKL, Multigrid: results may differ");
    let card = h.get_by_label_contains("GPU-assisted, Full GPU: results may differ");
    assert!(card.accesskit_node().value().unwrap().contains("0.89"));
    none(&h, "Run them with");
    picture(&mut h, "question all solvers");
    let ran = run(&mut h, "Start 5 runs");
    let mut solvers: Vec<&str> = ran.iter().map(|(_, s, _)| s.as_str()).collect();
    solvers.sort_unstable();
    assert_eq!(solvers, ["amg", "faer", "gpu-amg", "gpu-amg-vram", "mkl"]);
    assert!(ran.iter().all(|(_, _, allowed)| *allowed));
    end(h, &dir);
}

/// What another HEC-RAS version preprocessed is said and nothing more, and one press is enough.
#[test]
fn plans_of_another_version_are_preprocessed_and_go_on_to_run() {
    let _window = one_window();
    let old = [("03", "6.4.1 lacks a table")];
    let (mut h, dir) = window("other-version", &old);
    choose(&mut h, 2);
    wait(&mut h, "assessment", checked);
    h.run_steps(3);
    h.get_by_label("Large storm after Preprocessed with 6.4.1");
    for words in [
        "Can't run",
        "HEC-RAS can run it",
        "Prepare again",
        "lack a table",
    ] {
        none(&h, words);
    }
    assert_eq!(leading(&mut h), ["Run, Compute"]);
    picture(&mut h, "preprocessed with another version");
    let file = dir.join("M.p03.tmp.hdf");
    let own = std::fs::read(&file).unwrap();

    ask(&mut h, &["p02", "p03"]);
    h.get_by_label("p02: ready with the GPU-assisted solver as 6.6");
    h.get_by_label("p03: preprocessed with 6.4.1");
    h.get_by_label("Pre-compute and run as");
    h.get(list_that_shows("6.6"));
    none(&h, "Run it with");
    none(&h, ": left out");
    picture(&mut h, "question 5 preprocess");
    press_to_start(&mut h, "Run 2 plans");
    // Poll only the check that starts both jobs. Neither answer may be taken yet.
    let ctx = h.ctx.clone();
    let start = std::time::Instant::now();
    while h.state().before.is_some() {
        assert!(start.elapsed() < Duration::from_secs(30), "the start");
        h.state_mut().poll_before(&ctx);
        std::thread::yield_now();
    }
    // The one that is ready does not wait for the other.
    assert!(h.state().busy() && h.state().make.working());
    assert!(!h.state().make.computes(), "it only prepares a plan");
    let p03 = h.state().project.as_ref().unwrap().plans[2].clone();
    let not_now = h.state().not_now(&[&p03]);
    assert!(not_now.is_some(), "it can be started twice");
    let all = [ran("p02", "gpu-amg", false), ran("p03", "gpu-amg", false)];
    wait(&mut h, "both runs", |a| {
        assert!(a.question().is_none(), "it asked again");
        a.runs.len() == 2 && !a.busy()
    });
    assert_eq!(ran_since(&mut h, 0), all);
    let version = |h: &Harness<'static, App>, plan: &str| {
        let mut runs = h.state().runs.iter();
        runs.find(|r| r.plan == plan).unwrap().solved_as()
    };
    assert_eq!(version(&h, "p02"), Some(Version::V66));
    assert_eq!(version(&h, "p03"), Some(Version::V66));
    assert!(std::fs::read(&file).unwrap() == own, "the model changed");
    end(h, &dir);
}

/// The version chosen under "as" comes first. What comes to light only then is asked about.
#[test]
fn a_permission_that_comes_up_after_preprocessing_is_asked_for() {
    let _window = one_window();
    let (app, dir) = project("then-breach", &[("03", "6.4.1 no rules")]);
    let text = std::fs::read_to_string(dir.join("M.p03")).unwrap();
    std::fs::write(dir.join("M.p03"), text + "Then=breach\n").unwrap();
    let mut h = harness(app);
    on_the_card(&mut h);
    chosen(&mut h, Chosen::SolveAs(Some(Version::V66)));
    ask(&mut h, &["p03"]);
    h.get_by_label("p03: preprocessed with 6.4.1");
    h.get(list_that_shows("6.6"));
    none(&h, "results may differ");
    press(&mut h, "Run 1 plan");
    question(&mut h);
    assert!(h.state().runs.is_empty(), "it ran without the permission");
    h.get_by_label("p03: needs your permission with the GPU-assisted solver");
    h.get_by_label_contains("p03: results may differ from HEC-RAS.");
    none(&h, "Pre-compute and run as");
    assert_eq!(run(&mut h, "Run 1 plan"), [ran("p03", "faer", true)]);
    assert_eq!(h.state().runs[0].solved_as(), Some(Version::V66));
    end(h, &dir);
}

/// The project is being read again. The question can only be cancelled then, and an answer that was given
/// before waits, and holds for the model as it is afterwards.
#[test]
fn nothing_that_was_asked_for_starts_while_the_project_is_read() {
    let _window = one_window();
    let old = [("03", "6.4.1 lacks a table")];
    let (mut h, dir) = window("asked-while-reading", &old);
    let prj = dir.join("M.prj");
    let yes = "Run 1 plan";
    let nothing = |a: &App| a.make.work.is_none() && a.later.is_empty() && a.runs.is_empty();
    let read = |h: &mut Harness<'static, App>, go: std::sync::mpsc::Sender<()>| {
        h.run_steps(20);
        std::thread::sleep(std::time::Duration::from_millis(300));
        h.run_steps(20);
        assert!(nothing(h.state()), "it started meanwhile");
        go.send(()).unwrap();
        wait(h, "the project", |a| a.being_read().is_none());
    };
    ask(&mut h, &["p03"]);
    let go = reading(&mut h, &prj);
    h.run_steps(3);
    let off = |h: &Harness<'static, App>, label: &str| {
        h.get_by_label(label).accesskit_node().is_disabled()
    };
    assert!(off(&h, yes) && !off(&h, "Cancel"));
    picture(&mut h, "question while the project is read");
    h.get_by_label(yes).click();
    read(&mut h, go);
    question(&mut h);
    assert!(nothing(h.state()) && !off(&h, yes));

    // It is pressed, and the reading begins before anything else is done.
    let pressed = |h: &mut Harness<'static, App>| {
        h.get_by_label(yes).click();
        h.step();
        assert!(h.state().question().is_none() && nothing(h.state()));
        reading(h, &prj)
    };
    let go = pressed(&mut h);
    h.run_steps(3);
    press(&mut h, "Cancel");
    read(&mut h, go);
    assert!(h.state().before.is_none() && nothing(h.state()));

    ask(&mut h, &["p03"]);
    let go = pressed(&mut h);
    let geometry = std::fs::read_to_string(dir.join("M.g02")).unwrap();
    std::fs::write(dir.join("M.g02"), geometry + "Changed=1\n").unwrap();
    read(&mut h, go);
    question(&mut h);
    assert!(nothing(h.state()));

    let go = pressed(&mut h);
    read(&mut h, go);
    wait(&mut h, "the run", |a| a.runs.len() == 1 && !a.busy());
    assert_eq!(ran_since(&mut h, 0), [ran("p03", "gpu-amg", false)]);
    end(h, &dir);
}

/// Another window has begun with the plan by the time the project is read again. It isn't started here too,
/// whether the answer came before that or after it.
#[test]
fn a_plan_that_runs_elsewhere_by_now_is_not_started() {
    let _window = one_window();
    for before in [true, false] {
        let old = [("03", "6.4.1 lacks a table")];
        let (mut h, dir) = window(&format!("asked-and-elsewhere-{before}"), &old);
        ask(&mut h, &["p03"]);
        if before {
            h.get_by_label("Run 1 plan").click();
            h.step();
        }
        let go = reading(&mut h, &dir.join("M.prj"));
        record(&dir, "p03", serde_json::json!({"status": "running"}));
        go.send(()).unwrap();
        wait(&mut h, "the project", |a| a.being_read().is_none());
        if !before {
            question(&mut h);
            press(&mut h, "Run 1 plan");
        }
        assert_eq!(ran_since(&mut h, 0), []);
        h.run_steps(3);
        h.get_by_label_contains("Not run: p03: This run started on");
        let begun = std::fs::read_dir(dir.join("fast-unsteady-runs/hec-ras")).unwrap();
        assert_eq!(begun.count(), 1, "{before}");
        end(h, &dir);
    }
}

/// Stop ends what goes on and what was to follow that. A run that follows an earlier order goes on.
#[test]
fn stop_leaves_the_runs_that_follow_an_earlier_order() {
    let _window = one_window();
    let old = [("03", "6.4.1 lacks a table")];
    let (mut h, dir) = window("stop-another-order", &old);
    let ctx = h.ctx.clone();
    ask(&mut h, &["p03"]);
    press(&mut h, "Run 1 plan");
    // Hold the reread so that the solver for the first order is still waiting at Stop.
    let start = std::time::Instant::now();
    while h.state().make.stage("p03").is_none() {
        assert!(start.elapsed().as_secs() < 60);
        h.step();
    }
    let go = reading(&mut h, &dir.join("M.prj"));
    let project = h.state().project.clone().unwrap();
    h.state_mut().enqueue(
        [],
        &[&project.plans[5]],
        &native::Texts::default(),
        false,
        &ctx,
    );
    wait(&mut h, "the next order", |a| {
        a.make.stage("p06") == Some(true)
    });
    assert!(!h.state().later.is_empty());
    h.state_mut().stop_hec_ras();
    go.send(()).unwrap();
    wait(&mut h, "stop", |a| !a.make.working());
    wait(&mut h, "the run", |a| a.runs.len() == 1 && !a.busy());
    assert_eq!(ran_since(&mut h, 0), [ran("p03", "gpu-amg", false)]);
    end(h, &dir);
}

#[test]
fn preprocessing_that_stops_says_why_and_offers_the_rest() {
    let _window = one_window();
    let old = [("05", "6.4.1 lacks a table"), ("06", "6.4.1 lacks a table")];
    let (mut h, dir) = window("stopped", &old);
    ask(&mut h, &["p05"]);
    press(&mut h, "Run 1 plan");
    question(&mut h);
    h.get_by_label("p05: Pre-compute stopped: RAS: Warning in p05");
    h.get(list_that_shows("HEC-RAS 6.4.1"));
    none(&h, "Pre-compute and run as");
    none(&h, "p05: can't run");
    picture(&mut h, "question 6 Pre-compute stopped");
    press(&mut h, "Cancel");
    assert!(h.state().runs.is_empty() && !h.state().busy());
    choose(&mut h, 4);
    wait(&mut h, "assessment", checked);
    h.run_steps(3);
    h.get_by_label_contains("details of pre-compute").click();
    h.run_steps(4);
    h.get_all_by_label_contains("RAS: Warning in p05")
        .next()
        .unwrap();
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    let row = "Never computed Preprocessed with 6.4.1";
    assert!(h.query_all_by_label(row).count() > 0);
    none(&h, "Never computed Failed");

    // With the one that never ends, the person stops it, and then nothing is run.
    // Above the plans, at the bottom, under Runs and on the plan itself.
    choose(&mut h, 5);
    for stop in [
        "Stop Pre-compute",
        "Stop the work of HEC-RAS",
        "Stop",
        "Stop, Pre-compute",
    ] {
        h.state_mut().below = (stop == "Stop").then_some(Tab::Runs);
        ask(&mut h, &["p06"]);
        press(&mut h, "Run 1 plan");
        wait(&mut h, "HEC-RAS", |a| {
            a.make.now().is_some_and(|now| now.contains("nothing"))
        });
        h.run_steps(3);
        h.get_all_by_label(stop).next().unwrap().click();
        wait(&mut h, "stop", |a| !a.make.working());
        h.run_steps(5);
        let app = h.state();
        let nothing = app.later.is_empty() && app.before.is_none() && app.runs.is_empty();
        assert!(nothing, "{stop}");
    }
    h.state_mut().below = None;

    // Where no version can preprocess it, the question does not say that one could.
    h.state_mut().make.tools = Some(Job::Ready(Tools::default()));
    ask(&mut h, &["p05"]);
    h.get_by_label("p05: preprocessed with 6.4.1");
    none(&h, "Pre-compute and run as");
    let button = h.get_by_label("Run");
    assert!(button.accesskit_node().is_disabled());
    press(&mut h, "Cancel");
    end(h, &dir);
}

/// Something is in the way of the new files. Nothing runs with the old ones, and the question says why.
#[test]
fn preprocessed_files_that_wait_are_named_in_the_question() {
    let _window = one_window();
    // The stand-in goes on with p07 until a file beside the project says so.
    let beside = std::env::temp_dir().join("ras-gui-files-wait");
    let _ = std::fs::remove_dir_all(&beside);
    let (mut app, dir) = project("files-wait/model", &[("07", "6.4.1 lacks a table")]);
    app.settings.file = Some(beside.join("settings/settings.json"));
    let listed = std::fs::read_to_string(dir.join("M.prj")).unwrap();
    std::fs::write(dir.join("M.prj"), listed + "Plan File=p07\n").unwrap();
    let text = std::fs::read_to_string(dir.join("M.p04")).unwrap();
    std::fs::write(dir.join("M.p07"), text.replace("04", "07")).unwrap();
    open(&mut app, &dir.join("M.prj"));
    let mut h = harness(app);
    on_the_card(&mut h);
    ask(&mut h, &["p07"]);
    press(&mut h, "Run 1 plan");
    wait(&mut h, "HEC-RAS", |_| beside.join("hec-ras.pid").exists());
    let made = std::fs::read_dir(dir.join("fast-unsteady-runs/hec-ras")).unwrap();
    let folder = made.flatten().next().unwrap().path();
    std::fs::create_dir(folder.join("M.p07.tmp.hdf")).unwrap();
    std::fs::write(beside.join("go"), "").unwrap();
    question(&mut h);
    h.get_by_label_contains("p07: Pre-compute stopped: HEC-RAS has finished this plan, but");
    assert!(h.state().runs.is_empty());
    press(&mut h, "Cancel");
    h.run_steps(3);
    // The plan has the files it had.
    choose(&mut h, 6);
    wait(&mut h, "assessment", checked);
    h.run_steps(3);
    h.get_by_label("Never computed Preprocessed with 6.4.1");
    h.get_by_label("Not kept yet: p07");
    h.get_by_label("Not kept yet, details of pre-compute");
    // They say nothing about another preparation, after which the solver needs a permission. Another window
    // can have ordered them later than that.
    let record = folder.join("run.json");
    let mut run: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    run["started_ms"] = 9_999_999_999_999_u64.into();
    std::fs::write(&record, run.to_string()).unwrap();
    let text = std::fs::read_to_string(dir.join("M.p07")).unwrap();
    std::fs::write(dir.join("M.p07"), text + "Then=breach\n").unwrap();
    ask(&mut h, &["p07"]);
    press(&mut h, "Run 1 plan");
    question(&mut h);
    none(&h, "Pre-compute stopped");
    h.get_by_label("p07: needs your permission with the GPU-assisted solver");
    press(&mut h, "Cancel");
    super::early_tests::looked(&mut h);
    drop(h);
    remove(&beside);
}

#[test]
fn the_first_reason_is_the_one_of_hec_ras() {
    let says = "\nHEC-RAS says:\nNo boundary at A\nStopped";
    let made = "HEC-RAS 7.0.2 made no files.";
    assert_eq!(first_reason(&format!("{made}{says}")), "No boundary at A");
    let shown = format!("{made}\nIt showed: RAS: The mesh is old.{says}");
    assert_eq!(first_reason(&shown), "RAS: The mesh is old.");
    assert_eq!(first_reason("It is gone.\nMore"), "It is gone.");
}

#[test]
fn an_agent_hears_of_other_solvers_and_of_a_failed_check() {
    let _window = one_window();
    let was = "not on the gpu, breach";
    let plans = [("02", was), ("03", "error on the gpu")];
    let (mut h, dir) = window("agent-others", &plans);
    let ctx = h.ctx.clone();
    let start = |h: &mut Harness<'static, App>, run: StartRun| {
        h.state_mut().perform(Command::StartRun(run), &ctx)
    };
    let why = start(&mut h, StartRun::default()).err().unwrap();
    let others = r#"Other solvers that would run it: faer (Pure Rust) with allow_unqualified ["plan.breach"], mkl (Intel MKL)"#;
    assert!(why.contains("refuses") && why.contains(others), "{why}");
    let of = |h: &mut Harness<'static, App>, solver: &str| {
        let state = h.state_mut().perform(Command::ProjectState, &ctx);
        let state = state.unwrap().value;
        let mut all = state["solvers"].as_array().unwrap().iter();
        all.find(|s| s["solver"] == solver).unwrap().clone()
    };
    let faer = of(&mut h, "faer");
    assert_eq!(faer["solver_name"], "Pure Rust");
    assert_eq!(faer["needs"], serde_json::json!(["plan.breach"]));
    let known = "plan.breach: a breach is up to 0.10 ft off";
    assert_eq!(faer["known_differences"], serde_json::json!([known]));

    // Its approval holds for the files that were looked at too.
    let run = StartRun {
        solver: Some("faer".into()),
        allow_unqualified: vec!["plan.breach".into()],
        ..StartRun::default()
    };
    let asked = start(&mut h, run).unwrap().value;
    assert_eq!(asked["solver"], "faer");
    assert_eq!(asked["solver_name"], "Pure Rust");
    wait(&mut h, "answer", |a| {
        let ask = a.agent.ask.as_ref().unwrap();
        a.answer(&ask.key, ask.solver).is_some()
    });
    replace(&dir, "02", was, "ok");
    press(&mut h, "Allow this run");
    wait(&mut h, "the run", |a| !a.runs.is_empty() && !a.busy());
    assert_eq!(h.state().runs[0].status, Status::Failed);

    choose(&mut h, 2);
    wait(&mut h, "assessment", checked);
    let card = of(&mut h, "gpu-amg");
    assert!(card["can_run"].is_null() && card["error"].is_string());
    let why = start(&mut h, StartRun::default()).err().unwrap();
    assert!(
        why.contains("could not check") && !why.contains("refuses"),
        "{why}"
    );
    end(h, &dir);
}

const CHANGED: &str = "The model was changed meanwhile.";

/// Gives each installed release a program of its name, which the stand-in writes into what it prepares.
fn installed(app: &mut App, releases: &[&str], rust: bool) {
    let mut tools = app.make.tools.as_ref().unwrap().ready().unwrap().clone();
    let releases = releases.iter().map(|name| Release {
        name: (*name).into(),
        exe: PathBuf::from(name),
    });
    tools.releases = releases.collect();
    tools.precompute = rust.then(|| app.engine.as_ref().unwrap().exe.clone());
    app.make.tools = Some(Job::Ready(tools));
}

/// The version in a plan's files, and the one that its only run was solved as.
fn versions(h: &Harness<'static, App>, plan: usize) -> (String, Option<Version>) {
    let app = h.state();
    let [run] = &app.runs[..] else {
        panic!("{:?}", app.runs)
    };
    let plans = &app.project.as_ref().unwrap().plans;
    (plans[plan].written_by.clone(), run.solved_as())
}

/// Somebody saves the model in another program. Neither HEC-RAS nor the engine gets what nobody was
/// asked about.
#[test]
fn a_model_that_changes_while_the_question_is_open_is_asked_about_again() {
    let _window = one_window();
    for (name, what) in [("changed", "6.4.1 lacks a table"), ("changed-2", "refuse")] {
        let (mut app, dir) = project(name, &[("03", what)]);
        installed(&mut app, &["6.4.1", "6.6", "7.0.2"], false);
        let mut h = harness(app);
        on_the_card(&mut h);
        ask(&mut h, &["p03"]);
        for file in ["M.prj", "M.p03", "M.g02", "M.u01"] {
            none(&h, CHANGED);
            let text = std::fs::read_to_string(dir.join(file)).unwrap();
            let text = text.replace("Large storm after", "Revised storm");
            std::fs::write(dir.join(file), text + "Changed=1\n").unwrap();
            press(&mut h, "Run 1 plan");
            question(&mut h);
            h.get_by_label(CHANGED);
            let app = h.state();
            let made = app.project.as_ref().unwrap().runs_dir().join("hec-ras");
            assert!(!made.exists() && !app.make.working(), "{file}: it began");
            if file == "M.p03" {
                picture(&mut h, &format!("question 7 {name}"));
                press(&mut h, "Why?");
                h.run_steps(20);
                h.get_by_label("p03  Revised storm");
            }
            press(&mut h, "Cancel");
            ask(&mut h, &["p03"]);
        }
        // Nothing has changed since, so one press is enough.
        press(&mut h, "Run 1 plan");
        wait(&mut h, "the end", |a| {
            assert!(a.question().is_none(), "it asked again");
            a.before.is_none() && a.later.is_empty() && !a.make.working() && !a.busy()
        });
        match what {
            "refuse" => assert_eq!(computed(&dir), [pair("p03", "6.4.1")]),
            _ => assert_eq!(versions(&h, 2), ("6.6".into(), Some(Version::V66))),
        }
        end(h, &dir);
    }
}

/// Nothing starts by itself either when every plan is ready by then, has no files any more, or can't be
/// read.
#[test]
fn a_changed_model_starts_nothing_whatever_became_of_it() {
    let _window = one_window();
    let (mut h, dir) = window("changed-ready", &[("01", "not on the gpu")]);
    let change = |file: &str| {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        std::fs::write(dir.join(file), text + "Changed=1\n").unwrap();
    };
    ask(&mut h, &["p01"]);
    does(&dir, "01", "ok");
    change("M.p01");
    press(&mut h, "Run 1 plan");
    question(&mut h);
    h.get_by_label(CHANGED);
    h.get_by_label("p01: ready with the GPU-assisted solver as 6.6");
    press(&mut h, "Cancel");

    let nothing = |h: &mut Harness<'static, App>, says: &str| {
        press(h, "Run 1 plan");
        wait(h, "the project", |a| {
            a.before.is_none() && !a.make.working()
        });
        h.run_steps(3);
        h.get_by_label_contains(says);
        assert!(h.state().question().is_none() && h.state().runs.is_empty());
    };
    does(&dir, "01", "not on the gpu");
    read_again(&mut h);
    ask(&mut h, &["p01"]);
    std::fs::remove_file(dir.join("M.b01")).unwrap();
    change("M.g01");
    nothing(&mut h, "Not run: p01.");
    std::fs::write(dir.join("M.b01"), prepared::boundary("01")).unwrap();
    read_again(&mut h);
    ask(&mut h, &["p01"]);
    std::fs::remove_file(dir.join("M.prj")).unwrap();
    nothing(&mut h, "The project could not be read again");
    end(h, &dir);
}

/// The same for what still waits for another plan when the model changes.
#[test]
fn what_waits_for_hec_ras_is_asked_about_again_when_the_model_changes() {
    let _window = one_window();
    for (name, what) in [("queued", "6.4.1 lacks a table"), ("queued-2", "refuse")] {
        let (mut app, dir) = project(name, &[("03", what)]);
        installed(&mut app, &["6.4.1", "6.6", "7.0.2"], false);
        let mut h = harness(app);
        on_the_card(&mut h);
        // The one that never ends.
        let ctx = h.ctx.clone();
        h.state_mut().run_in_hec_ras(&[5], &ctx);
        h.run_steps(5);
        super::steps_tests::start_mesh_job(&mut h);
        ask(&mut h, &["p03"]);
        press(&mut h, "Run 1 plan");
        wait(&mut h, "p03 to wait", |a| {
            a.make.stage("p03") == Some(false)
        });
        std::fs::write(
            dir.join("M.g02"),
            "Geom Title=Other\nStorage Area Is2D=-1\n",
        )
        .unwrap();
        h.state().make.work.as_ref().unwrap().cancel();
        question(&mut h);
        h.get_by_label(CHANGED);
        assert!(h.state().runs.is_empty() && computed(&dir).is_empty());
        let snapshots = h.state().agent.snapshots.texts();
        assert!(
            snapshots.iter().all(|s| !s.contains("p03")),
            "{snapshots:?}"
        );
        let plan = dir.join("M.p03");
        let runs_dir = h.state().project.as_ref().unwrap().runs_dir();
        assert!(ras_gui_core::native::made(&runs_dir, &plan).is_empty());
        press(&mut h, "Run 1 plan");
        wait(&mut h, "the end", |a| {
            a.before.is_none() && a.later.is_empty() && !a.make.working() && !a.busy()
        });
        assert!(!ras_gui_core::native::made(&runs_dir, &plan).is_empty());
        end(h, &dir);
    }
}

fn refused_641(plan: &str) {
    let (mut app, dir) = project("refused-641", &[("03", "6.4.1 lacks a table")]);
    installed(&mut app, &["6.4.1"], false);
    let path = dir.join("M.p04");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, text + "Then=lacks a table\n").unwrap();
    let mut h = harness(app);
    on_the_card(&mut h);
    ask(&mut h, &[plan]);
    if plan == "p04" {
        h.get_by_label("p04: not prepared yet, as 6.6, prepared with HEC-RAS 6.4.1");
        press(&mut h, "Run 1 plan");
        question(&mut h);
    }
    none(&h, "Pre-compute and run as");
    h.get_by_label(&format!("{plan}: preprocessed with 6.4.1"));
    h.get_by_label("Run it with");
    h.get(list_that_shows("HEC-RAS 6.4.1"));
    if plan == "p04" {
        picture(&mut h, "question after refused 641");
    }
    assert!(run(&mut h, "Run 1 plan").is_empty());
    assert_eq!(computed(&dir), [pair(plan, "6.4.1")]);
    end(h, &dir);
}

#[test]
fn refused_641_files_go_to_hec_ras() {
    let _window = one_window();
    refused_641("p03");
}

#[test]
fn refused_641_is_not_offered_twice() {
    let _window = one_window();
    refused_641("p04");
}

#[test]
fn rust_alone_prepares_a_6x_plan_as_702() {
    let _window = one_window();
    let (mut app, dir) = project("rust-alone", &[]);
    let rust = dir.join("fast-precompute.exe");
    std::fs::copy(&app.engine.as_ref().unwrap().exe, &rust).unwrap();
    app.make.tools = Some(Job::Ready(Tools {
        precompute: Some(rust),
        ..Tools::default()
    }));
    let mut h = harness(app);
    on_the_card(&mut h);
    ask(&mut h, &["p04"]);
    h.get_by_label("Pre-compute and run as");
    h.get(list_that_shows("7.0.2"));
    none(&h, "Keep the 2D mesh");
    picture(&mut h, "question with Rust alone");
    run(&mut h, "Run 1 plan");
    assert_eq!(versions(&h, 3), ("7.0.2".into(), Some(Version::V70)));
    end(h, &dir);
}

/// Where a release is named, no other does the work, and one that is not there is said to be missing.
#[test]
fn a_release_that_is_named_is_used_exactly_or_not_at_all() {
    let _window = one_window();
    // This stand-in deliberately makes files of 6.6, and 7.0 is not 7.0.2.
    for (name, releases, rust, first, then) in [
        (
            "not-7.0.2",
            &["6.4.1", "6.6", "7.0"][..],
            false,
            "6.6",
            None,
        ),
        ("rust-6.6", &["6.4.1", "7.0.2"], true, "7.0.2", None),
        ("no-7.0.2", &["6.4.1", "6.6"], true, "7.0.2", Some("6.6")),
        ("only-6.4.1", &["6.4.1"], true, "7.0.2", Some("")),
    ] {
        let (mut app, dir) = project(name, &[("03", "6.4.1 lacks a table")]);
        installed(&mut app, releases, rust);
        let mut h = harness(app);
        on_the_card(&mut h);
        ask(&mut h, &["p03"]);
        if matches!(name, "no-7.0.2" | "rust-6.6") {
            pick(&mut h, "6.6", "7.0.2");
        }
        h.get(list_that_shows(first));
        if name == "not-7.0.2" {
            h.get(list_that_shows(first)).click();
            h.run_steps(5);
            for other in ["7.0", "7.0.2"] {
                assert_eq!(h.query_all_by_label(other).count(), 0, "{other}");
            }
            h.key_press(egui::Key::Escape);
            h.run_steps(3);
        }
        if let Some(then) = then {
            press(&mut h, "Run 1 plan");
            question(&mut h);
            h.get_by_label("p03: HEC-RAS 7.0.2 is not installed");
            assert!(h.state().runs.is_empty(), "another one did it");
            if then.is_empty() {
                none(&h, "Pre-compute and run as");
                h.get(list_that_shows("HEC-RAS 6.4.1"));
                press(&mut h, "Cancel");
                end(h, &dir);
                continue;
            }
            h.get(list_that_shows(then));
            picture(&mut h, "question 8 a release that is not there");
        }
        run(&mut h, "Run 1 plan");
        let release = then.unwrap_or(first);
        let version = Version::ALL.into_iter().find(|v| v.release() == release);
        assert_eq!(versions(&h, 2), (release.into(), version));
        end(h, &dir);
    }
}

#[test]
fn only_versions_that_the_engine_names_are_offered() {
    let _window = one_window();
    let (mut app, dir) = project("rules", &[("03", "6.4.1 lacks a table")]);
    installed(&mut app, &["6.4.1", "6.6", "7.0.2"], false);
    let mut h = harness(app);
    on_the_card(&mut h);
    let names = |h: &mut Harness<'static, App>, versions: &[Version]| {
        let mut engine = h.state().description().unwrap().clone();
        engine.versions = versions.to_vec();
        h.state_mut().about = Some(Job::Ready(Ok(engine)));
        h.run_steps(4);
    };
    // One that names none is promised none.
    names(&mut h, &[]);
    ask(&mut h, &["p03"]);
    none(&h, "Pre-compute and run as");
    h.get(list_that_shows("HEC-RAS 6.4.1"));
    press(&mut h, "Cancel");
    names(&mut h, &[Version::V66]);
    ask(&mut h, &["p03"]);
    h.get(list_that_shows("6.6"));
    run(&mut h, "Run 1 plan");
    assert_eq!(versions(&h, 2), ("6.6".into(), Some(Version::V66)));
    end(h, &dir);
}

/// The owner's rule: another solver stands in only where the chosen one can't run a plan or does worse.
#[test]
fn a_chosen_solver_that_needs_the_same_permission_as_pure_rust_stays_chosen() {
    let _window = one_window();
    for (name, what, solver) in [
        ("tie-mkl", "breach", Solver::Mkl),
        ("tie-card", "breach, equal everywhere", Solver::GpuAmg),
    ] {
        let (mut h, dir) = window(name, &[("01", what)]);
        chosen(&mut h, Chosen::Solver(solver));
        h.run_steps(3);
        ask(&mut h, &["p01"]);
        assert!(h.state().question() == Some(With::Solver(solver)));
        h.get_by_label_contains("up to 0.10 ft off");
        let one = [ran("p01", solver.flag(), true)];
        assert_eq!(run(&mut h, "Run 1 plan"), one);
        end(h, &dir);
    }
}

#[test]
fn each_plan_has_the_line_of_its_own_exception() {
    let _window = one_window();
    let plans = [("01", "breach"), ("02", "breach"), ("03", "wind")];
    let (mut h, dir) = window("two-exceptions", &plans);
    ask(&mut h, &["p01", "p02", "p03"]);
    let line = |plans: &str, off: &str| {
        format!("{plans}: results may differ from HEC-RAS. In tests on other models: {off} ft off.")
    };
    h.get_by_label(&line("p01, p02", "a breach is up to 0.10"));
    h.get_by_label(&line("p03", "wind is up to 0.30"));
    picture(&mut h, "question 9 two exceptions");
    run(&mut h, "Run 3 plans");
    for r in &h.state().runs {
        let has = |key: &str| r.arguments.iter().any(|a| a == key);
        let wind = r.plan == "p03";
        assert_eq!((has("plan.wind"), has("plan.breach")), (wind, !wind));
    }
    end(h, &dir);
}

/// With the keyboard, and with what a screen reader or an agent does.
#[test]
fn a_list_closes_after_a_choice_however_it_was_made() {
    let _window = one_window();
    let plans = [("01", "not on the gpu"), ("03", "6.4.1 lacks a table")];
    let (mut h, dir) = window("lists", &plans);
    let choose = |h: &mut Harness<'static, App>, shows: &str, item: &str, then: &str| {
        h.get(list_that_shows(shows)).focus();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert!(egui::Popup::is_any_open(&h.ctx), "{shows} does not open");
        for _ in 0..8 {
            if h.get_all_by_label(item).any(|n| n.is_focused()) {
                break;
            }
            h.key_press(egui::Key::ArrowDown);
            h.run_steps(2);
        }
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        h.get(list_that_shows(then));
        assert!(!egui::Popup::is_any_open(&h.ctx), "{shows} stays open");
        // And back again, without the keyboard.
        h.get(list_that_shows(then)).click_accesskit();
        h.run_steps(3);
        let first = match shows {
            "as 6.6" => "HEC-RAS 6.6".into(),
            "GPU-assisted" => hinted(Solver::GpuAmg),
            "Pure Rust" => hinted(Solver::Faer),
            _ => shows.to_owned(),
        };
        h.get_all_by_label(&first).last().unwrap().click_accesskit();
        h.run_steps(3);
        h.get(list_that_shows(shows));
        assert!(!egui::Popup::is_any_open(&h.ctx), "{then} stays open");
    };
    let (faer, amg) = (hinted(Solver::Faer), hinted(Solver::Amg));
    choose(&mut h, "GPU-assisted", &faer, "Pure Rust");
    choose(&mut h, "as 6.6", "HEC-RAS 7.0.2", "as 7.0.2");
    ask(&mut h, &["p01", "p03", "p04"]);
    h.get_by_label("Run p01 with");
    h.get_by_label("Pre-compute and run p03, p04 as");
    choose(&mut h, "Pure Rust", &amg, "Multigrid");
    choose(&mut h, "6.6", "7.0.2", "7.0.2");
    press(&mut h, "Cancel");
    pick(&mut h, "GPU-assisted", "HEC-RAS");
    choose(&mut h, "6.4.1", "7.0.2", "7.0.2");
    end(h, &dir);
}

/// The question that prepares a plan and then runs it with the engine.
#[test]
fn keep_mesh_in_pre_compute_and_run() {
    let _window = one_window();
    let (app, dir) = project("trial-keep-pre", &[]);
    let mut h = harness(app);
    on_the_card(&mut h);
    ask(&mut h, &["p04"]);
    press(&mut h, "Keep the 2D mesh");
    picture(&mut h, "mesh pre-compute and run");
    run(&mut h, "Run 1 plan");
    let project = h.state().project.as_ref().unwrap();
    let runs = ras_gui_core::native::runs(&project.runs_dir(), &project.path);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].mesh_kept, Some(true));
    end(h, &dir);
}

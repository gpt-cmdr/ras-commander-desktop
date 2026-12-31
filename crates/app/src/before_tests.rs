//! What is offered for plans that the chosen solver cannot run.

use super::runs_tests::{choose, leading};
use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use std::sync::Arc;

/// A project whose plans are all 2D and do as told, on a computer with a graphics card and HEC-RAS.
/// The solver on the card is chosen.
fn window(name: &str, plans: &[(&str, &str)]) -> (Harness<'static, App>, PathBuf) {
    let (mut app, dir) = with_hec_ras(name);
    let gpu = dir.join(format!("gpu{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(&app.engine.as_ref().unwrap().exe, &gpu).unwrap();
    app.engine = Some(Engine::new(gpu));
    app.about = None;
    for (plan, what) in plans {
        does(&dir, plan, what);
    }
    let project = Arc::make_mut(app.project.as_mut().unwrap());
    project.plans.iter_mut().for_each(|p| p.two_d = Some(true));
    app.forget_answers();
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.state_mut().solver = Solver::GpuAmg;
    h.run_steps(3);
    assert_eq!(h.state().solver, Solver::GpuAmg);
    (h, dir)
}

fn end(mut h: Harness<'static, App>, dir: &Path) {
    // Windows does not remove a program that still looks at a plan.
    super::early_tests::looked(&mut h);
    drop(h);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Asks to run these plans, up to the question.
fn ask(h: &mut Harness<'static, App>, plans: &[&str]) {
    h.state_mut().ticked = plans.iter().map(|p| (*p).to_owned()).collect();
    h.run_steps(2);
    let s = if plans.len() == 1 { "" } else { "s" };
    press(h, &format!("Run {} ticked plan{s}", plans.len()));
    wait(h, "question", |a| a.question().is_some());
}

/// Presses the button, and returns each run's plan, solver and permission.
fn run(h: &mut Harness<'static, App>, button: &str) -> Vec<(String, String, bool)> {
    let before = h.state().runs.len();
    press(h, button);
    wait(h, "runs", |a| a.before.is_none() && !a.busy());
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

fn ran(plan: &str, solver: &str, allowed: bool) -> (String, String, bool) {
    (plan.into(), solver.into(), allowed)
}

const TICK: &str = "Run them with another solver:";
const HEC_RAS: &str = "Run them in HEC-RAS instead";

#[test]
fn what_the_graphics_card_cannot_run_goes_to_faer_and_not_to_hec_ras() {
    let _window = one_window();
    let plans = [("01", "not on the gpu"), ("03", "not on the gpu")];
    let (mut h, dir) = window("not-on-gpu", &plans);
    ask(&mut h, &["p01", "p02", "p03"]);
    h.get_by_label("1 is ready to run.");
    h.get_by_label("gpu-amg cannot run these:");
    h.get_by_label(TICK);
    h.get(list_that_shows("faer"));
    assert!(h.query_by_label(HEC_RAS).is_none());
    picture(&mut h, "another solver");
    let all = [
        ran("p01", "faer", false),
        ran("p02", "gpu-amg", false),
        ran("p03", "faer", false),
    ];
    assert_eq!(run(&mut h, "Run 3 plans"), all);
    assert_eq!(h.state().solver, Solver::GpuAmg, "the choice changed");

    // Without the tick they are left out.
    ask(&mut h, &["p01", "p02"]);
    press(&mut h, TICK);
    let one = [ran("p02", "gpu-amg", false)];
    assert_eq!(run(&mut h, "Run 1 plan"), one);
    end(h, &dir);
}

#[test]
fn another_solver_can_be_picked_and_the_list_says_how_many_plans_it_runs() {
    let _window = one_window();
    let plans = [("01", "not on the gpu"), ("03", "only amg")];
    let (mut h, dir) = window("only-amg", &plans);
    ask(&mut h, &["p01", "p03"]);
    h.get_by_label("faer cannot run p03.");
    h.get_by_label("Run 1 plan");
    pick(&mut h, "faer, 1 of 2 plans", "amg");
    assert!(h.query_by_label("faer cannot run p03.").is_none());
    picture(&mut h, "another solver picked");
    let both = [ran("p01", "amg", false), ran("p03", "amg", false)];
    assert_eq!(run(&mut h, "Run 2 plans"), both);

    ask(&mut h, &["p01"]);
    h.get(list_that_shows("faer"));
    press(&mut h, "Cancel");
    end(h, &dir);
}

#[test]
fn another_solver_that_needs_a_permission_says_so() {
    let _window = one_window();
    let plans = [("01", "not on the gpu, breach"), ("03", "refuse")];
    let (mut h, dir) = window("other-permission", &plans);
    // The list says that a plan can't be run only when no solver can.
    h.state_mut().ticked = ["p01".to_owned(), "p03".to_owned()].into();
    let known = |a: &App| a.looks.values().filter(|l| l.job.ready().is_some()).count();
    wait(&mut h, "looks at the ticked plans", |a| known(a) == 2);
    h.run_steps(3);
    h.get_by_label("Small storm Not with gpu-amg");
    h.get_by_label("Large storm after Not with gpu-amg");
    ask(&mut h, &["p01", "p03"]);
    press(&mut h, "Cancel");
    h.run_steps(3);
    h.get_by_label("Small storm Not with gpu-amg");
    h.get_by_label("Large storm after Can't run");

    ask(&mut h, &["p01", "p03"]);
    h.get_by_label("gpu-amg cannot run these:");
    h.get_by_label_contains("With faer, these use something whose results are not shown");
    h.get_by_label("No solver of the engine can run these:");
    h.get_by_label(HEC_RAS);
    picture(&mut h, "another solver with permission");
    assert!(h.state().allowed.is_empty());
    let one = [ran("p01", "faer", true)];
    assert_eq!(run(&mut h, "Run 1 plan"), one);
    end(h, &dir);
}

/// The card's solver would need a permission for what another one simply runs.
#[test]
fn no_permission_is_asked_for_where_another_solver_needs_none() {
    let _window = one_window();
    let (mut h, dir) = window("no-permission", &[("01", "breach on the gpu")]);
    ask(&mut h, &["p01"]);
    h.get_by_label("gpu-amg cannot run these, or only with your permission:");
    assert!(h.query_by_label("Run them anyway").is_none());
    let one = [ran("p01", "faer", false)];
    assert_eq!(run(&mut h, "Run 1 plan"), one);
    assert!(h.state().allowed.is_empty());

    // It is there for whoever wants it.
    ask(&mut h, &["p01"]);
    assert!(h.query_by_label_contains("With gpu-amg, these").is_none());
    pick(&mut h, "faer", "gpu-amg");
    h.get_by_label_contains("With gpu-amg, these use something whose results are not shown");
    picture(&mut h, "the chosen solver with permission");
    let one = [ran("p01", "gpu-amg", true)];
    assert_eq!(run(&mut h, "Run 1 plan"), one);
    end(h, &dir);
}

/// The engine knows how far each solver is off with what the permission is for.
#[test]
fn where_each_solver_needs_a_permission_the_one_on_the_card_is_not_the_only_one() {
    let _window = one_window();
    let (mut h, dir) = window("each-permission", &[("01", "breach")]);
    ask(&mut h, &["p01"]);
    h.get_by_label("gpu-amg cannot run these, or only with your permission:");
    h.get_by_label("Compared with HEC-RAS: a breach is up to 0.89 ft off");
    h.get_by_label("Compared with HEC-RAS: a breach is up to 0.10 ft off");
    picture(&mut h, "each solver with permission");
    let one = [ran("p01", "faer", true)];
    assert_eq!(run(&mut h, "Run 1 plan"), one);

    // Nothing is gained by leaving faer for another solver that is as far off.
    h.state_mut().allowed.clear();
    h.state_mut().solver = Solver::Faer;
    ask(&mut h, &["p01"]);
    h.get_by_label("Run them anyway");
    assert!(h.query_by_label(TICK).is_none());
    press(&mut h, "Cancel");
    end(h, &dir);
}

#[test]
fn a_plans_page_offers_the_other_solvers_faer_first() {
    let _window = one_window();
    let plans = [
        ("01", "not on the gpu"),
        ("02", "breach on the gpu"),
        ("03", "not on the gpu, breach"),
    ];
    let (mut h, dir) = window("page", &plans);
    let page = |h: &mut Harness<'static, App>, plan: usize| {
        h.state_mut().solver = Solver::GpuAmg;
        choose(h, plan);
        wait(h, "assessment", checked);
    };
    page(&mut h, 0);
    h.get_by_label("Another solver can run it:");
    h.get_by_label("Small storm Not with gpu-amg");
    assert_eq!(leading(&mut h), ["Use faer"]);
    picture(&mut h, "another solver on the page");
    pick(&mut h, "faer", "amg");
    press(&mut h, "Use amg");
    assert_eq!(h.state().solver, Solver::Amg);
    assert!(h.query_by_label("Another solver can run it:").is_none());

    // What was picked stays.
    page(&mut h, 1);
    h.get_by_label("Allow it for this plan");
    h.get_by_label("Another solver can run it:");
    h.get_by_label("Use amg");

    page(&mut h, 2);
    h.get_by_label("Another solver can run it with your permission:");
    pick(&mut h, "amg", "faer");
    press(&mut h, "Use faer");
    wait(&mut h, "assessment", checked);
    h.get_by_label("Allow it for this plan");
    assert!(
        h.query_by_label_contains("Another solver can run it")
            .is_none()
    );
    end(h, &dir);
}

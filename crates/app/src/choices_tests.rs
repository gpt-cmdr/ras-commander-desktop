//! What was chosen in the window is there again at the next start.

use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ras_gui_core::native::Tools;

fn saved(dir: &Path) -> Settings {
    settings::load_from(Some(dir.join("choices")))
}

/// The next start of the program, with the choices that are kept in the folder.
fn start(dir: &Path, engine: &Engine) -> Harness<'static, App> {
    let mut app = App::new(saved(dir));
    app.engine = Some(engine.clone());
    app.hold_maps = true;
    app.start_agent_access(&egui::Context::default());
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

#[test]
fn what_was_chosen_is_there_at_the_next_start() {
    let _window = one_window();
    let (prj, engine) = small_project("choices");
    let dir = prj.parent().unwrap();
    // Only the plans of this geometry have a 2D area.
    std::fs::write(dir.join("M.g01"), "Geom Title=A\nStorage Area Is2D=-1\n").unwrap();
    let mut h = start(dir, &engine);
    opens(&mut h, dir);
    let first = h.state().settings.choices.clone();
    assert_eq!(
        first,
        settings::Choices::default(),
        "nothing was chosen yet"
    );
    // An engine that is too old to say what it can do keeps the choice too.
    let about = h.state_mut().about.replace(Job::Ready(Err("old".into())));
    pick(&mut h, "faer", "amg");
    h.state_mut().about = about;
    h.run_steps(2);
    pick(&mut h, "as 6.6", "HEC-RAS 7.0.2");
    press(&mut h, plans::FOLLOW);
    (h.state_mut().at_once, h.state_mut().threads) = (1, 3);
    h.run_steps(2);
    press(&mut h, "Layers");
    press(&mut h, "Plan");
    press(&mut h, "Agent access: off");
    press(&mut h, "Allow an agent to use this window");
    h.get_by_label_contains("Stays on until you turn it off.");
    picture(&mut h, "agent access stays on");
    let token = |h: &Harness<'static, App>| {
        let server = h.state().agent.server.as_ref();
        server.map(|s| s.token().to_owned())
    };
    let old = token(&h);
    // The program takes another solver for a plan without a 2D area. Nobody chose that.
    let ctx = h.ctx.clone();
    h.state_mut().select(2, &ctx);
    h.run_steps(3);
    assert_eq!(h.state().solver, Solver::Faer);
    drop(h);

    let mut h = start(dir, &engine);
    h.get_by_label("Agent access: on");
    assert!(token(&h).is_some() && token(&h) != old);
    picture(&mut h, "agent access on from the start");
    opens(&mut h, dir);
    let a = h.state();
    assert_eq!((a.solver, a.version), (Solver::Amg, Some(Version::V70)));
    assert_eq!((a.follow_ras, a.at_once, a.threads), (true, 1, 3));
    assert!(!a.plan_panel && !a.layer_panel && !a.hec_ras);
    picture(&mut h, "started again");
    press(&mut h, "Agent access: on");
    press(&mut h, "Allow an agent to use this window");
    wait(&mut h, "saving, while it is open", |_| {
        !saved(dir).agent_access
    });
    drop(h);
    assert_eq!(token(&start(dir, &engine)), None);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_kept_solver_or_version_that_is_gone_is_named_and_nothing_runs_in_its_place() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("choices gone");
    let engine = app.engine.clone().unwrap();
    let tools: Tools = app.make.tools.as_ref().unwrap().ready().unwrap().clone();
    drop(app);
    let mut before = saved(&dir);
    before.choices.solver = Some("mkl".into());
    before.choices.hec_ras_version = Some("5.0.7".into());
    before.save().unwrap();
    let mut h = start(&dir, &engine);
    h.state_mut().make.tools = Some(Job::Ready(tools));
    opens(&mut h, &dir);
    let runs = |h: &mut Harness<'static, App>, can: bool, names: &str| {
        h.run_steps(3);
        for button in ["Run plan", "Run 1 ticked plan"] {
            let off = h.get_by_label(button).accesskit_node().is_disabled();
            assert_eq!(off, !can, "{button}, {names}");
        }
        let (tone, word, why) = h.state().engine_state(SIZE[0]);
        assert_eq!(tone == Tone::Bad, !can, "{word}: {why}");
        assert!(format!("{word} {why}").contains(names), "{word}: {why}");
        let app = h.state();
        let agent = app.unfit(app.solver, app.plan()).is_none();
        assert!(app.hec_ras || agent == can);
    };
    runs(&mut h, false, "Intel MKL solver Not in this engine build");
    picture(&mut h, "a kept solver that is gone");
    pick(&mut h, "mkl", "HEC-RAS");
    runs(&mut h, false, "HEC-RAS 5.0.7 is not found any more");
    // This is offered also where all plans have the same version.
    pick(&mut h, "5.0.7, not found", "Each plan's version");
    runs(&mut h, true, "HEC-RAS 6.4.1");
    pick(&mut h, "HEC-RAS", "faer");
    runs(&mut h, true, "Pure Rust");
    pick(&mut h, "as 6.6", "HEC-RAS 7.0.2");
    let Some(Job::Ready(Ok(about))) = &mut h.state_mut().about else {
        panic!("no description")
    };
    about.versions = vec![Version::V66];
    runs(&mut h, false, "can't solve as HEC-RAS 7.0.2");
    pick(&mut h, "as 7.0.2", "HEC-RAS 6.6");
    runs(&mut h, true, "Pure Rust");
    drop(h);
    let now = saved(&dir).choices;
    let (solver, solve_as) = (now.solver.as_deref(), now.solve_as.as_deref());
    assert_eq!((solver, solve_as), (Some("faer"), Some("6.6")));
    assert!(!now.hec_ras && now.hec_ras_version.is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_window_opens_as_large_as_it_was_and_not_larger_than_its_screen() {
    let _window = one_window();
    let (prj, engine) = small_project("window");
    let dir = prj.parent().unwrap();
    let mut h = start(dir, &engine);
    let shows = |h: &mut Harness<'static, App>, size: Option<[f32; 2]>, full: bool| {
        let root = h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT);
        let v = root.unwrap();
        let of = |s: [f32; 2]| egui::Rect::from_min_size(egui::Pos2::ZERO, s.into());
        v.inner_rect = size.map(of);
        v.outer_rect = size.map(|[x, y]| of([x, y + 30.0]));
        (v.monitor_size, v.maximized) = (Some([1280.0, 720.0].into()), Some(full));
        h.step();
        let commands = h.output().viewport_output[&egui::ViewportId::ROOT]
            .commands
            .clone();
        h.run_steps(2);
        let s = &h.state().settings;
        (commands, s.window, s.fills_screen)
    };
    let fits = egui::ViewportCommand::InnerSize([1280.0, 690.0].into());
    let opened = shows(&mut h, Some([1360.0, 860.0]), false);
    assert_eq!(opened, (vec![fits], None, false), "nobody has changed it");
    let made = shows(&mut h, Some([1280.0, 690.0]), false);
    assert_eq!(made, (vec![], None, false), "the program did that");
    let small = Some([1000.0, 640.0]);
    assert_eq!(shows(&mut h, small, false), (vec![], small, false));
    assert_eq!(
        shows(&mut h, Some([1280.0, 690.0]), true),
        (vec![], small, true)
    );
    assert_eq!(
        shows(&mut h, None, false),
        (vec![], small, true),
        "minimized"
    );
    drop(h);
    let next = viewport(&saved(dir));
    assert_eq!(next.inner_size.map(Into::into), small);
    assert_eq!((next.maximized, next.position), (Some(true), None));
    let first = viewport(&Settings::default());
    assert_eq!(first.inner_size, Some([1360.0, 860.0].into()));
    std::fs::remove_dir_all(dir).unwrap();
}

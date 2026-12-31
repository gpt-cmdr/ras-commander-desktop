//! What was chosen in the window is there again at the next start.

use super::tests::*;
use super::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

fn saved(dir: &Path) -> Settings {
    settings::load_from(Some(dir.join("choices")))
}

fn save(dir: &Path, text: &str) {
    let own = dir.join("choices/ras-commander-desktop");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("settings.json"), text).unwrap();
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
    h.get_by_label_contains("The chosen solver amg can't be used: Only for 2D flow areas. faer");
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
    // No waiting and no closing: it counts with the click.
    assert_eq!(token(&start(dir, &engine)), None);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Whether plans can be run, and what the top of the window says about it.
fn runs(h: &mut Harness<'static, App>, can: bool, names: &str) {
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
}

#[test]
fn a_kept_solver_or_version_that_is_not_there_is_named_and_nothing_runs_in_its_place() {
    let _window = one_window();
    let (mut app, dir) = with_hec_ras("choices gone");
    let engine = app.engine.clone().unwrap();
    let Some(Job::Ready(tools)) = app.make.tools.take() else {
        panic!("no tools")
    };
    let start = |saved: &str| {
        // A wrong number costs only itself.
        let odd = r#""python":"p.exe","threads":-3,"at_once":1e40,"window":[-1,"x"]"#;
        save(&dir, &format!("{{{saved},{odd}}}"));
        let mut h = start(&dir, &engine);
        assert_eq!(h.state().settings.python, Some("p.exe".into()));
        assert_eq!(h.state().threads, 1);
        h.state_mut().make.tools = Some(Job::Ready(tools.clone()));
        opens(&mut h, &dir);
        h
    };
    let nearest = "Nearest to each plan's version";
    let v66 = Some(vec![Version::V66]);
    // What is saved, the versions the engine offers, what is said, the list and what is picked there.
    let cases = [
        (
            r#""solver":"mkl""#,
            None,
            "Not in this engine build",
            "mkl",
            "faer",
        ),
        (
            r#""solver":"future""#,
            None,
            "solver future is not known",
            "future",
            "faer",
        ),
        (
            r#""solve_as":"9.9""#,
            None,
            "version 9.9 is not known",
            "as 9.9",
            nearest,
        ),
        (
            r#""solve_as":"7.0""#,
            Some(vec![]),
            "chosen HEC-RAS version 7.0.2",
            "as 7.0.2",
            nearest,
        ),
        (
            r#""solve_as":"7.0""#,
            v66,
            "chosen HEC-RAS version 7.0.2",
            "as 7.0.2",
            "HEC-RAS 6.6",
        ),
    ];
    for (n, (text, offered, says, list, other)) in cases.into_iter().enumerate() {
        for hec_ras in [false, true] {
            let mut h = start(&format!(r#"{text},"hec_ras":{hec_ras}"#));
            if let (Some(offered), Some(Job::Ready(Ok(about)))) =
                (&offered, &mut h.state_mut().about)
            {
                about.versions = offered.clone();
            }
            if hec_ras {
                runs(&mut h, true, "HEC-RAS 6.4.1");
                pick(&mut h, "HEC-RAS", "faer");
            }
            // A solver is another one then.
            if !hec_ras || list.starts_with("as") {
                runs(&mut h, false, says);
                let line = h.query_all_by_label_contains(says);
                assert!(line.count() > 0, "{says}");
                if !hec_ras {
                    picture(&mut h, &format!("a kept choice that is not there, {n}"));
                    // Another choice leaves it in the file.
                    let before = saved(&dir).choices;
                    press(&mut h, "Layers");
                    wait(&mut h, "saving", |_| saved(&dir).choices != before);
                    let now = saved(&dir).choices;
                    assert_eq!((now.solver, now.solve_as), (before.solver, before.solve_as));
                }
                pick(&mut h, list, other);
            }
            runs(&mut h, true, "Pure Rust");
        }
    }
    let mut h = start(r#""hec_ras":true,"hec_ras_version":"5.0.7""#);
    runs(&mut h, false, "HEC-RAS 5.0.7 is not found any more");
    // This is offered also where all plans have the same version.
    pick(&mut h, "5.0.7, not found", "Each plan's version");
    runs(&mut h, true, "HEC-RAS 6.4.1");
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_window_opens_as_large_as_it_was_and_not_larger_than_its_screen() {
    let _window = one_window();
    let (prj, engine) = small_project("window");
    let dir = prj.parent().unwrap();
    let [large, small, given] = [[1360.0, 860.0], [1000.0, 640.0], [1280.0, 690.0]].map(Some);
    // The size, whether it fills the screen, whether it is made to fit, and what is kept of both.
    let first = [
        (large, false, true, None, false),
        (given, false, false, None, false),
        (small, false, false, small, false),
        // A person comes back to the size it was given.
        (given, false, false, given, false),
        (small, false, false, small, false),
        (given, true, false, small, true),
        // Minimized.
        (None, false, false, small, true),
    ];
    // It fills a smaller screen, and then does not.
    let second = [
        (given, true, false, large, true),
        (large, false, true, large, false),
        (given, false, false, large, false),
    ];
    for (n, steps) in [&first[..], &second[..]].into_iter().enumerate() {
        let mut h = start(dir, &engine);
        for &(size, full, fits, window, fills) in steps {
            let root = h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT);
            let v = root.unwrap();
            let of = |s: [f32; 2]| egui::Rect::from_min_size(egui::Pos2::ZERO, s.into());
            v.inner_rect = size.map(of);
            v.outer_rect = size.map(|[x, y]| of([x, y + 30.0]));
            (v.monitor_size, v.maximized) = (Some([1280.0, 720.0].into()), Some(full));
            h.step();
            let sent = &h.output().viewport_output[&egui::ViewportId::ROOT].commands;
            let fit = egui::ViewportCommand::InnerSize([1280.0, 690.0].into());
            assert_eq!(sent.contains(&fit), fits, "{size:?} {full}");
            h.run_steps(2);
            let now = &h.state().settings;
            assert_eq!((now.window, now.fills_screen), (window, fills), "{size:?}");
        }
        drop(h);
        if n == 0 {
            let next = viewport(&saved(dir));
            assert_eq!(next.inner_size.map(Into::into), small);
            assert_eq!((next.maximized, next.position), (Some(true), None));
            save(
                dir,
                r#"{"window":[1360,860],"fills_screen":true,"threads":500}"#,
            );
            let most = plans::cores().min(64);
            assert_eq!(start(dir, &engine).state().threads, most);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

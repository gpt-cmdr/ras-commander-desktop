use super::*;
use crate::{small_window_tests::sized, tests::*};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use std::fs;

type Window = egui_kittest::Harness<'static, App>;

fn project(name: &str, mode: &str) -> (App, PathBuf) {
    let (mut app, dir) = with_hec_ras(name);
    let plan = dir.join("M.p02");
    let text = fs::read_to_string(&plan).unwrap();
    fs::write(plan, text.replace("6.41", "7.0.2") + "Then=compare\n").unwrap();
    does(&dir, "02", mode);
    // The stand-in reads the version from the argument for the HEC-RAS executable.
    if let Some(Job::Ready(t)) = &mut app.make.tools {
        for r in &mut t.releases {
            r.exe = PathBuf::from(&r.name);
        }
    }
    app.make.release = Some("7.0.2".into());
    app.hold_maps = true;
    open(&mut app, &dir.join("M.prj"));
    (app, dir)
}

fn page(app: App) -> Window {
    let mut h = sized(app, [900., 560.], 2.);
    press(&mut h, "Validate");
    h.run_steps(5);
    h.get_by_label("Run what is missing");
    h
}

fn close_test(h: Window) {
    let dir = h
        .state()
        .project
        .as_ref()
        .unwrap()
        .path
        .parent()
        .unwrap()
        .to_path_buf();
    let name = dir.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("ras-gui-") && name.ends_with(&format!("-{}", std::process::id())));
    drop(h);
    remove(dir);
}

fn counts(a: &App) -> (usize, usize) {
    (
        a.project
            .as_ref()
            .unwrap()
            .hec_ras_runs
            .iter()
            .filter(|r| r.task == ras_gui_core::native::Task::Compute)
            .count(),
        a.runs.len(),
    )
}

fn ready(h: &mut Window) {
    h.run_steps(5);
    for _ in 0..150 {
        if !h
            .get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled()
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
}

fn tick(h: &mut Window, title: &str) {
    h.run_steps(5);
    h.get_by_label(title).focus();
    h.run_steps(3);
    assert!(
        h.ctx
            .content_rect()
            .contains_rect(h.get_by_label(title).rect()),
        "{title}"
    );
    h.key_press(egui::Key::Space);
    h.run_steps(3);
}

fn question(h: &mut Window) {
    let before = counts(h.state());
    ready(h);
    let run = h.get_by_label("Run and compare");
    assert!(!run.accesskit_node().is_disabled(), "{}", words(h));
    assert!(h.ctx.content_rect().contains_rect(run.rect()));
    if before == (0, 0) {
        run.focus();
        h.step();
        h.key_press(egui::Key::Enter);
    } else {
        run.click();
    }
    for _ in 0..150 {
        h.step();
        if h.query_by_label("Start runs").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    h.run_steps(4);
    assert!(
        h.ctx
            .content_rect()
            .contains_rect(h.get_by_label("Start runs").rect())
    );
    assert_eq!(before, counts(h.state()));
}

#[test]
fn missing_first_run_repeat_and_restart() {
    let _window = one_window();
    let (app, dir) = project("missing-pair", "compare");
    let mut h = page(app);
    ready(&mut h);
    for dark in [false, true] {
        h.state_mut().settings.dark = dark;
        h.run_steps(5);
        picture(&mut h, &format!("missing-empty-{dark}"));
        question(&mut h);
        picture(&mut h, &format!("missing-question-{dark}"));
        press(&mut h, "Cancel");
    }
    run(&mut h);
    settled(&mut h);
    until(&mut h, "checked", |a| a.validation.missing.checked());
    tick(&mut h, "HEC-RAS");
    question(&mut h);
    press(&mut h, "Start runs");
    settled(&mut h);
    if h.query_all_by_label("Dismiss").next().is_some() {
        press(&mut h, "Dismiss");
    }
    until(&mut h, "result records", |a| a.validation.missing.checked());
    picture(&mut h, "missing-complete");
    assert_eq!(
        h.state().validation.pair,
        [0, 1],
        "show the pair before repeats"
    );
    assert_eq!(counts(h.state()), (2, 1));
    let p = &h.state().validation;
    assert!(p.entries[p.pair[0]].hec && !p.entries[p.pair[1]].hec);
    assert_eq!(p.entries.iter().filter(|e| e.repeat).count(), 1);
    let table = p
        .table
        .clone()
        .unwrap_or_else(|| panic!("automatic comparison {:?} {:?}", p.error, p.notice));
    assert_eq!(table.files.len(), 3);
    h.run_steps(10);
    assert!(Arc::ptr_eq(
        &table,
        h.state().validation.table.as_ref().unwrap()
    ));
    assert!(
        h.get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled()
    );
    drop(h);
    let mut app = App::new(Settings::default());
    app.engine = None;
    app.hold_maps = true;
    open(&mut app, &dir.join("M.prj"));
    app.make.tools = Some(Job::Ready(native::Tools::default()));
    let mut h = page(app);
    assert!(h.state().validation.table.is_none());
    press(&mut h, "Compare");
    wait(&mut h, "manual", |a| a.validation.work.is_none());
    assert!(h.state().validation.table.is_some());
    drop(h);
    remove(dir);
}

fn until(h: &mut Window, what: &str, done: impl Fn(&App) -> bool) {
    let start = std::time::Instant::now();
    while !done(h.state()) {
        assert!(
            start.elapsed() < Duration::from_secs(24),
            "{what} {}",
            words(h)
        );
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    h.run_steps(5);
}

#[test]
fn missing_leaves_out_only_what_cannot_run() {
    let _window = one_window();
    for (mode, expected) in [
        ("refuse", (1, 0)),
        ("refuse when run", (1, 1)),
        ("no engine", (1, 0)),
        ("no native", (0, 1)),
        ("no python", (0, 1)),
        ("neither", (0, 0)),
        ("hold", (0, 1)),
    ] {
        let (mut app, dir) = project(
            &format!("missing-{mode}"),
            if matches!(mode, "refuse" | "refuse when run" | "hold") {
                mode
            } else {
                "compare"
            },
        );
        if matches!(mode, "no engine" | "neither") {
            app.engine = None;
            app.about = None;
        }
        if matches!(mode, "no native" | "neither") {
            app.make.tools = Some(Job::Ready(native::Tools::default()));
        }
        if mode == "no python"
            && let Some(Job::Ready(t)) = &mut app.make.tools
        {
            t.python = None;
        }
        let mut h = page(app);
        if mode == "neither" {
            until(&mut h, "checked both", |a| a.validation.missing.checked());
            let said = words(&h);
            assert!(
                said.contains("HEC-RAS") && said.contains("Engine was not found"),
                "{said}"
            );
            assert!(
                h.get_by_label("Run and compare")
                    .accesskit_node()
                    .is_disabled()
            );
        } else {
            question(&mut h);
            press(&mut h, "Start runs");
            if mode == "hold" {
                until(&mut h, "running", |a| a.active("p02").is_some());
                press(&mut h, "Stop solver");
            }
            until(&mut h, mode, |a| {
                counts(a) == expected && !a.busy() && !a.make.working()
            });
        }
        assert_eq!(counts(h.state()), expected, "{mode}");
        assert!(h.state().validation.table.is_none());
        drop(h);
        remove(dir);
    }
}

#[test]
fn missing_uses_the_found_file_and_only_the_new_attempt() {
    let _window = one_window();
    let (mut app, dir) = project("missing-found", "compare");
    let prj = dir.join("M.prj");
    let found = dir.join("M.p02.hdf");
    crate::validate_tests::result(&found, 0., false);
    open(&mut app, &prj);
    let mut h = page(app);
    question(&mut h);
    press(&mut h, "Start runs");
    until(&mut h, "pair", |a| a.validation.table.is_some());
    assert_eq!(counts(h.state()), (0, 1));
    until(&mut h, "record checked", |a| a.validation.missing.checked());
    assert!(
        h.get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled()
    );
    let original = h.state().runs[0].clone();
    for field in ["plan", "version", "solver", "threads"] {
        let r = &mut h.state_mut().runs[0];
        match field {
            "plan" => r.plan = "p01".into(),
            "version" => r.report["engine_report"]["version"] = "different".into(),
            "solver" => r.report["engine_report"]["solver"] = Solver::Amg.flag().into(),
            _ => r.arguments[5] = "99".into(),
        }
        h.run_steps(3);
        assert!(
            !h.get_by_label("Run and compare")
                .accesskit_node()
                .is_disabled(),
            "{field}"
        );
        h.state_mut().runs[0] = original.clone();
    }
    h.run_steps(3);
    assert_eq!(
        h.state().validation.table.as_ref().unwrap().files[0].path,
        found
    );
    let first = h.state().runs[0].output.clone().unwrap();
    h.state_mut().runs[0].started_unix += 86400;
    tick(&mut h, "Fast Unsteady Engine");
    question(&mut h);
    press(&mut h, "Start runs");
    until(&mut h, "second pair", |a| {
        a.validation
            .table
            .as_ref()
            .is_some_and(|t| t.files[1].path != first)
    });
    assert_eq!(counts(h.state()), (0, 2));
    assert_eq!(
        h.state().validation.table.as_ref().unwrap().files[1].path,
        *h.state().runs[0].output.as_ref().unwrap()
    );
    drop(h);
    remove(dir);
}

#[test]
fn missing_never_restarts_an_unsettled_attempt() {
    let _window = one_window();
    let (mut app, dir) = project("missing-unknown", "compare");
    let prj = dir.join("M.prj");
    let path = crate::runs_tests::earlier(&prj, "p02", "attempt", "unknown", 1);
    let record = path.with_file_name("run.json");
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    json["attempt"] = "a".repeat(32).into();
    json["computer"] = "elsewhere".into();
    fs::write(record, json.to_string()).unwrap();
    open(&mut app, &prj);
    assert!(app.runs[0].unresolved());
    let mut h = page(app);
    until(&mut h, "unknown", |a| a.validation.missing.checked());
    picture(&mut h, "leftovers unknown small");
    let why = h.get_by_label_contains("It isn't known whether").rect();
    assert!(
        why.bottom() < h.get_by_label("Run and compare").rect().top(),
        "{why:?}"
    );
    assert!(
        h.get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(counts(h.state()), (0, 1));
    drop(h);
    remove(dir);
}

fn solver_folder(h: &mut Window) -> PathBuf {
    let dir = h.state().project.as_ref().unwrap().runs_dir();
    let folder = || {
        fs::read_dir(&dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.join("engine.stderr").exists() && !p.join("go").exists())
    };
    until(h, "solver started", |_| folder().is_some());
    folder().unwrap()
}

fn release_solver(h: &mut Window) {
    fs::write(solver_folder(h).join("go"), "finish").unwrap();
}

fn settled(h: &mut Window) {
    until(h, "all runs", |a| {
        a.before.is_none()
            && a.batch.is_none()
            && !a.busy()
            && !a.make.working()
            && a.validation.work.is_none()
    });
}

#[test]
fn missing_inputs_and_choices_stay_bound_to_the_question() {
    let _window = one_window();
    for change in ["geometry", "plan", "solver"] {
        let (app, dir) = project(&format!("missing-edited-{change}"), "hold pair");
        let mut h = page(app);
        question(&mut h);
        press(&mut h, "Start runs");
        let _ = solver_folder(&mut h);
        match change {
            "geometry" => {
                fs::write(dir.join("M.g01"), "Geom Title=Edited\n").unwrap();
            }
            "plan" => press(&mut h, "p01  Small storm"),
            _ => {
                assert!(
                    h.get_by_label("Fast Unsteady Engine")
                        .accesskit_node()
                        .is_disabled()
                );
                assert!(h.get_by_label("Solver").accesskit_node().is_disabled());
            }
        }
        release_solver(&mut h);
        settled(&mut h);
        assert_eq!(
            h.state().validation.table.is_some(),
            change == "solver",
            "{change}"
        );
        assert_eq!(h.state().runs.len(), 1);
        if change == "geometry" {
            h.get_by_label_contains("files changed");
        } else {
            assert_eq!(counts(h.state()), (1, 1));
        }
        drop(h);
        remove(dir);
    }
}

#[test]
fn missing_changed_source_needs_new_runs_but_a_date_does_not() {
    let _window = one_window();
    let (app, dir) = project("missing-source", "compare");
    let mut h = page(app);
    question(&mut h);
    press(&mut h, "Start runs");
    settled(&mut h);
    assert_eq!(counts(h.state()), (1, 1));
    let path = dir.join("M.g01");
    let f = fs::File::options().write(true).open(&path).unwrap();
    let was = f.metadata().unwrap().modified().unwrap();
    f.set_modified(was + Duration::from_secs(60)).unwrap();
    read_again(&mut h);
    until(&mut h, "same inputs", |a| a.validation.missing.checked());
    assert!(
        h.get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled()
    );
    fs::write(&path, "Geom Title=Edited\nMann=0.045\n").unwrap();
    f.set_modified(was).unwrap();
    drop(f);
    read_again(&mut h);
    ready(&mut h);
    let note = "M.g01 has changed since";
    assert_eq!(
        h.state()
            .validation
            .entries
            .iter()
            .filter(|e| e.note.as_deref() == Some(note))
            .count(),
        2
    );
    assert!(words(&h).contains(note));
    question(&mut h);
    h.get_by_label_contains("Pre-compute with");
    press(&mut h, "Start runs");
    settled(&mut h);
    assert_eq!(
        counts(h.state()),
        (2, 2),
        "{:?}",
        h.state().validation.notice
    );
    assert!(
        h.state().validation.table.is_some(),
        "{:?}",
        h.state().validation.error
    );
    drop(h);
    remove(dir);
}

#[test]
fn missing_leaves_an_open_table_to_the_person() {
    let _window = one_window();
    let (app, dir) = project("missing-settings", "hold pair");
    let mut h = page(app);
    question(&mut h);
    press(&mut h, "Start runs");
    release_solver(&mut h);
    settled(&mut h);
    let before = h
        .state()
        .validation
        .table
        .clone()
        .expect("first comparison");
    until(&mut h, "checked", |a| a.validation.missing.checked());
    tick(&mut h, "Fast Unsteady Engine");
    question(&mut h);
    press(&mut h, "Start runs");
    let _ = solver_folder(&mut h);
    press(&mut h, "Tolerances");
    assert!(h.state().validation.limits.is_some());
    release_solver(&mut h);
    settled(&mut h);
    assert_eq!(counts(h.state()), (1, 2));
    assert!(Arc::ptr_eq(
        &before,
        h.state().validation.table.as_ref().unwrap()
    ));
    drop(h);
    remove(dir);
}

#[test]
fn keep_mesh_for_both_jobs_in_validate() {
    let _window = one_window();
    let (mut app, dir) = project("mesh-compare", "compare");
    fs::remove_file(dir.join("M.p02.tmp.hdf")).unwrap();
    fs::write(
        dir.join("M.g01"),
        "Geom Title=Before\nStorage Area Is2D=-1\n",
    )
    .unwrap();
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    question(&mut h);
    press(&mut h, "Keep the 2D mesh");
    assert!(!h.state().make.working());
    press(&mut h, "Start runs");
    settled(&mut h);
    let project = h.state().project.as_ref().unwrap();
    let runs = native::runs(&project.runs_dir(), &project.path);
    assert_eq!(runs.len(), 2);
    let table = h.state().validation.table.as_ref().unwrap();
    let i = table.files.iter().position(hec).unwrap();
    let header = format!("{}  {}", table::side(i), table::summary(table, i));
    h.get_by_label(&header).click();
    h.run_steps(8);
    let mesh = h.get_by_label("Keep the 2D mesh: on").rect();
    assert!(mesh.max.y < h.get_by_label("What").rect().min.y, "{mesh:?}");
    picture(&mut h, "mesh validate");
    for run in runs {
        let data = fs::read(run.folder.join("run.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&data).unwrap()["mesh_kept"],
            true
        );
    }
    close_test(h);
}

#[test]
fn missing_prepares_once_before_the_first_solver_run() {
    let _window = one_window();
    let (mut app, dir) = project("missing-unprepared", "compare");
    fs::remove_file(dir.join("M.p02.tmp.hdf")).unwrap();
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    question(&mut h);
    h.get_by_label_contains("Pre-compute with");
    h.get_by_label("The engine can ask for a permission after Pre-compute.");
    assert!(!h.state().make.working());
    press(&mut h, "Start runs");
    settled(&mut h);
    assert_eq!(counts(h.state()), (1, 1));
    assert!(
        h.state().validation.table.is_some(),
        "{:?}",
        h.state().validation.error
    );
    drop(h);
    remove(dir);
}

/// Everything that can be read on the page: plain text is the value of its node and not its label.
fn words(h: &Window) -> String {
    let all = h.query_all(egui_kittest::kittest::by());
    let all = all.filter_map(|n| {
        let n = n.accesskit_node();
        n.label().filter(|l| !l.is_empty()).or_else(|| n.value())
    });
    all.collect::<Vec<_>>().join("\n")
}

/// Lines go in before the files of the plan are made, so these are newer than the plan.
fn with_lines(name: &str, mode: &str, lines: &str) -> (App, PathBuf) {
    let (mut app, dir) = project(name, mode);
    let plan = dir.join("M.p02");
    let text = fs::read_to_string(&plan).unwrap();
    fs::write(&plan, text + lines).unwrap();
    does(&dir, "02", mode);
    open(&mut app, &dir.join("M.prj"));
    (app, dir)
}

fn run(h: &mut Window) -> String {
    question(h);
    let said = words(h);
    press(h, "Start runs");
    said
}

/// The roughness was edited after Pre-compute. The page Plans says so.
#[test]
fn missing_a1_old_prepared_files_are_not_compared_with_a_new_hec_ras_run() {
    let _window = one_window();
    let (mut app, dir) = project("repair-a1", "compare");
    let g = dir.join("M.g01");
    fs::write(&g, "Geom Title=Edited\nMann=0.09\n").unwrap();
    let ago = |file: &std::path::Path, minutes: u64| {
        let f = fs::File::options().write(true).open(file).unwrap();
        let then = std::time::SystemTime::now() - Duration::from_secs(60 * minutes);
        f.set_modified(then).unwrap();
    };
    for e in fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_file())
    {
        ago(&e.path(), 60);
    }
    ago(&g, 10);
    open(&mut app, &dir.join("M.prj"));
    let Input::Ready { newer_sources, .. } = &app.project.as_ref().unwrap().plans[1].input else {
        panic!("not prepared")
    };
    assert!(!newer_sources.is_empty());
    let mut h = page(app);
    ready(&mut h);
    let said = run(&mut h);
    settled(&mut h);
    assert!(
        said.contains("Pre-compute with") && said.contains("Edited since"),
        "results of different inputs were compared by themselves, and nothing said so"
    );
    close_test(h);
}

/// Stop on the page Plans: "Stops the runs that are going and those that wait".
#[test]
fn missing_a3_stop_on_plans_starts_nothing_afterwards() {
    let _window = one_window();
    let (app, log) = logged_solver("repair-a3", "", "hold pair");
    let mut h = page(app);
    run(&mut h);
    let _ = solver_folder(&mut h);
    press(&mut h, "Plans");
    h.run_steps(5);
    press(&mut h, "Stop");
    settled(&mut h);
    assert!(starts(&log).is_empty(), "HEC-RAS was started after Stop");
    close_test(h);
}

fn asked(name: &str, authored: &str, prepared: bool, installed: &[&str]) -> (String, String) {
    let (mut app, dir) = with_hec_ras(name);
    let plan = dir.join("M.p02");
    let text = fs::read_to_string(&plan).unwrap();
    fs::write(&plan, text.replace("6.41", authored) + "Then=compare\n").unwrap();
    does(&dir, "02", "compare");
    if !prepared {
        fs::remove_file(dir.join("M.p02.tmp.hdf")).unwrap();
    }
    if let Some(Job::Ready(t)) = &mut app.make.tools {
        t.releases.retain(|r| installed.contains(&r.name.as_str()));
        if installed.contains(&"6.0") {
            let mut r = t.releases[0].clone();
            r.name = "6.0".into();
            t.releases.insert(0, r);
        }
        for r in &mut t.releases {
            r.exe = PathBuf::from(&r.name);
        }
    }
    app.hold_maps = true;
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    ready(&mut h);
    let a = h.state();
    let p = &a.project.as_ref().unwrap().plans[1];
    let plans = a
        .runner(p, native::Task::Prepare, None)
        .1
        .unwrap_or_default();
    question(&mut h);
    let said = words(&h);
    let said = said
        .lines()
        .filter(|l| {
            ["Run F", "Run H", "Pre-c", "Use t", "left "]
                .iter()
                .any(|s| l.contains(s))
        })
        .collect::<Vec<_>>()
        .join(" | ");
    close_test(h);
    (said, plans)
}

/// Both sides in one version, unless the question says that they differ.
#[test]
fn missing_a4_versions_without_a_choice() {
    let _window = one_window();
    let all = ["6.4.1", "6.6", "7.0.2"];
    let mut wrong = Vec::new();
    for (n, (authored, prepared, installed)) in [
        ("6.60", true, &all[..]),
        ("6.41", true, &all[..]),
        ("7.02", true, &all[..]),
        ("6.60", true, &["7.0.2"][..]),
        ("5.10", true, &["6.0", "6.6", "7.0.2"][..]),
        ("6.60", false, &all[..]),
        ("6.41", false, &all[..]),
        ("7.02", false, &all[..]),
    ]
    .into_iter()
    .enumerate()
    {
        let (said, plans) = asked(&format!("repair-a4-{n}"), authored, prepared, installed);
        if prepared && installed.contains(&"6.6") {
            assert!(
                said.contains("as 6.6") && said.contains("Run HEC-RAS 6.6"),
                "{said}"
            );
        }
        if !prepared && !said.contains(&format!("{plans} first")) {
            wrong.push(format!(
                "{n}: prepares as another version than the page Plans ({plans})"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A model with a list of layers, as every real one has. HEC-RAS was started on the page Plans.
fn waits_for_plans(name: &str, layers: bool) {
    let _window = one_window();
    let (mut app, dir) = with_lines(name, "compare", "Fake=slow\n");
    if layers {
        fs::write(
            dir.join("M.rasmap"),
            "<RASMapper><Version>2.0.0</Version></RASMapper>",
        )
        .unwrap();
    }
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    ready(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().run_in_hec_ras(&[1], &ctx);
    wait(&mut h, "HEC-RAS computes", |a| a.make.work.is_some());
    h.run_steps(5);
    assert!(
        h.get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled()
    );
    settled(&mut h);
    run(&mut h);
    settled(&mut h);
    let after = words(&h);
    assert!(
        h.state()
            .project
            .as_ref()
            .unwrap()
            .hec_ras_runs
            .iter()
            .any(|r| r.status() == Status::Written),
        "the run itself was good"
    );
    assert!(
        !after.contains("did not write the requested result"),
        "says that HEC-RAS wrote no result, although it did"
    );
    assert!(h.state().validation.table.is_some(), "not compared");
    close_test(h);
}

#[test]
fn missing_a5_uses_finished_run_on_plans_with_a_list_of_layers() {
    waits_for_plans("repair-a5", true);
}

/// The same without that list, as a control.
#[test]
fn missing_a5_uses_finished_run_on_plans_without_one() {
    waits_for_plans("repair-a5-control", false);
}

/// RAS Mapper saves its list with the part of the map in view, and HEC-RAS the open plan in the project.
#[test]
fn missing_a6_a_look_into_hec_ras_does_not_change_the_plan() {
    let _window = one_window();
    let mut wrong = Vec::new();
    for what in ["view", "open plan", "nothing"] {
        let (mut app, dir) = project(&format!("repair-a6-{what}"), "compare");
        let map = dir.join("M.rasmap");
        let view = |x: u32| {
            format!(
                "<RASMapper><Version>2.0.0</Version><CurrentView><MaxX>{x}</MaxX></CurrentView></RASMapper>"
            )
        };
        fs::write(&map, view(1)).unwrap();
        open(&mut app, &dir.join("M.prj"));
        let mut h = page(app);
        run(&mut h);
        settled(&mut h);
        assert!(h.state().validation.table.is_some());
        let prj = dir.join("M.prj");
        match what {
            "view" => fs::write(&map, view(2)).unwrap(),
            "open plan" => {
                let text = fs::read_to_string(&prj).unwrap();
                fs::write(&prj, text.replace("Current Plan=p02", "Current Plan=p01")).unwrap();
            }
            _ => {}
        }
        read_again(&mut h);
        until(&mut h, "checked", |a| a.validation.missing.checked());
        let n = h
            .query_all_by_label_contains("The plan has changed since")
            .count();
        if n > 0 {
            wrong.push((what, n));
        }
        close_test(h);
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The list of layers names a terrain that isn't on this computer. The page Plans runs such a plan.
#[test]
fn missing_a7_a_missing_layer_does_not_stop_what_can_run() {
    let _window = one_window();
    let (mut app, dir) = project("repair-a7", "compare");
    fs::write(
        dir.join("M.rasmap"),
        r#"<RASMapper><Terrains><Layer Name="T" Type="TerrainLayer" Filename=".\Terrain\t.hdf" /></Terrains></RASMapper>"#,
    )
    .unwrap();
    open(&mut app, &dir.join("M.prj"));
    assert!(
        app.not_now(&[&app.project.as_ref().unwrap().plans[1]])
            .is_none()
    );
    let mut h = page(app);
    ready(&mut h);
    assert!(
        !h.get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled(),
        "nothing can be run"
    );
    close_test(h);
}

/// Two plans of different versions were sent to HEC-RAS with one yes.
#[test]
fn missing_a9_records_of_two_plans_do_not_mix() {
    let _window = one_window();
    let (mut app, _dir) = project("repair-a9", "compare");
    app.make.release = None;
    let mut h = harness(app);
    let ctx = h.ctx.clone();
    let p = h.state().project.clone().unwrap();
    let two = [&p.plans[0], &p.plans[1]];
    let texts = two.map(|x| native::Texts::of(&p.path, &x.path));
    h.state_mut()
        .enqueue([], &two, &native::Texts::all(&texts), false, &ctx);
    wait(&mut h, "both", |a| counts(a).0 == 2 && !a.make.working());
    let a = h.state();
    let p = a.project.as_ref().unwrap();
    for r in &p.hec_ras_runs {
        let plan = p.plans.iter().find(|x| x.number == r.plan).unwrap();
        let same = r.same_model(&native::Texts::comparison(&p.path, &plan.path).unwrap());
        assert_eq!(same, Some(Ok(())), "{}: nothing was changed", r.plan);
    }
    close_test(h);
}

/// HEC-RAS 6.6 computes the plan, and 7.0.2 is chosen.
#[test]
fn missing_b1_does_not_wait_for_another_version() {
    let _window = one_window();
    let (mut app, _dir) = with_lines("repair-b1", "compare", "Fake=slow\n");
    app.make.release = Some("6.6".into());
    let mut h = page(app);
    ready(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().run_in_hec_ras(&[1], &ctx);
    wait(&mut h, "HEC-RAS computes", |a| a.make.work.is_some());
    h.state_mut().make.release = Some("7.0.2".into());
    h.run_steps(5);
    h.get_by_label_contains("p02 is running");
    assert!(
        h.get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled()
    );
    settled(&mut h);
    close_test(h);
}

/// The plan was edited, and prepared again on the page Plans.
#[test]
fn missing_b2_does_not_prepare_what_was_just_prepared() {
    let _window = one_window();
    let (app, dir) = project("repair-b2", "compare");
    let mut h = page(app);
    run(&mut h);
    settled(&mut h);
    fs::write(dir.join("M.g01"), "Geom Title=Edited\nMann=0.045\n").unwrap();
    read_again(&mut h);
    let ctx = h.ctx.clone();
    let p = h.state().project.clone().unwrap();
    h.state_mut().order(
        &[&p.plans[1]],
        native::Task::Prepare,
        None,
        &native::Texts::default(),
        false,
        &ctx,
    );
    wait(&mut h, "prepared", |a| !a.make.working());
    let said = run(&mut h);
    assert!(!said.contains("Pre-compute with"), "prepared twice");
    close_test(h);
}

/// Rule 2.7a: the first of HEC-RAS's runs is the one that is compared.
#[test]
fn missing_b3_the_repeat_does_not_become_the_first() {
    let _window = one_window();
    let (app, _dir) = project("repair-b3", "compare");
    let mut h = page(app);
    ready(&mut h);
    run(&mut h);
    settled(&mut h);
    until(&mut h, "checked", |a| a.validation.missing.checked());
    tick(&mut h, "HEC-RAS");
    run(&mut h);
    settled(&mut h);
    let first = h.state().validation.table.as_ref().unwrap().files[0]
        .path
        .clone();
    until(&mut h, "checked", |a| a.validation.missing.checked());
    tick(&mut h, "Fast Unsteady Engine");
    run(&mut h);
    settled(&mut h);
    let table = h.state().validation.table.clone().unwrap();
    assert_eq!(table.files[0].path, first, "compared with the repeat");
    assert_eq!(
        h.state()
            .validation
            .entries
            .iter()
            .filter(|e| e.repeat)
            .count(),
        1
    );
    close_test(h);
}

/// Use the release written in the result file.
#[test]
fn missing_b4_says_the_version_of_a_found_result() {
    let _window = one_window();
    let (mut app, dir) = project("repair-b4", "compare");
    crate::validate_tests::result(&dir.join("M.p02.hdf"), 0., false);
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    let said = run(&mut h);
    settled(&mut h);
    assert!(h.state().validation.table.is_some());
    assert!(said.contains("Use the HEC-RAS 7.0.2"));
    close_test(h);
}

fn logged(name: &str, lines: &str) -> (App, PathBuf) {
    logged_solver(name, lines, "compare")
}
fn logged_solver(name: &str, lines: &str, mode: &str) -> (App, PathBuf) {
    let log = std::env::temp_dir().join(format!("{name}-{}.starts", std::process::id()));
    let _ = fs::remove_file(&log);
    let (app, _) = with_lines(name, mode, &format!("{lines}Fake log={}\n", log.display()));
    (app, log)
}

fn starts(log: &std::path::Path) -> Vec<String> {
    let text = fs::read_to_string(log).unwrap_or_default();
    text.lines().map(String::from).collect()
}

/// Counts what the stand-in was really started with, and not the records.
#[test]
fn missing_d1_stop_hec_ras() {
    let _window = one_window();
    let (app, log) = logged("repair-d1", "Fake=slow\n");
    let mut h = page(app);
    ready(&mut h);
    let said = run(&mut h);
    assert!(!said.contains("once more"), "{said}");
    wait(&mut h, "HEC-RAS computes", |a| {
        a.make.computes() && a.make.work.is_some() && !starts(&log).is_empty()
    });
    let lock = log.with_extension("child");
    wait(&mut h, "HEC-RAS child", |_| {
        fs::File::open(&lock)
            .is_ok_and(|f| matches!(f.try_lock(), Err(fs::TryLockError::WouldBlock)))
    });
    let before = starts(&log);
    press(&mut h, "Stop HEC-RAS");
    settled(&mut h);
    fs::File::open(lock)
        .unwrap()
        .try_lock()
        .expect("HEC-RAS child still running after Stop");
    h.get_by_label(STOPPED);
    let after = starts(&log);
    assert_eq!(before, after, "HEC-RAS was started again after Stop");
    close_test(h);
}

#[test]
fn missing_d2_hec_ras_fails() {
    let _window = one_window();
    let (app, log) = logged("repair-d2", "Fake=fails\n");
    let mut h = page(app);
    ready(&mut h);
    let said = run(&mut h);
    assert!(!said.contains("once more"), "{said}");
    settled(&mut h);
    let all = starts(&log);
    assert_eq!(all.len(), 1, "a run that failed was repeated");
    h.get_by_label("Choose the results and press Compare when ready.");
    close_test(h);
}

fn again(name: &str, lines: &str) {
    let _window = one_window();
    let (app, _log) = logged(name, lines);
    let mut h = page(app);
    run(&mut h);
    settled(&mut h);
    assert!(h.state().validation.table.is_some(), "{}", words(&h));
    until(&mut h, "checked", |a| a.validation.missing.checked());
    h.run_steps(5);
    let page = words(&h);
    let missing = page.contains("No result yet");
    let can = !h
        .get_by_label("Run and compare")
        .accesskit_node()
        .is_disabled();
    if can {
        run(&mut h);
        settled(&mut h);
    }
    assert!(!can && !missing, "{}", page);
    close_test(h);
}

/// The result of HEC-RAS is whole, as a real one is, so the engine can start from it.
#[test]
fn missing_d3_the_run_just_compared_is_there() {
    again("repair-d3", "Fake=whole\n");
}

#[test]
fn missing_d4_the_run_just_compared_is_there_control() {
    again("repair-d4", "");
}

/// The same, where HEC-RAS and the engine go by one version.
#[test]
fn missing_d5_the_run_just_compared_is_there_in_one_version() {
    let _window = one_window();
    let (mut app, _log) = logged("repair-d5", "Fake=whole\n");
    app.make.release = Some("6.6".into());
    let mut h = page(app);
    run(&mut h);
    settled(&mut h);
    assert!(h.state().validation.table.is_some(), "{}", words(&h));
    until(&mut h, "checked", |a| a.validation.missing.checked());
    h.run_steps(5);

    let page = words(&h);
    assert!(!page.contains("The plan has changed since"), "changed");
    assert!(!page.contains("No result yet"), "missing");
    close_test(h);
}

fn held_pair(name: &str) -> (Window, PathBuf) {
    let (app, dir) = project(name, "hold pair");
    let mut h = page(app);
    run(&mut h);
    solver_folder(&mut h);
    (h, dir)
}
fn replace_but_keep_date(path: &Path, write: impl FnOnce()) {
    let file = fs::File::options().write(true).open(path).unwrap();
    let time = file.metadata().unwrap().modified().unwrap();
    write();
    file.set_modified(time).unwrap();
}
#[test]
fn missing_guard_01_replaced_reference() {
    let _window = one_window();
    let (mut app, dir) = project("reference-replaced", "hold pair");
    let path = dir.join("M.p02.hdf");
    crate::validate_tests::result(&path, 0., false);
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    run(&mut h);
    solver_folder(&mut h);
    replace_but_keep_date(&path, || crate::validate_tests::result(&path, 0.2, false));
    release_solver(&mut h);
    settled(&mut h);
    assert!(
        h.state().validation.table.is_none(),
        "compared a different reference"
    );
    assert!(words(&h).contains("files changed"), "{}", words(&h));
    close_test(h);
}
#[test]
fn missing_guard_02_replaced_preparation() {
    let _window = one_window();
    let (mut h, dir) = held_pair("preparation-replaced");
    let path = dir.join("M.p02.tmp.hdf");
    replace_but_keep_date(&path, || does(&dir, "02", "compare"));
    release_solver(&mut h);
    settled(&mut h);
    assert!(
        h.state().validation.table.is_none(),
        "compared despite changed prepared inputs"
    );
    assert!(words(&h).contains("files changed"), "{}", words(&h));
    close_test(h);
}
#[test]
fn missing_guard_03_unexpected_solver_version() {
    let _window = one_window();
    let (mut h, _) = held_pair("unexpected-solver");
    h.state_mut().batch.as_mut().unwrap().version = "other".into();
    release_solver(&mut h);
    settled(&mut h);
    assert_eq!(counts(h.state()), (1, 1));
    assert!(
        h.state().validation.table.is_none(),
        "accepted a solver version that was not requested"
    );
    close_test(h);
}
#[test]
fn missing_guard_04_unexpected_hec_ras_version() {
    let _window = one_window();
    let (app, _) = with_lines("unexpected-hec", "compare", "Fake=slow\n");
    let mut h = page(app);
    run(&mut h);
    until(&mut h, "native run", |a| a.make.computes());
    h.state_mut().batch.as_mut().unwrap().release = "other".into();
    settled(&mut h);
    assert_eq!(counts(h.state()), (1, 1));
    assert!(
        h.state().validation.table.is_none(),
        "accepted a release that was not requested"
    );
    close_test(h);
}
#[test]
fn missing_guard_05_picking_another_release() {
    let _window = one_window();
    let (app, _) = project("changed-release", "compare");
    let mut h = page(app);
    run(&mut h);
    settled(&mut h);
    until(&mut h, "checked", |a| a.validation.missing.checked());
    assert!(h.state().validation.table.is_some());
    h.state_mut().make.release = Some("6.6".into());
    h.run_steps(4);
    assert!(
        !h.get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled(),
        "used the old release"
    );
    close_test(h);
}
#[test]
fn missing_guard_09_no_repeat_without_first() {
    let _window = one_window();
    let (app, _) = project("no-first", "compare");
    let mut h = page(app);
    ready(&mut h);
    tick(&mut h, "HEC-RAS");
    h.run_steps(4);
    assert!(h.query_by_label("HEC-RAS once more").is_none());
    let text = run(&mut h);
    assert!(!text.contains("not selected"));
    settled(&mut h);
    assert_eq!(counts(h.state()), (0, 1));
    assert!(!words(&h).contains("not selected"));
    close_test(h);
}
#[test]
fn missing_guard_10_left_and_returned() {
    let _window = one_window();
    let (mut h, _) = held_pair("left-returned");
    press(&mut h, "Plans");
    h.run_steps(3);
    press(&mut h, "Validate");
    release_solver(&mut h);
    settled(&mut h);
    assert_eq!(counts(h.state()), (1, 1));
    assert!(h.state().validation.table.is_some(), "{}", words(&h));
    close_test(h);
}
#[test]
fn missing_guard_11_refused_after_preparation() {
    let _window = one_window();
    let (mut app, dir) = project("refused-after", "compare");
    let plan = dir.join("M.p02");
    fs::write(
        &plan,
        fs::read_to_string(&plan)
            .unwrap()
            .replace("Then=compare", "Then=refuse\nFake=whole"),
    )
    .unwrap();
    fs::remove_file(dir.join("M.p02.tmp.hdf")).unwrap();
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    ready(&mut h);
    tick(&mut h, "HEC-RAS");
    assert!(run(&mut h).contains("Pre-compute with"));
    settled(&mut h);
    assert_eq!(h.state().runs.len(), 0, "started a refused solver");
    let a = h.state();
    let key = a.key_of(&a.project.as_ref().unwrap().plans[1]).unwrap();
    assert!(
        a.answer(&key, Solver::Faer)
            .is_some_and(|s| matches!(s,Ok(a) if !a.supported)),
        "{}",
        words(&h)
    );
    assert!(key.input.is_file());
    close_test(h);
}
#[test]
fn missing_guard_12_failed_repeat() {
    let _window = one_window();
    let (app, log) = logged("failed-repeat", "Fake=fail repeat\n");
    let mut h = page(app);
    ready(&mut h);
    run(&mut h);
    settled(&mut h);
    until(&mut h, "checked", |a| a.validation.missing.checked());
    tick(&mut h, "HEC-RAS");
    h.state_mut().validation.table = None;
    run(&mut h);
    settled(&mut h);
    assert_eq!(starts(&log).len(), 2);
    assert_eq!(h.state().validation.entries.len(), 2);
    assert!(
        h.state().validation.table.is_none(),
        "compared even though a requested repeat failed"
    );
    close_test(h);
}
#[test]
fn missing_large_window_with_notice() {
    let _window = one_window();
    let (app, _) = project("large-window", "hold pair");
    let mut h = sized(app, [1920., 1080.], 1.);
    press(&mut h, "Validate");
    ready(&mut h);
    let at = h.get_by_label("Run and compare").rect();
    run(&mut h);
    solver_folder(&mut h);
    h.get_by_label("The comparison opens here when both results are ready.");
    for dark in [false, true] {
        h.state_mut().settings.dark = dark;
        h.run_steps(4);
        picture(&mut h, &format!("missing-running-{dark}"));
    }
    h.state_mut().report(Notice::General, "Test notice".into());
    h.run_steps(5);
    assert_eq!(at, h.get_by_label("Run and compare").rect());
    release_solver(&mut h);
    settled(&mut h);
    assert_eq!(at, h.get_by_label("Run and compare").rect());
    close_test(h);
}

#[test]
fn missing_older_run_without_result_hash() {
    let _window = one_window();
    let (app, _) = project("missing-legacy", "compare");
    let mut h = page(app);
    ready(&mut h);
    tick(&mut h, "HEC-RAS");
    run(&mut h);
    settled(&mut h);
    assert_eq!(counts(h.state()), (0, 1));
    h.state_mut().runs[0].result_sha256 = None;
    until(&mut h, "legacy files", |a| a.validation.missing.checked());
    run(&mut h);
    settled(&mut h);
    assert_eq!(counts(h.state()), (1, 1));
    assert!(h.state().validation.table.is_some(), "{}", words(&h));
    close_test(h);
}

#[test]
fn missing_found_file_older_than_geometry() {
    let _window = one_window();
    let (mut app, dir) = project("missing-by-date", "compare");
    let result = dir.join("M.p02.hdf");
    crate::validate_tests::result(&result, 0., false);
    let old = std::time::SystemTime::now() - Duration::from_secs(120);
    fs::File::options()
        .write(true)
        .open(&result)
        .unwrap()
        .set_modified(old)
        .unwrap();
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    ready(&mut h);
    assert!(
        words(&h).contains("has changed since (by date)"),
        "{}",
        words(&h)
    );
    question(&mut h);
    h.get_by_label_contains("Run HEC-RAS 7.0.2");
    close_test(h);
}

/// The geometry names a terrain of this size, as RAS Mapper notes it.
fn terrain(dir: &Path, mb: u64) {
    use crate::validate_tests::hdf::{File, Values::Text, texts};
    let mut g = File::default();
    g.say(
        "Geometry",
        "Terrain Filename",
        &[],
        Text(texts(&[".\\T.hdf"])),
    );
    fs::write(dir.join("M.g01.hdf"), g.bytes()).unwrap();
    let mut t = File::default();
    t.say("Terrain/t", "File", &[], Text(texts(&["t.tif"])));
    fs::write(dir.join("T.hdf"), t.bytes()).unwrap();
    let f = fs::File::create(dir.join("t.tif")).unwrap();
    f.set_len(mb << 20).unwrap();
}

fn ago(file: &Path, minutes: u64) {
    let f = fs::File::options().write(true).open(file).unwrap();
    let then = std::time::SystemTime::now() - Duration::from_secs(60 * minutes);
    f.set_modified(then).unwrap();
}

fn all_ago(dir: &Path, minutes: u64) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_file() {
            ago(&e.path(), minutes);
        }
    }
}

fn main_case(
    name: &str,
    by: &str,
    authored: &str,
    installed: &[&str],
    mb: u64,
) -> (Window, PathBuf, PathBuf) {
    let (mut app, log) = logged(name, "Fake=whole\n");
    let prj = app.project.as_ref().unwrap().path.clone();
    let dir = prj.parent().unwrap().to_owned();
    let plan = dir.join("M.p02");
    let text = fs::read_to_string(&plan).unwrap();
    fs::write(
        &plan,
        text.replace(
            "Program Version=7.0.2",
            &format!("Program Version={authored}"),
        ),
    )
    .unwrap();
    fs::remove_file(dir.join("M.p02.tmp.hdf")).unwrap();
    if mb > 0 {
        terrain(&dir, mb);
    }
    all_ago(&dir, 60);
    let fake = app.engine.as_ref().unwrap().exe.clone();
    let done = std::process::Command::new(fake)
        .args(["hec-ras", prj.to_str().unwrap(), by, "compute", "02"])
        .status()
        .unwrap();
    assert!(done.success());
    app.make.release = None;
    if let Some(Job::Ready(t)) = &mut app.make.tools {
        t.releases.retain(|r| installed.contains(&r.name.as_str()));
    }
    open(&mut app, &prj);
    (page(app), log, dir)
}

fn check_stop(name: &str, stop: fn(&mut Window)) {
    let (app, log) = logged_solver(name, "", "hold pair");
    let mut h = page(app);
    run(&mut h);
    let _ = solver_folder(&mut h);
    press(&mut h, "Plans");
    h.run_steps(5);
    stop(&mut h);
    h.run_steps(4);
    settled(&mut h);
    assert!(starts(&log).is_empty());
    close_test(h);
}

fn roomy(test: fn()) {
    let run = std::thread::Builder::new()
        .name(std::thread::current().name().unwrap_or("rev").to_owned())
        .stack_size(64 << 20)
        .spawn(test);
    if let Err(e) = run.unwrap().join() {
        std::panic::resume_unwind(e);
    }
}

#[test]
fn missing_round2_slow_check_for_another_plan() {
    let _window = one_window();
    let (mut app, dir) = project("slow-other", "compare");
    does(&dir, "03", "slow check");
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    press(&mut h, "p03  Large storm after");
    assert_eq!(h.state().selected, 1);
    question(&mut h);
    h.get_by_label("Run and compare p03?");
    assert!(words(&h).contains("Pure Rust as 6.6"), "{}", words(&h));
    close_test(h);
}

#[test]
fn missing_round2_slow_check_for_the_prepared_version() {
    let _window = one_window();
    let (mut app, dir) = project("slow-same", "slow check");
    app.version = Some(Version::V70);
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    question(&mut h);
    assert!(words(&h).contains("Pure Rust as 6.6"), "{}", words(&h));
    close_test(h);
}

#[test]
fn missing_round2_foreign_job_is_never_adopted() {
    let _window = one_window();
    let (app, _) = project("foreign-job", "hold pair");
    let mut h = page(app);
    ready(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().ask_runs(&[1], &[Solver::Faer], &ctx);
    solver_folder(&mut h);
    assert!(
        h.get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label_contains("p02 is running");
    release_solver(&mut h);
    settled(&mut h);
    let said = run(&mut h);
    assert!(said.contains("Use the"));
    settled(&mut h);
    assert_eq!(counts(h.state()), (1, 1));
    close_test(h);
}

#[test]
fn missing_round2_stale_preparation_from_plans() {
    let _window = one_window();
    let (mut app, dir) = project("older-input", "compare");
    let g = dir.join("M.g01");
    fs::write(&g, "Geom Title=Edited\nMann=0.09\n").unwrap();
    all_ago(&dir, 60);
    ago(&g, 10);
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    ready(&mut h);
    press(&mut h, "Plans");
    let ctx = h.ctx.clone();
    h.state_mut().ask_runs(&[1], &[Solver::Faer], &ctx);
    until(&mut h, "run of Plans", |a| a.runs.len() == 1 && !a.busy());
    press(&mut h, "Validate");
    question(&mut h);
    h.get_by_label_contains("Pre-compute with");
    assert!(!words(&h).contains("Use the Fast"));
    close_test(h);
}

#[test]
fn missing_round2_stop_solver_in_validate() {
    let _window = one_window();
    let (mut h, _) = held_pair("stop-here");
    press(&mut h, "Stop solver");
    settled(&mut h);
    assert_eq!(counts(h.state()), (0, 1));
    h.get_by_label("Stopped. Nothing else was started.");
    close_test(h);
}

#[test]
fn missing_round2_stop_in_steps() {
    let _window = one_window();
    roomy(|| {
        check_stop("stop-steps", |h| {
            if h.query_by_label("Stop, Compute").is_none() {
                press(h, "Steps");
                h.run_steps(4);
            }
            h.get_by_label("Stop, Compute").click();
        })
    });
}

#[test]
fn missing_round2_stop_in_runs() {
    let _window = one_window();
    roomy(|| {
        check_stop("stop-in-runs", |h| {
            h.state_mut().below = Some(crate::Tab::Runs);
            h.run_steps(6);
            h.get_all_by_label("Stop").last().unwrap().click();
        })
    });
}

fn found_case(name: &str, by: &str, installed: &[&str]) {
    let (mut h, log, _) = main_case(name, by, "6.60", installed, 0);
    let said = run(&mut h);
    assert!(said.contains(&format!("Use the HEC-RAS {by}")), "{said}");
    settled(&mut h);
    assert!(starts(&log).is_empty());
    assert!(h.state().validation.table.is_some());
    close_test(h);
}
#[test]
fn missing_round2_only_newer_installed() {
    let _window = one_window();
    roomy(|| found_case("only-newer", "6.6", &["7.0.2"]));
}
#[test]
fn missing_round2_older_reference() {
    let _window = one_window();
    roomy(|| found_case("older-ref", "6.4.1", &["6.4.1", "6.6", "7.0.2"]));
}

#[test]
fn missing_round2_solver_alone_reads_no_terrain_at_approval() {
    let _window = one_window();
    let (mut app, dir) = project("solver-alone", "hold pair");
    terrain(&dir, 1);
    crate::validate_tests::result(&dir.join("M.p02.hdf"), 0., false);
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    let said = run(&mut h);
    assert!(said.contains("Use the HEC-RAS"));
    solver_folder(&mut h);
    let untouched = Texts::comparison(&dir.join("M.prj"), &dir.join("M.p02")).unwrap();
    let read = h.state().batch.as_ref().unwrap().model() != &untouched;
    release_solver(&mut h);
    settled(&mut h);
    assert!(!read);
    assert!(h.state().validation.table.is_some());
    close_test(h);
}

#[test]
fn missing_round2_guard13_edit_during_solver_question() {
    let _window = one_window();
    let (app, dir) = project("modal-edit", "compare");
    let mut h = page(app);
    ready(&mut h);
    tick(&mut h, "HEC-RAS");
    question(&mut h);
    fs::write(dir.join("M.g01"), "Geom Title=Edited\n").unwrap();
    press(&mut h, "Start runs");
    settled(&mut h);
    assert_eq!(counts(h.state()), (0, 0));
    assert!(h.state().notices.iter().any(|n| n.1.contains("changed")));
    close_test(h);
}
#[test]
fn missing_round2_guard14_swap_terrain() {
    let _window = one_window();
    let (mut app, dir) = project("swap-terrain", "hold pair");
    terrain(&dir, 1);
    does(&dir, "02", "hold pair");
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    run(&mut h);
    solver_folder(&mut h);
    let path = dir.join("t.tif");
    replace_but_keep_date(&path, || fs::write(&path, vec![1u8; 1 << 20]).unwrap());
    release_solver(&mut h);
    settled(&mut h);
    assert!(h.state().validation.table.is_none());
    h.get_by_label_contains("files changed");
    close_test(h);
}
#[test]
fn missing_round2_guard15_prior_reference() {
    let _window = one_window();
    let (mut app, dir) = project("prior-terrain", "compare");
    terrain(&dir, 1);
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    ready(&mut h);
    tick(&mut h, "Fast Unsteady Engine");
    run(&mut h);
    settled(&mut h);
    let path = dir.join("t.tif");
    replace_but_keep_date(&path, || fs::write(&path, vec![1u8; 1 << 20]).unwrap());
    let said = run(&mut h);
    assert!(said.contains("Use the HEC-RAS"));
    settled(&mut h);
    assert!(h.state().validation.table.is_none());
    h.get_by_label_contains("files changed");
    close_test(h);
}
#[test]
fn missing_round2_guard16_settings_changed() {
    let _window = one_window();
    let (app, _) = project("settings-new", "compare");
    let mut h = page(app);
    question(&mut h);
    h.state_mut().threads += 1;
    press(&mut h, "Start runs");
    settled(&mut h);
    assert_eq!(counts(h.state()), (1, 0));
    close_test(h);
}

#[test]
fn missing_round2_old_solver_keeps_its_own_inputs() {
    let _window = one_window();
    let (app, dir) = project("prepared-again", "compare");
    let mut h = page(app);
    ready(&mut h);
    tick(&mut h, "HEC-RAS");
    run(&mut h);
    settled(&mut h);
    does(&dir, "02", "ok\ncompare");
    read_again(&mut h);
    run(&mut h);
    settled(&mut h);
    assert_eq!(counts(h.state()), (1, 1));
    assert!(h.state().validation.table.is_some());
    close_test(h);
}

#[test]
fn missing_round2_reference_precedes_repeat() {
    let _window = one_window();
    let (app, _) = project("repeat-alone", "compare");
    let mut h = page(app);
    run(&mut h);
    settled(&mut h);
    let first = h.state().validation.table.as_ref().unwrap().files[0]
        .path
        .clone();
    until(&mut h, "read", |a| a.validation.missing.checked());
    tick(&mut h, "HEC-RAS");
    run(&mut h);
    press(&mut h, "Plans");
    settled(&mut h);
    let finish = hold_comparison(&mut h);
    press(&mut h, "p03  Large storm after");
    press(&mut h, "p02  Large storm");
    h.run_steps(3);
    finish();
    settled(&mut h);
    assert_eq!(
        h.state()
            .validation
            .entries
            .iter()
            .filter(|e| e.repeat)
            .count(),
        1
    );
    let table = h.state().validation.table.as_ref().unwrap();
    assert_eq!(table.files[0].path, first);
    assert_eq!(table.files.len(), 3);
    close_test(h);
}

#[test]
fn missing_round2_stop_keeping_results() {
    let _window = one_window();
    let (app, log) = logged("stop-keeping", "Fake=big\n");
    let mut h = page(app);
    run(&mut h);
    until(&mut h, "keeping", |a| {
        a.make
            .now()
            .is_some_and(|s| s.contains("Keeping the results"))
    });
    press(&mut h, "Stop HEC-RAS");
    settled(&mut h);
    assert_eq!(starts(&log).len(), 1);
    h.get_by_label("Stopped. Nothing else was started.");
    assert!(h.state().validation.table.is_none());
    close_test(h);
}

#[test]
fn missing_round2_engine_version_in_the_record() {
    let _window = one_window();
    let (app, dir) = project("earlier-engine", "compare");
    let mut h = page(app);
    ready(&mut h);
    tick(&mut h, "HEC-RAS");
    run(&mut h);
    settled(&mut h);
    h.state_mut().runs[0].report["engine_report"]["version"] = "0.0.1".into();
    fs::remove_file(dir.join("M.p02.tmp.hdf")).unwrap();
    read_again(&mut h);
    let said = run(&mut h);
    settled(&mut h);
    assert!(
        said.contains("Use the Fast Unsteady Engine 0.0.1"),
        "{said}"
    );
    close_test(h);
}
#[test]
fn missing_round2_terrain_date_only() {
    let _window = one_window();
    let (mut app, dir) = project("other-date", "compare");
    terrain(&dir, 1);
    does(&dir, "02", "compare");
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    run(&mut h);
    settled(&mut h);
    assert!(h.state().validation.table.is_some());
    ago(&dir.join("t.tif"), 30);
    read_again(&mut h);
    until(&mut h, "checked", |a| a.validation.missing.checked());
    let page = words(&h);
    assert!(
        page.contains("may have changed (by date)") && !page.contains("t.tif has changed since"),
        "{page}"
    );
    close_test(h);
}

#[test]
fn missing_round2_tools_are_looked_for_meanwhile() {
    let _window = one_window();
    let (app, log) = logged_solver("rev2-f1", "", "hold pair");
    let mut h = page(app);
    run(&mut h);
    let folder = solver_folder(&mut h);
    let ctx = h.ctx.clone();
    let Some(Job::Ready(tools)) = h.state_mut().make.tools.take() else {
        panic!()
    };
    h.state_mut().make.tools = Some(Job::start(&ctx, move || {
        std::thread::sleep(Duration::from_secs(1));
        tools
    }));
    fs::write(folder.join("go"), "finish").unwrap();
    settled(&mut h);
    assert_eq!(
        starts(&log).len(),
        1,
        "HEC-RAS was asked for and never started"
    );
    close_test(h);
}
#[test]
fn missing_round2_absent_land_cover() {
    use crate::validate_tests::hdf::{File, Values::Text, texts};
    let _window = one_window();
    let (mut app, dir) = project("absent-layer", "compare");
    let mut g = File::default();
    g.say(
        "Geometry",
        "Land Cover Filename",
        &[],
        Text(texts(&[".\\gone.hdf"])),
    );
    fs::write(dir.join("M.g01.hdf"), g.bytes()).unwrap();
    does(&dir, "02", "compare");
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);

    run(&mut h);
    settled(&mut h);
    let first = h.state().validation.table.as_ref().unwrap().files[0]
        .path
        .clone();
    for line in ["HEC-RAS", ENGINE] {
        until(&mut h, "checked", |a| a.validation.missing.checked());
        tick(&mut h, line);
        run(&mut h);
        settled(&mut h);
        assert_eq!(
            h.state().validation.table.as_ref().unwrap().files[0].path,
            first
        );
    }
    close_test(h);
}
#[test]
fn missing_medium_window() {
    let _window = one_window();
    let (app, _) = project("medium-window", "compare");
    let mut h = sized(app, [1280., 720.], 1.);
    press(&mut h, "Validate");
    ready(&mut h);
    let at = h.get_by_label("Run and compare").rect();
    run(&mut h);
    settled(&mut h);
    until(&mut h, "checked", |a| a.validation.missing.checked());
    h.run_steps(5);
    assert_eq!(at, h.get_by_label("Run and compare").rect());
    if h.query_by_label("Dismiss").is_some() {
        press(&mut h, "Dismiss");
    }
    h.run_steps(5);
    picture(&mut h, "missing-medium");
    close_test(h);
}

#[test]
fn missing_round2_stop_the_check_and_lock_both_lists() {
    let _window = one_window();
    stop_check(false);
}

#[test]
fn stop_check_on_plans() {
    let _window = one_window();
    stop_check(true);
}

fn stop_check(plans: bool) {
    let (app, _) = project("checking-lists", "compare");
    let mut h = page(app);
    question(&mut h);
    // Hold the read at a known point without depending on disk speed or a large file.
    let mut b = h.state_mut().before.take().unwrap().compare.unwrap();
    let (release, wait) = std::sync::mpsc::channel();
    let progress = Arc::new(AtomicUsize::new(37));
    b.checking = Some(Checking {
        job: Job::start(&h.ctx, move || {
            wait.recv_timeout(Duration::from_secs(10)).ok()
        }),
        percent: progress.clone(),
        stop: Arc::new(AtomicBool::new(false)),
        final_check: false,
    });
    let checked = b.expected.clone();
    h.state_mut().batch = Some(b);
    h.run_steps(5);
    h.get_by_label_contains("Checking terrain, 37");
    for label in ["HEC-RAS version", "Solver", "Run and compare"] {
        assert!(
            h.get_by_label(label).accesskit_node().is_disabled(),
            "{label}"
        );
    }
    if plans {
        press(&mut h, "Plans");
        h.run_steps(4);
        press(&mut h, "Stop checking terrain");
        release.send(checked).unwrap();
        settled(&mut h);
        assert_eq!(counts(h.state()), (0, 0));
        close_test(h);
        return;
    }
    progress.store(101, Relaxed);
    h.run_steps(3);
    h.get_by_label("Checking results…");
    h.get_by_label("Stop").focus();
    h.step();
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    release.send(checked).unwrap();
    settled(&mut h);
    assert_eq!(counts(h.state()), (0, 0));
    h.get_by_label(STOPPED);
    close_test(h);
}

#[test]
fn missing_round2_edit_during_an_independent_run() {
    let _window = one_window();
    let (app, log) = logged("edit-plans", "Fake=slow\n");
    let dir = app
        .project
        .as_ref()
        .unwrap()
        .path
        .parent()
        .unwrap()
        .to_owned();
    let mut h = page(app);
    ready(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().run_in_hec_ras(&[1], &ctx);
    until(&mut h, "HEC-RAS has the copy", |_| !starts(&log).is_empty());
    h.run_steps(5);
    assert!(
        h.get_by_label("Run and compare")
            .accesskit_node()
            .is_disabled()
    );
    fs::write(dir.join("M.g01"), "Geom Title=Edited\n").unwrap();
    settled(&mut h);
    until(&mut h, "finished reading", |a| {
        a.validation.missing.checked()
    });
    let page = words(&h);
    assert!(
        page.contains("changed") && !page.contains("did not write the requested result"),
        "{page}"
    );
    close_test(h);
}

#[test]
fn missing_round2_single_release_does_not_open_a_list() {
    let _window = one_window();
    let (mut app, _) = project("single-release", "compare");
    if let Some(Job::Ready(t)) = &mut app.make.tools {
        t.releases.retain(|r| r.name == "7.0.2");
    }
    let mut h = page(app);
    ready(&mut h);
    assert!(
        h.get_by_label("HEC-RAS version")
            .accesskit_node()
            .is_disabled()
    );
    assert!(!h.get_by_label("HEC-RAS").accesskit_node().is_disabled());
    close_test(h);
}

fn late(name: &str, action: &str, during: bool) {
    let fails = action == "omit failed";
    let action = if fails { "Leave it out" } else { action };
    let (mut app, dir) = project(name, "compare");
    let plan = dir.join("M.p02");
    let text = fs::read_to_string(&plan)
        .unwrap()
        .replace("Then=compare", "Then=breach, compare\nFake=whole\n");
    fs::write(
        plan,
        text + if fails {
            "Fake=fails\n"
        } else if during || action == "Leave it out" {
            "Fake=slow\n"
        } else {
            ""
        },
    )
    .unwrap();
    fs::remove_file(dir.join("M.p02.tmp.hdf")).unwrap();
    open(&mut app, &dir.join("M.prj"));
    let mut h = if during {
        page(app)
    } else {
        let mut h = sized(app, [1280., 720.], 1.);
        press(&mut h, "Validate");
        h
    };
    let said = run(&mut h);
    until(&mut h, "HEC-RAS", |a| {
        if during || action == "Leave it out" && !fails {
            a.make.stage("p02") == Some(true) && a.make.computes()
        } else {
            counts(a).0 == 1 && !a.make.working()
        }
    });
    assert!(h.state().batch.is_some(), "{}", words(&h));
    assert_eq!(counts(h.state()).1, 0);
    h.get_by_label_contains("breaches. Results may differ");
    h.get_by_label_contains("0.10 ft");
    h.get_by_label("Why?");
    assert!(said.contains("permission after Pre-compute."));
    let allow = "Allow and run";
    for button in [allow, "Leave it out"] {
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label(button).rect())
        );
    }
    if !during {
        let at = h.get_by_label(allow).rect();
        until(&mut h, "HEC-RAS finished", |a| {
            counts(a).0 == 1 && !a.make.working() && a.validation.missing.checked()
        });
        if h.query_by_label("Dismiss").is_some() {
            press(&mut h, "Dismiss");
        }
        h.run_steps(5);
        assert_eq!(at, h.get_by_label(allow).rect());
    }
    if action == allow {
        let title = h.get_by_label("Choose a plan").rect();
        assert!(title.top() >= 40., "{title:?}");
        picture(&mut h, name);
    }
    if action == "Leave it out" {
        let at = h.get_by_label(allow).rect();
        press(&mut h, "Why?");
        h.run_steps(8);
        assert_eq!(at, h.get_by_label(allow).rect());
    }
    if action == "edit" {
        fs::write(dir.join("M.g01"), "Geom Title=Edited\n").unwrap();
    }
    press(&mut h, if action == "edit" { allow } else { action });
    if during && action == allow {
        assert!(h.state().make.working());
        h.get_by_label("Starts after HEC-RAS");
        picture(&mut h, "leftovers waiting small");
    }
    settled(&mut h);
    assert_eq!(
        h.state().validation.table.is_some(),
        action == allow,
        "{}",
        words(&h)
    );
    if action == allow {
        assert_eq!(counts(h.state()), (1, 1));
        assert!(!words(&h).contains("prepared files belong"));
    } else if action == "edit" {
        assert!(words(&h).contains("changed"), "{}", words(&h));
    } else {
        assert_eq!(counts(h.state()).1, 0);
        h.get_by_label("The solver was not run.");
    }
    if fails {
        h.get_by_label("no files");
        h.get_by_label("Why? · HEC-RAS");
        picture(&mut h, "leftovers omitted wide");
    }
    close_test(h);
}
#[test]
fn missing_round3_during() {
    let _window = one_window();
    roomy(|| late("missing-permission-small", "Allow and run", true))
}
#[test]
fn missing_round3_after() {
    let _window = one_window();
    roomy(|| late("missing-permission", "Allow and run", false))
}
#[test]
fn missing_round3_leave() {
    let _window = one_window();
    roomy(|| late("late-leave", "Leave it out", false))
}
#[test]
fn leave_it_out_keeps_the_hec_ras_failure() {
    let _window = one_window();
    roomy(|| late("left out after failure", "omit failed", false))
}
#[test]
fn missing_round3_stop() {
    let _window = one_window();
    roomy(|| late("late-stop", "Stop HEC-RAS", true))
}
#[test]
fn missing_round3_edit() {
    let _window = one_window();
    roomy(|| late("late-edit", "edit", false))
}

#[test]
fn missing_round3_edited_after_preparation() {
    let _window = one_window();
    let (app, dir) = project("rev3-edited", "compare");
    let mut h = page(app);
    run(&mut h);
    settled(&mut h);
    let g = dir.join("M.g01");
    let file = fs::File::options().write(true).open(g).unwrap();
    file.set_modified(std::time::SystemTime::now() + Duration::from_secs(60))
        .unwrap();
    drop(file);
    read_again(&mut h);
    until(&mut h, "same model", |a| a.validation.missing.checked());
    assert!(
        h.state().project.as_ref().unwrap().plans[1]
            .edits()
            .is_some()
    );
    tick(&mut h, ENGINE);
    question(&mut h);
    h.get_by_label_contains("Pre-compute with");
    close_test(h);
}

#[test]
fn missing_round3_lists() {
    let _window = one_window();
    let (mut app, _) = project("rev3-lists", "only amg");
    app.make.release = Some("9.0".into());
    let mut h = page(app);
    until(&mut h, "choices", |a| a.validation.missing.checked());
    for label in ["Solver", "HEC-RAS version"] {
        assert!(
            !h.get_by_label(label).accesskit_node().is_disabled(),
            "{label}"
        );
    }
    close_test(h);
}

#[test]
fn missing_round3_new_first() {
    let _window = one_window();
    roomy(|| {
        let (mut h, _, _) = main_case("rev3-first", "6.6", "6.60", &["7.0.2"], 0);
        ready(&mut h);
        tick(&mut h, "HEC-RAS");
        let said = run(&mut h);
        settled(&mut h);
        let c = h.state().validation.table.as_ref().expect("new pair");
        assert_eq!(c.files.len(), 2);
        assert!(
            said.contains("HEC-RAS 7.0.2 makes a new first result.")
                && !said.contains("One more run"),
            "{said}"
        );
        close_test(h);
    })
}
#[test]
fn missing_round3_dates() {
    let _window = one_window();
    roomy(|| {
        let (mut h, _, _) = main_case("rev3-date", "6.6", "6.60", &["6.6"], 0);
        let said = run(&mut h);
        settled(&mut h);
        until(&mut h, "ready", |a| a.validation.missing.checked());
        let all = words(&h);
        assert_eq!(
            h.query_all_by_label_contains("Inputs compared by date only.")
                .count(),
            1,
            "{all}"
        );
        assert!(all.contains(
            "Whether the solver's prepared files belong to these inputs is known by date only."
        ));
        assert!(!all.contains("isn’t known") && !all.contains(".. One more"));
        let q = said.rsplit("Run and compare p02?").next().unwrap();
        assert!(
            q.contains("Use the HEC-RAS 6.6 result of ") && !q.contains("There is one"),
            "{q}"
        );
        close_test(h);
    })
}

fn positions(h: &Window) -> [egui::Pos2; 3] {
    ["HEC-RAS", ENGINE, "Run and compare"].map(|l| h.get_by_label(l).rect().min)
}

#[test]
fn missing_round3_other_plan() {
    let _window = one_window();
    for (name, size, scale) in [
        ("running small", [900., 560.], 2.),
        ("running wide", [1280., 720.], 1.),
    ] {
        let (app, _) = project(name, "hold pair");
        let mut h = sized(app, size, scale);
        press(&mut h, "Validate");
        run(&mut h);
        solver_folder(&mut h);
        press(&mut h, "p03  Large storm after");
        until(&mut h, "checked", |a| a.validation.missing.checked());
        let before = positions(&h);
        assert!(words(&h).contains("p02 is running"));
        picture(&mut h, name);
        if scale == 2. {
            h.state_mut().settings.dark = true;
            h.run_steps(5);
            picture(&mut h, "running dark");
            h.get_by_label_contains("p02 is running").hover();
            h.run_steps(45);
            picture(&mut h, "running hover");
        }
        release_solver(&mut h);
        let start = std::time::Instant::now();
        while h.state().batch.is_some() {
            assert!(start.elapsed() < Duration::from_secs(24));
            assert!(
                h.get_by_label("Run and compare")
                    .accesskit_node()
                    .is_disabled()
            );
            assert_eq!(positions(&h), before, "{}", words(&h));
            std::thread::sleep(Duration::from_millis(10));
            h.step();
        }
        settled(&mut h);
        assert_eq!(positions(&h), before);
        assert_eq!(h.state().validation.number, "p03");
        h.get_by_label("The results for p02 are ready to compare.");
        if scale == 1. {
            picture(&mut h, "ready on another plan");
        }
        press(&mut h, "p02  Large storm");
        settled(&mut h);
        assert!(h.state().validation.table.is_some(), "{}", words(&h));
        close_test(h);
    }
}
#[test]
fn missing_round3_reading() {
    let _window = one_window();
    for (name, size, scale) in [
        ("reading small", [900., 560.], 2.),
        ("reading wide", [1280., 720.], 1.),
    ] {
        let (app, dir) = project(name, "compare");
        let mut h = sized(app, size, scale);
        press(&mut h, "Validate");
        ready(&mut h);
        let before = positions(&h);
        let (_keep, wait) = std::sync::mpsc::channel();
        h.state_mut().make.refresh = Some(Job::start(&h.ctx, move || {
            wait.recv_timeout(Duration::from_secs(10))
                .unwrap_or_else(|_| Err(String::new()))
        }));
        h.run_steps(5);
        let text = h.get_by_label("Reading the project…").rect();
        assert!(h.ctx.content_rect().contains_rect(text));
        assert_eq!(before, positions(&h));
        picture(&mut h, name);

        // F5 and Reload read the project through opening instead of refresh.
        h.state_mut().make.refresh = None;
        let (_keep, wait) = std::sync::mpsc::channel::<()>();
        h.state_mut().opening = Some((
            dir.join("M.prj"),
            Job::start(&h.ctx, move || {
                let _ = wait.recv_timeout(Duration::from_secs(10));
                Err(String::new())
            }),
        ));
        h.state_mut().settings.dark = true;
        h.run_steps(5);
        assert_eq!(before, positions(&h));
        let button = h.get_by_label("Run and compare");
        assert!(button.accesskit_node().is_disabled());
        assert!(h.get_by_label("Reading the project…").rect().left() > button.rect().right());
        picture(&mut h, &format!("{name} dark"));
        close_test(h);
    }
}
#[test]
fn missing_round3_compare() {
    let _window = one_window();
    let (app, _) = project("rev3-compare", "compare");
    let mut h = page(app);
    run(&mut h);
    settled(&mut h);
    let page = &mut h.state_mut().validation;
    page.missing.hint = Some(STOPPED);
    let first = page.entries[0].clone();
    for _ in 0..4 {
        page.entries.push(first.clone());
    }
    h.run_steps(5);
    h.get_by_label("Compare").focus();
    h.run_steps(4);
    assert!(
        h.get_by_label("Compare").rect().bottom() < h.get_by_label("Run and compare").rect().top()
    );
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(!words(&h).contains(STOPPED));
    settled(&mut h);
    close_test(h);
}
#[test]
fn missing_round3_only_hash_at_end() {
    let _window = one_window();
    roomy(|| {
        let (mut h, _, _) = main_case("rev3-hash", "6.6", "6.60", &["6.6"], 0);
        question(&mut h);
        let mut b = h.state_mut().before.take().unwrap().compare.unwrap();
        for last in [false, true] {
            b.verify(&h.ctx, last);
            let job = &mut b.checking.as_mut().unwrap().job;
            for _ in 0..200 {
                job.poll_or(|| None);
                if job.ready().is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                job.ready().unwrap().as_ref().unwrap().results[H][0]
                    .hash
                    .is_some(),
                last
            );
        }
        close_test(h);
    })
}
#[test]
fn missing_round3_stop_just_one() {
    let _window = one_window();
    let (mut app, _) = project("rev3-stop", "hold pair");
    app.at_once = 1;
    let mut h = page(app);
    question(&mut h);
    let mut b = h.state_mut().before.take().unwrap().compare.unwrap();
    let request = b.request.take().unwrap();
    let ctx = h.ctx.clone();
    h.state_mut()
        .enqueue([request.clone(), request], &[], b.model(), false, &ctx);
    solver_folder(&mut h);
    press(&mut h, "Plans");
    h.state_mut().below = Some(crate::Tab::Runs);
    h.run_steps(6);
    assert!(h.state().waiting("p02"));
    h.get_all_by_label("Stop").last().unwrap().click();
    until(&mut h, "first ended", |a| !a.runs.is_empty());
    assert!(h.state().busy());
    h.state_mut().stop_solver("p02");
    settled(&mut h);
    assert_eq!(counts(h.state()).1, 2);
    close_test(h);
}

/// What the page says in several places of inputs that are only known by their dates is in a report that is
/// saved then, and nothing of it if the records say more.
fn report_says_as_much(h: &mut Window, dir: &Path, by_date: bool) {
    settled(h);
    until(h, "checked", |a| a.validation.missing.checked());
    assert!(h.state().validation.table.is_some(), "{}", words(h));
    let page = words(h);
    let (answer, chosen) = channel();
    h.state_mut().pick_answer = Some(chosen);
    press(h, "Save report…");
    let html = dir.join("report.html");
    answer.send(Some(html.clone())).unwrap();
    until(h, "report", |a| {
        a.pick.is_none() && a.validation.saving.progress().is_none()
    });
    let report = fs::read_to_string(html).unwrap_or_else(|e| panic!("{e} {}", words(h)));
    for line in [
        "Inputs compared by date only.",
        "Whether the solver's prepared files belong to these inputs is known by date only.",
    ] {
        assert_eq!(page.contains(line), by_date, "{page}");
        // In the part for programs, and in the page.
        for line in [
            format!("\"{line}\""),
            line.replace('\'', "&#39;") + "</bdi>",
        ] {
            assert_eq!(report.contains(&line), by_date, "{line}");
        }
    }
}

#[test]
fn a_report_after_run_and_compare_says_what_is_known_by_date_only() {
    let _window = one_window();
    roomy(|| {
        let (mut h, _, dir) = main_case("report-date", "6.6", "6.60", &["6.6"], 0);
        run(&mut h);
        report_says_as_much(&mut h, &dir, true);
        close_test(h);
    })
}

#[test]
fn a_report_after_run_and_compare_says_nothing_of_dates_if_records_do() {
    let _window = one_window();
    let (mut app, dir) = project("report-records", "compare");
    fs::remove_file(dir.join("M.p02.tmp.hdf")).unwrap();
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    run(&mut h);
    report_says_as_much(&mut h, &dir, false);
    close_test(h);
}

#[test]
fn ready_on_plans_has_one_way_back_to_the_batch() {
    let _window = one_window();
    let (mut h, _) = held_pair("ready elsewhere");
    press(&mut h, "Plans");
    release_solver(&mut h);
    settled(&mut h);
    assert!(h.state().mode == Mode::Plans);
    h.get_by_label("The results for p02 are ready to compare.");
    picture(&mut h, "leftovers ready small");
    press(&mut h, "Show comparison");
    settled(&mut h);
    assert!(h.state().mode == Mode::Validate);
    assert!(h.state().validation.table.is_some(), "{}", words(&h));
    assert!(h.query_by_label("Show comparison").is_none());
    close_test(h);
}

#[test]
fn reload_during_the_solver_keeps_the_batch() {
    let _window = one_window();
    let (mut h, _) = held_pair("reload solver");
    let before = h.state().project.clone().unwrap();
    h.key_press(egui::Key::F5);
    until(&mut h, "F5", |a| {
        !Arc::ptr_eq(&before, a.project.as_ref().unwrap())
    });
    let before = h.state().project.clone().unwrap();
    press(&mut h, "Project: Small");
    h.run_steps(3);
    assert!(!h.get_by_label("Reload").accesskit_node().is_disabled());
    press(&mut h, "Reload");
    until(&mut h, "menu", |a| {
        !Arc::ptr_eq(&before, a.project.as_ref().unwrap())
    });
    release_solver(&mut h);
    settled(&mut h);
    assert!(
        !words(&h).contains("open in another window"),
        "{}",
        words(&h)
    );
    assert_eq!(counts(h.state()), (1, 1));
    assert!(h.state().validation.table.is_some(), "{}", words(&h));
    close_test(h);
}

#[test]
fn cancelled_runs_expand_together() {
    let _window = one_window();
    let (mut app, dir) = project("cancelled", "compare");
    let prj = dir.join("M.prj");
    for name in ["first", "second"] {
        crate::runs_tests::earlier(&prj, "p02", name, "cancelled", 1);
    }
    open(&mut app, &prj);
    let mut h = page(app);
    assert_eq!(counts(h.state()), (0, 2));
    assert!(!words(&h).contains("It was refused."));
    press(&mut h, "Cancelled runs (2)");
    h.run_steps(8);
    assert_eq!(h.query_all_by_label("It was refused.").count(), 2);
    close_test(h);
}

#[test]
fn stop_while_the_engine_checks_the_prepared_files() {
    let _window = one_window();
    let (mut app, dir) = project("stop prepared", "compare");
    let plan = dir.join("M.p02");
    fs::write(
        &plan,
        fs::read_to_string(&plan)
            .unwrap()
            .replace("Then=compare", "Then=slow check\nFake=whole"),
    )
    .unwrap();
    fs::remove_file(dir.join("M.p02.tmp.hdf")).unwrap();
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    run(&mut h);
    until(&mut h, "checking the new files", |a| {
        a.batch.as_ref().is_some_and(|b| b.running == Some(E))
            && !a.make.working()
            && a.being_read().is_none()
            && !a.busy()
    });
    press(&mut h, "Stop checking files");
    settled(&mut h);
    assert_eq!(counts(h.state()), (0, 0));
    h.get_by_label(STOPPED);
    close_test(h);
}

#[test]
fn a_failed_repeat_without_a_record_cannot_use_the_older_run() {
    let _window = one_window();
    let (app, _) = project("no new record", "compare");
    let mut h = page(app);
    run(&mut h);
    settled(&mut h);
    until(&mut h, "checked", |a| a.validation.missing.checked());
    tick(&mut h, "HEC-RAS");
    question(&mut h);
    // The job ended before it could write even its first record.
    let app = h.state_mut();
    let mut b = app.before.take().unwrap().compare.unwrap();
    b.todo[H] = false;
    b.running = Some(H);
    b.job = Some("missing".into());
    app.make
        .failed
        .insert("p02".into(), "Could not make a copy.".into());
    app.validation.table = None;
    app.batch = Some(b);
    settled(&mut h);
    assert_eq!(counts(h.state()), (1, 1));
    assert!(h.state().validation.table.is_none());
    assert_eq!(
        h.state().validation.missing.failed[H].as_deref(),
        Some("Could not make a copy.")
    );
    close_test(h);
}

#[test]
fn an_edit_while_the_solver_is_queued_is_seen_before_it_starts() {
    let _window = one_window();
    let (app, dir) = project("queued edit", "compare");
    let mut h = page(app);
    question(&mut h);
    let mut b = h.state_mut().before.take().unwrap().compare.unwrap();
    let mut request = b.request.take().unwrap();
    request.approved = Some(b.expected.model.clone());
    h.state_mut().queue.push_back(request);
    assert!(h.state().waiting("p02"));
    fs::write(dir.join("M.g01"), "Geom Title=Changed\n").unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().start_waiting(&ctx);
    settled(&mut h);
    let run = &h.state().runs[0];
    assert_eq!(run.status, Status::Failed);
    assert!(run.message.as_deref().unwrap().contains(native::CHANGED));
    close_test(h);
}

#[test]
fn a_manual_comparison_after_returning_takes_precedence() {
    let _window = one_window();
    let (mut h, _) = held_pair("manual after look");
    release_solver(&mut h);
    settled(&mut h);
    until(&mut h, "checked", |a| a.validation.missing.checked());
    tick(&mut h, ENGINE);
    run(&mut h);
    solver_folder(&mut h);
    press(&mut h, "p03  Large storm after");
    press(&mut h, "p02  Large storm");
    h.run_steps(5);
    tick(&mut h, "Compare");
    until(&mut h, "manual", |a| a.validation.work.is_none());
    let manual = h.state().validation.table.clone().unwrap();
    release_solver(&mut h);
    settled(&mut h);
    assert_eq!(counts(h.state()), (1, 2));
    assert!(Arc::ptr_eq(
        &manual,
        h.state().validation.table.as_ref().unwrap()
    ));
    close_test(h);
}

#[test]
fn comparing_another_plan_does_not_cancel_the_first_table() {
    let _window = one_window();
    let (mut app, dir) = project("two tables", "hold pair");
    crate::validate_tests::result(&dir.join("M.p03.hdf"), 0., false);
    let path = crate::runs_tests::earlier(&dir.join("M.prj"), "p03", "own", "written", 1);
    crate::validate_tests::result(&path, 0.1, true);
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    run(&mut h);
    solver_folder(&mut h);
    press(&mut h, "p03  Large storm after");
    tick(&mut h, "Compare");
    until(&mut h, "p03", |a| a.validation.table.is_some());
    press(&mut h, "Tolerances");
    release_solver(&mut h);
    settled(&mut h);
    assert!(h.state().validation.limits.is_some());
    assert_eq!(h.state().validation.number, "p03");
    press(&mut h, "p02  Large storm");
    settled(&mut h);
    assert!(h.state().validation.table.is_some(), "{}", words(&h));
    close_test(h);
}

fn ready_elsewhere(name: &str) -> (Window, PathBuf) {
    let (mut h, dir) = held_pair(name);
    press(&mut h, "p03  Large storm after");
    press(&mut h, "Plans");
    release_solver(&mut h);
    settled(&mut h);
    h.get_by_label("Show comparison");
    (h, dir)
}

#[test]
fn ticking_or_running_another_plan_keeps_the_first_table() {
    let _window = one_window();
    for action in ["tick", "run"] {
        let (mut h, _) = ready_elsewhere(action);
        press(&mut h, "Validate");
        until(&mut h, "checked", |a| a.validation.missing.checked());
        assert_eq!(h.state().validation.number, "p03");
        if action == "tick" {
            tick(&mut h, "HEC-RAS");
        } else {
            run(&mut h);
            settled(&mut h);
        }
        h.get_by_label("Show comparison");
        press(&mut h, "p02  Large storm");
        settled(&mut h);
        assert!(
            h.state().validation.table.is_some(),
            "{action}: {}",
            words(&h)
        );
        close_test(h);
    }
}

#[test]
fn removing_a_plan_withdraws_its_notice() {
    let _window = one_window();
    let (mut h, dir) = ready_elsewhere("removed plan");
    let prj = dir.join("M.prj");
    let text = fs::read_to_string(&prj).unwrap();
    fs::write(&prj, text.replace("Plan File=p02\n", "")).unwrap();
    fs::remove_file(dir.join("M.p02")).unwrap();
    h.key_press(egui::Key::F5);
    until(&mut h, "removed", |a| a.plan_named("p02").is_none());
    h.run_steps(5);
    assert!(h.query_by_label("Show comparison").is_none());
    close_test(h);
}

#[test]
fn changed_files_are_reported_for_the_plan_that_ran() {
    let _window = one_window();
    for name in ["reference", "geometry"] {
        let (mut app, dir) = project(name, "hold pair");
        let path = dir.join("M.p02.hdf");
        if name == "reference" {
            crate::validate_tests::result(&path, 0., false);
            open(&mut app, &dir.join("M.prj"));
        }
        let mut h = if name == "reference" {
            page(app)
        } else {
            let mut h = sized(app, [1280., 720.], 1.);
            press(&mut h, "Validate");
            h
        };
        run(&mut h);
        solver_folder(&mut h);
        press(&mut h, "p03  Large storm after");
        if name == "reference" {
            replace_but_keep_date(&path, || crate::validate_tests::result(&path, 0.2, false));
        } else {
            fs::write(dir.join("M.g01"), "Geom Title=Edited\n").unwrap();
        }
        release_solver(&mut h);
        settled(&mut h);
        assert_eq!(h.state().validation.number, "p03");
        assert!(h.query_by_label(CHANGED).is_none());
        assert!(
            words(&h).contains(&format!("p02: {CHANGED}")),
            "{}",
            words(&h)
        );
        picture(&mut h, &format!("changed {name}"));
        let (_, other) = project("other project", "compare");
        open(h.state_mut(), &other.join("M.prj"));
        h.run_steps(5);
        assert!(!words(&h).contains(CHANGED));
        assert!(h.state().validation.pending.is_empty());
        close_test(h);
        remove(dir);
    }
}

#[test]
fn two_ready_plans_open_their_own_results() {
    let _window = one_window();
    let (mut app, dir) = project("two ready", "hold pair");
    let plan = dir.join("M.p03");
    let text = fs::read_to_string(&plan).unwrap();
    fs::write(plan, text.replace("6.41", "7.0.2") + "Then=compare\n").unwrap();
    does(&dir, "03", "hold pair");
    open(&mut app, &dir.join("M.prj"));
    let mut h = page(app);
    for next in ["p03  Large storm after", "p01  Small storm"] {
        run(&mut h);
        solver_folder(&mut h);
        press(&mut h, next);
        release_solver(&mut h);
        settled(&mut h);
    }
    for (n, button) in [("p02", 1), ("p03", 0)] {
        h.get_by_label(&format!("The results for {n} are ready to compare."));
        h.get_all_by_label("Show comparison")
            .nth(button)
            .unwrap()
            .click();
        h.run_steps(3);
        settled(&mut h);
        let a = h.state();
        assert_eq!(a.validation.number, n);
        let files = &a.validation.table.as_ref().unwrap().files;
        assert!(
            a.project
                .as_ref()
                .unwrap()
                .hec_ras_runs
                .iter()
                .any(|r| r.plan == n && r.output.as_ref() == Some(&files[0].path))
        );
        assert!(
            a.runs
                .iter()
                .any(|r| r.plan == n && r.output.as_ref() == Some(&files[1].path))
        );
    }
    assert!(h.query_by_label("Show comparison").is_none());
    close_test(h);
}

// Stand in for a comparison of large results until the test lets it finish.
fn hold_comparison(h: &mut Window) -> impl FnOnce() + use<> {
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.show_comparison("p02");
    // Start the pending batch without a frame. A second layout pass could take its answer.
    app.poll_batch(&ctx);
    assert!(app.validation.work.is_some() && app.validation.comparing.is_some());
    let (send, wait) = channel();
    app.validation.work = Some(Job::Working(wait));
    h.run_steps(3);
    move || send.send(Ok(None)).unwrap()
}

#[test]
fn leaving_a_comparison_in_progress_is_different_from_stopping_it() {
    let _window = one_window();
    for action in ["return", "stop", "tick", "replace"] {
        let (mut h, _) = ready_elsewhere(action);
        let finish = hold_comparison(&mut h);
        if action == "stop" {
            press(&mut h, "Stop comparison");
        } else if action == "tick" {
            until(&mut h, "checked", |a| a.validation.missing.checked());
            let before = h.state().validation.missing.ticks;
            tick(&mut h, "HEC-RAS");
            assert_ne!(before, h.state().validation.missing.ticks);
        }
        press(&mut h, "p03  Large storm after");
        h.run_steps(3);
        assert!(h.query_by_label("Stop comparison").is_none());
        let pending = &h.state().validation.pending;
        assert_eq!(
            pending.get("p02").is_some_and(Option::is_some),
            matches!(action, "return" | "replace"),
            "{action}"
        );
        finish();
        settled(&mut h);
        if action == "replace" {
            let path = h.state().runs[0].output.clone().unwrap();
            replace_but_keep_date(&path, || crate::validate_tests::result(&path, 0.3, true));
        }
        press(&mut h, "p02  Large storm");
        settled(&mut h);
        assert_eq!(
            h.state().validation.table.is_some(),
            action == "return",
            "{action}: {}",
            words(&h)
        );
        assert!(h.state().validation.pending.is_empty());
        if action == "replace" {
            assert!(words(&h).contains("files changed"), "{}", words(&h));
        } else if action == "return" {
            press(&mut h, "p03  Large storm after");
            press(&mut h, "p02  Large storm");
            settled(&mut h);
            assert!(h.state().validation.table.is_none(), "opened twice");
        }
        close_test(h);
    }
}

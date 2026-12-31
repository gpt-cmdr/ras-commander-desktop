use super::{
    runs_tests::{earlier, input_of},
    small_window_tests::sized,
    tests::*,
    *,
};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use std::fs;

#[test]
fn validate_starts_with_only_the_results_that_exist() {
    let _window = one_window();
    let (prj, _) = small_project("choose results");
    let date = input_of(&prj, "p02");
    earlier(&prj, "p02", "one", "written", date);
    earlier(&prj, "p02", "lost", "unknown", date);
    let mut app = App::new(Settings::default());
    app.engine = None;
    app.hold_maps = true;
    open(&mut app, &prj);
    for run in &mut app.runs {
        run.started_unix = date / 1000;
    }
    let mut running = app.runs[0].clone();
    running.status = Status::Running;
    app.runs.push(running);
    let mut h = sized(app, [900., 560.], 1.);
    h.get_by_label("Validate").focus();
    h.step();
    h.key_press(egui::Key::Enter);
    h.run_steps(5);
    picture(&mut h, "validate-one");
    for label in [
        "First",
        "Second",
        "Repeat",
        "Fast Unsteady Engine, Pure Rust",
    ] {
        h.get_all_by_label(label)
            .next()
            .unwrap_or_else(|| panic!("Missing {label}"));
    }
    h.get_by_label("One more result needed");
    h.get_by_label("Running");
    h.get_by_label("Unknown");
    assert!(h.get_by_label("Compare").accesskit_node().is_disabled());
    h.get_by_label("p04  Never computed").click();
    h.run_steps(4);
    h.get_by_label("No results for this plan");
    picture(&mut h, "validate-empty");
    assert!(h.state().running.is_empty() && h.state().viewed.is_none());
    let (send, receive) = channel();
    let page = &mut h.state_mut().validation;
    page.work = Some(Job::Working(receive));
    let flag = page.cancel.clone();
    flag.store(false, Ordering::Relaxed);
    h.run_steps(4);
    picture(&mut h, "validate-working");
    press(&mut h, "Plans");
    press(&mut h, "Stop comparison");
    assert!(flag.load(Ordering::Relaxed));
    send.send(Ok(None)).unwrap();
    h.run_steps(3);
    assert!(h.state().validation.work.is_none());
    drop(h);
    fs::remove_dir_all(prj.parent().unwrap()).unwrap();
}

#[allow(dead_code)]
#[path = "../../core/tests/data/hdf.rs"]
mod hdf;

// One cross section, two times. The solver is inside the repeat range only at peak stage.
fn result(path: &Path, rise: f64, solver: bool) {
    use hdf::{File, Values::*, texts};
    let mut file = File::default();
    let mut say = |p, key, text| file.say(p, key, &[], Text(texts(&[text])));
    say("", "Units System", "US Customary");
    let plan = "Plan Data/Plan Information";
    let times = ["01Jan2024 22:00:00", "01Jan2024 23:00:00"];
    say(plan, "Simulation Start Time", times[0]);
    say(plan, "Simulation End Time", times[1]);
    let results = "Results/Unsteady";
    say(results, "Program Version", "HEC-RAS 7.0.2");
    say(
        "Results/Unsteady/Summary",
        "Solution",
        "Unsteady Finished Successfully",
    );
    if solver {
        say(
            results,
            "Fast Unsteady Producer",
            "ras-commander-fast-unsteady 0.7.1",
        );
        say(results, "Fast Unsteady Solver", "faer");
    }
    let columns = Columns(vec![
        (
            "River",
            texts(&[
                "White River downstream of the northern railway crossing at the lower reservoir outlet",
            ]),
        ),
        ("Reach", texts(&["Upper"])),
        ("RS", texts(&["120"])),
    ]);
    file.put("Geometry/Cross Sections/Attributes", &[1], columns);
    let base = "Results/Unsteady/Output/Output Blocks/Base Output";
    let series = format!("{base}/Unsteady Time Series");
    file.put(
        &format!("{series}/Time Date Stamp"),
        &[2],
        Text(texts(&times)),
    );
    file.put(
        &format!("{base}/Summary Output/Cross Sections/Maximum Water Surface"),
        &[2, 1],
        F64(vec![10. + rise, 1. / 24.]),
    );
    if !solver {
        file.put(
            &format!("{base}/Summary Output/Cross Sections/Maximum Channel Velocity"),
            &[2, 1],
            F64(vec![1., 1. / 24.]),
        );
    }
    for (name, n) in [
        ("Water Surface", if solver { 0.005 } else { 0. }),
        ("Flow", if solver { 5. } else { 0. }),
        ("Velocity Channel", 0.),
    ] {
        file.put(
            &format!("{series}/Cross Sections/{name}"),
            &[2, 1],
            F64(vec![9., 10. + n]),
        );
    }
    fs::write(path, file.bytes()).unwrap();
}

#[test]
fn validate_without_either_program() {
    let _window = one_window();
    let (prj, _) = small_project("compare files");
    fs::write(prj.with_extension("p03"), "Plan Title=Large storm after reconstruction of the northern crossing and the downstream bridge with additional storage").unwrap();
    let solver = earlier(&prj, "p02", "solver", "written", input_of(&prj, "p02"));
    let first = prj.with_extension("p02.hdf");
    let repeat = prj.with_file_name("fast-unsteady-runs/hec-ras/M.p02-1/M.p02.hdf");
    fs::create_dir_all(repeat.parent().unwrap()).unwrap();
    let read = engine::written_ms(&prj.with_extension("p02")).unwrap();
    let record = serde_json::json!({"schema":"ras-commander-desktop-hec-ras-run/v1","plan":"p02",
        "hec_ras":"7.0.2","started_ms":read,"read_ms":read, "seconds":2.0});
    fs::write(repeat.with_file_name("run.json"), record.to_string()).unwrap();
    result(&repeat, 2., false);
    result(&first, 0., false);
    result(&solver, 1., true);
    let mut app = App::new(Settings::default());
    app.engine = None;
    app.hold_maps = true;
    open(&mut app, &prj);
    app.runs[0].report["version"] = serde_json::json!("0.7.1");
    app.runs[0].started_unix = engine::written_ms(&solver).unwrap() / 1000;
    let mut h = sized(app, SIZE, 2.);
    press(&mut h, "Validate");
    h.run_steps(5);
    picture(&mut h, "validate-pair");
    assert!(h.state().validation.work.is_none() && h.state().validation.table.is_none());
    h.get_by_label_contains("First · Project result · ");
    h.get_by_label_contains("Second · Fast Unsteady Engine 0.7.1, Pure Rust · ");
    press(&mut h, "Compare");
    wait(&mut h, "pair without repeats", |a| {
        a.validation.work.is_none()
    });
    h.get_by_label("Largest difference");
    assert!(h.query_by_label("HEC-RAS repeats").is_none());
    h.get_by_label_contains("Repeat · ").click();
    h.run_steps(3);
    press(&mut h, "Compare");
    wait(&mut h, "table", |a| a.validation.work.is_none());
    h.run_steps(4);
    for label in [
        "Cross sections",
        "Whole model",
        "HEC-RAS repeats",
        "Where and when",
        "Result",
    ] {
        h.get_by_label(label);
    }
    assert!(h.query_by_label_contains("unknown why").is_none());
    assert!(h.query_by_label_contains("Neither result").is_none());
    press(&mut h, "3 not compared");
    h.run_steps(6);
    h.get_by_label("Neither result has Maximum Flow.");
    h.get_by_label("The second result has no Maximum Channel Velocity.");
    press(&mut h, "3 not compared");
    h.run_steps(6);
    for word in [
        "Within HEC-RAS's own repeats",
        "Identical",
        "Within the tolerance",
        "Differs",
    ] {
        assert!(h.get_all_by_label(word).next().is_some(), "{word}");
    }
    picture(&mut h, "validate-words");
    press(&mut h, "Highest water surface");
    h.run_steps(3);
    h.get_by_label("Mean  1 ft");
    picture(&mut h, "validate-row");
    let copy = super::frame_tests::copied(&mut h);
    assert!(copy.contains("Within HEC-RAS's own repeats") && !copy.contains("unknown why"));
    assert!(copy.contains("\t1\tft\t") && copy.contains("\t10\t11\t"));
    for dark in [false, true] {
        h.state_mut().settings.dark = dark;
        h.set_size([900., 560.].into());
        h.run_steps(6);
        picture(&mut h, &format!("validate-small-{dark}"));
        for label in ["Check files", "Tolerances", "Inside / outside"] {
            let rect = h.get_all_by_label(label).next().unwrap().rect();
            assert!(
                rect.height() < 32. && rect.right() < h.get_by_label("Close details").rect().left(),
                "{label} {rect}"
            );
        }
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label("Compare").rect())
        );
    }
    h.set_size(SIZE.into());
    h.run_steps(4);
    press(&mut h, "Tolerances");
    h.run_steps(5);
    picture(&mut h, "validate-tolerances");
    h.get_all_by_label("Water surface (ft)")
        .last()
        .unwrap()
        .focus();
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("1".into()));
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    press(&mut h, "Count again");
    wait(&mut h, "recount", |a| a.validation.work.is_none());
    h.get_by_label("Usual tolerances");
    assert!(!h.state().validation.copy().contains("Within HEC-RAS's"));
    picture(&mut h, "validate-changed");
    let date = solver.metadata().unwrap().modified().unwrap();
    result(&solver, 3., true);
    fs::File::options()
        .write(true)
        .open(&solver)
        .unwrap()
        .set_modified(date)
        .unwrap();
    press(&mut h, "Check files");
    wait(&mut h, "check", |a| a.validation.work.is_none());
    h.get_by_label("Out of date");
    h.get_by_label("Highest water surface");
    picture(&mut h, "validate-old");
    fs::write(&solver, "broken").unwrap();
    press(&mut h, "Compare");
    wait(&mut h, "failure", |a| a.validation.work.is_none());
    h.get_by_label("Details");
    h.get_by_label("Second result can\x27t be read.");
    picture(&mut h, "validate-error");
    assert!(h.state().running.is_empty());
    drop(h);
    fs::remove_dir_all(prj.parent().unwrap()).unwrap();
}

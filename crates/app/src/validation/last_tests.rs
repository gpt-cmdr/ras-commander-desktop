use super::*;
use crate::small_window_tests::wheel;

pub(super) fn minute(h: &mut Window) {
    assert!(
        h.state().validation.table.is_some(),
        "{:?}",
        h.state().validation.error
    );
    h.state_mut().validation.next = Some(Instant::now());
    h.run_steps(2);
    wait(h, "automatic check", |a| {
        a.validation.next.is_some_and(|t| t > Instant::now())
    });
}

#[test]
fn a_late_finish_does_not_make_old_inputs_current() {
    with_page("late finish", |h, m| {
        let app = h.state_mut();
        let p = Arc::make_mut(app.project.as_mut().unwrap());
        let edited = engine::written_ms(&m.prj.with_extension("p01")).unwrap();
        p.hec_ras_runs[0].read_ms = edited - 60_000;
        app.runs[0].input_written_ms = Some(edited - 60_000);
        app.validation
            .choose(app.project.as_deref().unwrap(), &app.runs, 0);
        for path in [&m.native, &m.solver] {
            let p = &mut h.state_mut().validation;
            p.pair =
                [&m.project, path].map(|f| p.entries.iter().position(|e| e.path == *f).unwrap());
            h.run_steps(4);
            let before = left(h);
            assert!(before[1].contains("Out of date"));
            compare_now(h);
            minute(h);
            assert!(h.state().validation.old);
            assert_eq!(before, left(h));
        }
    });
}

#[test]
fn folder_away_and_back() {
    with_page("folder away", |h, m| {
        compare_now(h);
        let dir = m.solver.parent().unwrap();
        let away = dir.with_extension("away");
        fs::rename(dir, &away).unwrap();
        minute(h);
        fs::rename(&away, dir).unwrap();
        h.get_by_label("Could not check the results.");
        assert!(!h.state().validation.old);
        minute(h);
        assert!(h.state().validation.error.is_none() && !h.state().validation.old);
    });
}

#[test]
fn automatic_check_finds_changes_and_their_reversal() {
    with_page("changed back", |h, m| {
        compare_now(h);
        let file = fs::File::options().write(true).open(&m.solver).unwrap();
        let original = file.metadata().unwrap().modified().unwrap();
        file.set_modified(original + Duration::from_secs(30))
            .unwrap();
        minute(h);
        h.get_by_label("Out of date");
        file.set_modified(original).unwrap();
        minute(h);
        assert!(!h.state().validation.old);
        // Restoring the date starts a map read. Do not let it see a half-written file.
        wait(h, "map after date reversal", |a| {
            a.validation.diff.progress().is_none()
        });
        result(&m.solver, 3., true);
        file.set_modified(original).unwrap();
        press(h, "Check files");
        wait(h, "hash check", |a| a.validation.work.is_none());
        assert!(h.state().validation.hash_changed);
        minute(h);
        h.get_by_label("Out of date");
    });
}

#[test]
fn refresh_keeps_the_old_comparison_until_a_file_goes() {
    with_page("old comparison", |h, m| {
        h.get_by_label_contains("Repeat · ").click();
        h.run_steps(3);
        compare_now(h);
        press(h, "Tolerances");
        enter(h, "0.05");
        press(h, "Count again");
        wait(h, "recount", |a| a.validation.work.is_none());
        let before = h.state().validation.table.clone().unwrap();
        for path in [m.prj.with_extension("p01"), m.project.clone()] {
            date(&path, 100);
            read_again(h);
            h.run_steps(4);
            assert!(h.state().validation.table.is_some());
            minute(h);
            let p = &h.state().validation;
            assert!(p.old && p.entries.iter().any(|e| e.repeat));
            h.get_by_label_contains("Repeat · HEC-RAS");
            assert!(Arc::ptr_eq(&before, p.table.as_ref().unwrap()));
            assert_eq!(before.settings.water_surface, 0.05);
        }
        fs::remove_file(&m.project).unwrap();
        read_again(h);
        h.run_steps(4);
        assert!(h.state().validation.table.is_none());
        h.get_by_label_contains("Comparison cleared");
    });
}

#[test]
fn another_pair_drops_repeats() {
    with_page("fresh pair", |h, _| {
        h.get_by_label_contains("Repeat · ").click();
        h.run_steps(3);
        compare_now(h);
        h.get_by_label_contains("First · HEC-RAS").click();
        h.run_steps(3);
        let p = &h.state().validation;
        assert!(!p.entries.iter().any(|e| e.repeat));
        h.get_by_label_contains("Comparison cleared");
    });
}

#[test]
fn another_pair_drops_the_old_mark() {
    with_page("old pair", |h, _| {
        compare_now(h);
        h.state_mut().validation.old = true;
        h.get_by_label_contains("First · HEC-RAS").click();
        h.run_steps(3);
        assert!(!h.state().validation.old);
    });
}

#[test]
fn settled_run_appears() {
    with_page("settled result", |h, m| {
        let a = h.state_mut();
        let finished = a.runs[0].clone();
        a.runs[0].status = Status::Unknown;
        a.refresh_validation();
        assert!(a.validation.entries.iter().all(|e| e.path != m.solver));
        a.settling = Some(Job::Ready(vec![finished]));
        h.run_steps(4);
        assert!(
            h.state()
                .validation
                .entries
                .iter()
                .any(|e| e.path == m.solver)
        );
    });
}

fn excluded_repeat(name: &str, check: impl FnOnce(&mut Window, &str)) {
    with_page(name, |h, m| {
        let copy = m.native.with_file_name("other.hdf");
        fs::copy(&m.project, &copy).unwrap();
        let a = h.state_mut();
        let p = Arc::make_mut(a.project.as_mut().unwrap());
        let mut run = p.hec_ras_runs[0].clone();
        run.output = Some(copy.clone());
        run.started_ms += 5000;
        p.hec_ras_runs.push(run);
        a.refresh_validation();
        let p = &mut a.validation;
        p.pair =
            [&m.project, &m.solver].map(|f| p.entries.iter().position(|e| e.path == *f).unwrap());
        let mut label = String::new();
        for e in &mut p.entries {
            e.repeat = e.path == copy || e.path == m.native;
            if e.path == copy {
                label = format!("{}, {}", e.name, e.when);
            }
        }
        h.run_steps(4);
        compare_now(h);
        let p = &h.state().validation;
        assert!(p.table.is_some(), "{:?}", p.error);
        let c = p.table.as_ref().unwrap();
        assert_eq!(c.files.len(), 3);
        assert!(p.why(&c.excluded[0]).contains(&label));
        let message = format!("{label} has the same contents");
        check(h, &message);
    });
}

#[test]
fn excluded_repeat_in_the_window() {
    excluded_repeat("excluded window", |h, message| {
        h.get_by_label_contains(message);
        picture(h, "validate-excluded");
    });
}

#[test]
fn excluded_repeat_in_the_clipboard() {
    excluded_repeat("excluded copy", |h, message| {
        assert!(h.state().validation.copy().contains(message));
    });
}

fn more_results(h: &mut Window, m: &Made, extra: u64) {
    let a = h.state_mut();
    for i in 1..=extra {
        let mut run = a.runs[0].clone();
        run.output = Some(m.solver.with_file_name(format!("{i}.hdf")));
        run.folder = m.solver.with_file_name(format!("new-{i}"));
        run.started_unix += i;
        a.runs.push(run);
    }
    a.refresh_validation();
}

#[test]
fn all_results_are_reachable() {
    with_page("many runs", |h, m| {
        more_results(h, m, 150);
        h.run_steps(4);
        assert!(h.query_all_by_label_contains("Second · ").count() < 50);
        let at = h
            .get_by_label_contains("First · Project result")
            .rect()
            .center();
        wheel(h, at, -20000.);
        h.get_by_label_contains("First · new-1 ").click();
        h.run_steps(3);
        let p = &h.state().validation;
        assert!(
            p.pair
                .iter()
                .any(|&i| p.entries[i].name.starts_with("new-1 "))
        );
    });
}

#[test]
fn peak_time_uses_the_seconds_shown_after_reticking() {
    with_page("peak time", |h, _| {
        compare_now(h);
        press(h, "Tolerances");
        press(h, "Peak time (s)");
        h.run_steps(3);
        h.get_all_by_label("Seconds").last().unwrap().focus();
        h.step();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text("60".into()));
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert_eq!(
            h.state().validation.limits.unwrap().highest_flow_time,
            Some(60.)
        );
        press(h, "Peak time (s)");
        press(h, "Peak time (s)");
        h.run_steps(3);
        let shown = h
            .get_all_by_label("Seconds")
            .last()
            .unwrap()
            .accesskit_node()
            .value()
            .unwrap()
            .parse::<f64>()
            .unwrap();
        press(h, "Count again");
        wait(h, "peak time", |a| a.validation.work.is_none());
        assert_eq!(table(h).settings.highest_flow_time, Some(shown));
    });
}

#[test]
fn compare_takes_the_edit_in_the_field() {
    with_page("take edit", |h, _| {
        compare_now(h);
        press(h, "Tolerances");
        enter(h, "0.05");
        compare_now(h);
        assert_eq!(table(h).settings.water_surface, 0.05);
        h.get_by_label("Tolerances changed");
    });
}

#[test]
fn correcting_a_number_enables_count_again_at_once() {
    with_page("correct edit", |h, _| {
        compare_now(h);
        press(h, "Tolerances");
        enter(h, "0,05");
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert!(h.get_by_label("Count again").accesskit_node().is_disabled());
        enter(h, "0.05");
        h.run_steps(3);
        assert!(!h.get_by_label("Count again").accesskit_node().is_disabled());
        assert!(h.query_by_label_contains("Use a point").is_none());
    });
}

#[test]
fn volume_scale_is_separate_from_the_number() {
    with_page("volume scale", |h, _| {
        compare_now(h);
        extra(h);
        let p = &mut h.state_mut().validation;
        let c = Arc::make_mut(p.table.as_mut().unwrap());
        let r = c
            .rows
            .iter_mut()
            .find(|r| r.quantity == v::Quantity::VolumeError)
            .unwrap();
        let Some(Numbers::Volume(values)) = &mut r.numbers else {
            panic!()
        };
        values[0].unit.clear();
        r.repeats = Some(v::Spread {
            distance: 2.,
            unit: "1000 m^3".into(),
            place: None,
            runs: [0, 1],
            times: [None; 2],
        });
        p.entries
            .iter_mut()
            .find(|e| e.name.starts_with("HEC-RAS"))
            .unwrap()
            .repeat = true;
        h.run_steps(4);
        h.get_by_label_contains("-3 × 1000 ft³ (0.25%)");
        h.get_by_label_contains("unit not recorded");
        h.get_by_label("2.000 × 1000 m³");
        press(h, "Volume error");
        h.run_steps(4);
        assert!(
            h.query_all_by_label_contains("HEC-RAS runs apart  2 × 1000 m³")
                .next()
                .is_some()
        );
    });
}

#[test]
fn left_out_places_and_times_can_be_opened() {
    with_page("left out", |h, _| {
        compare_now(h);
        let c = table(h);
        let r = &mut c.rows[0];
        r.word = Some(v::Word::NotCompared);
        r.numbers = None;
        r.reason = Some("No places in common.".into());
        r.left_out.places[0].push(v::Place::Name(vec!["North Fork".into()]));
        r.left_out.times = [1, 0];
        c.times_left_out[0] = vec![v::Moment(1_704_139_200_000)];
        h.run_steps(4);
        h.get_by_label_contains("No places in common");
        press(h, "Highest water surface");
        h.run_steps(4);
        h.get_by_label("First only  North Fork");
        h.get_by_label_contains("First only  2024");
        picture(h, "validate-omitted");
    });
}

#[test]
fn area_names_are_not_cell_numbers() {
    with_page("area name", |h, _| {
        compare_now(h);
        let r = &mut table(h).rows[0];
        r.kind = v::Kind::Cells("North".into());
        r.left_out.places[0].push(v::Place::Name(vec!["North".into()]));
        assert!(!h.state().validation.copy().contains("cell North"));
    });
}

#[test]
fn short_differences_stay_on_the_right_side_of_the_limit() {
    with_page("rounding", |h, _| {
        compare_now(h);
        for (x, limit, text) in [
            (0.00956, 0.0096, "0.00956 ft"),
            (0.01000213623046875, 0.01, "0.010002 ft"),
        ] {
            let r = &mut table(h).rows[0];
            r.tolerance = Some(v::Tolerance::Fixed(limit));
            let Some(Numbers::Differences(d)) = &mut r.numbers else {
                panic!()
            };
            let l = d.largest.as_mut().unwrap();
            l.tolerance = limit;
            l.difference = x;
            h.run_steps(3);
            h.get_by_label(text);
        }
    });
}

#[test]
fn origin_names_missing_fields_and_says_yes_or_no() {
    with_page("origin words", |h, _| {
        compare_now(h);
        let o = &mut table(h).files[0].origin;
        o.file.program = Fact::Missing;
        o.file.version = Fact::Missing;
        o.file.slim = Known(false);
        o.file.finished = Known(true);
        o.record = Err(v::RecordIssue::Absent);
        h.run_steps(4);
        assert!(
            !h.state()
                .validation
                .copy()
                .contains("not recorded not recorded")
        );
        h.get_by_label_contains("First  Program not recorded")
            .click();
        h.run_steps(5);
        h.get_by_label("Slim  No");
        h.get_by_label("Finished  Yes");
    });
}

#[test]
fn tolerances_belong_to_the_unit_of_the_table() {
    with_page("unit change", |h, _| {
        compare_now(h);
        let c = table(h);
        c.unit = "m";
        c.settings = Limits::of("m");
        c.settings.water_surface = 0.125;
        compare_now(h);
        let c = table(h);
        assert_eq!(c.unit, "ft");
        assert_eq!(c.settings, Limits::of("ft"));
    });
}

/// Edited and computed in HEC-RAS while the window is open, then a solver's run in the window.
#[test]
fn edited_and_computed_outside_then_run_here() {
    let _window = one_window();
    let (prj, engine) = small_project("outside edit");
    result(&prj.with_extension("p02.hdf"), 0., false);
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    app.hold_maps = true;
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    let plan = prj.with_extension("p02");
    let text = fs::read_to_string(&plan).unwrap();
    fs::write(&plan, text + "Description=edited\n").unwrap();
    // The edit, the prepared input and the project result were written in that order.
    date(&plan, 1);
    date(&prj.with_file_name("M.p02.tmp.hdf"), 2);
    result(&prj.with_extension("p02.hdf"), 2., false);
    date(&prj.with_extension("p02.hdf"), 3);
    press(&mut h, "Run again, Compute");
    wait(&mut h, "run", |a| a.finished > 0 && !a.busy());
    snapshot_notice(&mut h);
    result(h.state().runs[0].output.as_ref().unwrap(), 1., true);
    press(&mut h, "Validate");
    wait(&mut h, "both results", |a| a.validation.entries.len() == 2);
    // Deliver the snapshot notice during the click, even when the worker was quick.
    let late = std::mem::take(&mut h.state_mut().notices);
    h.step();
    h.get_by_label("Compare").hover();
    h.step();
    let pos = h.get_by_label("Compare").rect().center();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    h.event(button(true));
    h.step();
    h.state_mut().notices = late;
    h.event(button(false));
    h.step();
    compared(&mut h);
    let warning = "The plan was edited since the project was read. Press F5, then Compare.";
    h.get_by_label(warning);
    assert!(h.query_by_label("Out of date").is_none());
    picture(&mut h, "validate-outside");
    press(&mut h, "Check files");
    wait(&mut h, "check", |a| a.validation.work.is_none());
    h.get_by_label(warning);
    let copy = h.state().validation.copy();
    assert!(copy.contains(warning) && !copy.contains("Out of date"));
    open(h.state_mut(), &prj);
    h.run_steps(4);
    compare_now(&mut h);
    assert!(!h.state().validation.old);
    assert!(h.query_by_label(warning).is_none());
    assert!(!h.state().validation.copy().contains(warning));
    drop(h);
    crate::tests::remove(prj.parent().unwrap());
}

#[test]
fn keyboard_in_a_long_list() {
    with_page("long keys", |h, m| {
        more_results(h, m, 40);
        h.state_mut().validation.pair[1] = 2;
        h.run_steps(4);
        h.get_by_label_contains("First · Project result").focus();
        h.step();
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..140 {
            for n in h.query_all_by_label_contains("First · ") {
                if n.is_focused() {
                    seen.insert(n.accesskit_node().label().unwrap_or_default().to_owned());
                }
            }
            if seen.len() == 43 {
                break;
            }
            h.key_press(egui::Key::Tab);
            h.run_steps(2);
        }
        assert_eq!(seen.len(), 43);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().validation.pair[0], 42);
        picture(h, "validate-keyboard");
    });
}

#[test]
fn a_run_of_hec_ras_that_failed() {
    with_page("failed run", |h, m| {
        let why = "No boundary at A";
        let folder = m.prj.with_file_name("fast-unsteady-runs/hec-ras/M.p01-5");
        fs::create_dir_all(&folder).unwrap();
        let record = serde_json::json!({"schema":"ras-commander-desktop-hec-ras-run/v1","plan":"p01","hec_ras":"6.6",
            "started_ms":engine::written_ms(&m.prj),"read_ms":5,"status":"failed","error":why,"ended":true});
        fs::write(folder.join("run.json"), record.to_string()).unwrap();
        compare_now(h);
        read_again(h);
        // What `poll_make` keeps of the same end.
        h.state_mut().make.failed.insert("p01".into(), why.into());
        h.run_steps(4);
        assert_eq!(h.query_all_by_label_contains(why).count(), 1);
        assert_eq!(
            h.get_by_label_contains(why).rect(),
            h.get_by_label_contains("HEC-RAS 6.6").rect()
        );
        picture(h, "validate-failed");
    });
}

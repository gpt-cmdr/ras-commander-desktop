use super::*;
use crate::{
    runs_tests::{earlier, input_of},
    small_window_tests::sized,
    tests::*,
    validate_tests::result,
};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use std::fs;

fn with_page(name: &str, test: impl FnOnce(&mut Window, &Made)) {
    let _window = one_window();
    let m = made(name);
    let mut h = page(&m);
    test(&mut h, &m);
    drop(h);
    crate::tests::remove(m.prj.parent().unwrap());
}

fn table(h: &mut Window) -> &mut v::Comparison {
    Arc::make_mut(h.state_mut().validation.table.as_mut().unwrap())
}

fn enter(h: &mut Window, text: &str) {
    let unit = h.state().validation.table.as_ref().unwrap().unit;
    h.get_all_by_label(&format!("Water surface ({unit})"))
        .last()
        .unwrap()
        .focus();
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.step();
}

#[test]
fn refresh_keeps_selection_and_table() {
    with_page("refresh choices", |h, m| {
        h.get_by_label_contains("Repeat · ").click();
        h.run_steps(3);
        compare_now(h);
        press(h, "Highest water surface");
        press(h, "Tolerances");
        let before = h.state().validation.table.clone().unwrap();
        read_again(h);
        h.run_steps(4);
        open(h.state_mut(), &m.prj);
        h.run_steps(4);
        let p = &h.state().validation;
        assert_eq!(p.plan, Some(0));
        assert!(p.entries.iter().any(|e| e.repeat) && p.limits.is_some() && p.row.is_some());
        assert!(Arc::ptr_eq(&before, p.table.as_ref().unwrap()));
    });
}

#[test]
fn dates_follow_the_new_numbers() {
    with_page("new date", |h, m| {
        compare_now(h);
        result(&m.project, 5., false);
        let new = date(&m.project, 7200);
        compare_now(h);
        assert!(left(h)[0].contains(&new));
        assert!(!h.state().validation.old);
    });
}

#[test]
fn pair_changes_only_when_the_choice_changes() {
    with_page("ordered pair", |h, _| {
        compare_now(h);
        h.get_by_label_contains("Second · Project result").click();
        h.run_steps(3);
        assert!(h.state().validation.table.is_some());
        h.get_by_label_contains("First · HEC-RAS").click();
        h.run_steps(3);
        assert!(h.state().validation.table.is_none());
    });
}

#[test]
fn swapped_files_follow_the_program_in_the_file() {
    let _window = one_window();
    let m = made("swapped results");
    result(&m.project, 1., true);
    result(&m.native, 0., false);
    crate::tests::remove(m.solver.parent().unwrap());
    let mut h = page(&m);
    assert!(h.query_by_label("Validate against HEC-RAS").is_none());
    compare_now(&mut h);
    let p = &h.state().validation;
    assert_eq!(p.entries[p.pair[0]].path, m.native);
    assert_eq!(p.table.as_ref().unwrap().files[0].path, m.native);
    h.get_by_label("1.000 ft");
    drop(h);
    crate::tests::remove(m.prj.parent().unwrap());
}

#[test]
fn late_answers_after_stop_or_change_of_plan_are_dropped() {
    with_page("late answer", |h, _| {
        compare_now(h);
        let answer = h.state_mut().validation.table.take().unwrap();
        for change in [false, true] {
            let (send, recv) = channel();
            let p = &mut h.state_mut().validation;
            p.work = Some(Job::Working(recv));
            p.cancel = Arc::default();
            let flag = p.cancel.clone();
            if change {
                press(h, "p02  Large storm");
            } else {
                p.stop();
            }
            assert!(flag.load(Ordering::Relaxed));
            send.send(Ok(Some(Answer::Compared(
                answer.clone(),
                Vec::new(),
                false,
            ))))
            .unwrap();
            h.run_steps(4);
            assert!(h.state().validation.table.is_none());
        }
    });
}

#[test]
fn input_changed_and_recount_refused() {
    with_page("input check", |h, m| {
        compare_now(h);
        date(&m.prj.with_extension("p01"), 100);
        press(h, "Check files");
        wait(h, "input", |a| a.validation.work.is_none());
        assert_eq!(h.state().validation.percent.load(Ordering::Relaxed), 100);
        assert!(h.state().validation.old);
        assert!(h.state().validation.copy().contains("Out of date"));
        let before = h.state().validation.table.clone().unwrap();
        result(&m.solver, 3., true);
        press(h, "Tolerances");
        press(h, "Count again");
        wait(h, "recount", |a| a.validation.work.is_none());
        assert!(Arc::ptr_eq(
            &before,
            h.state().validation.table.as_ref().unwrap()
        ));
        h.get_by_label_contains("changed before recounting");
    });
}

#[cfg(windows)]
#[test]
fn locked_file_is_not_a_change() {
    use std::os::windows::fs::OpenOptionsExt as _;
    with_page("locked check", |h, m| {
        compare_now(h);
        let _lock = soon(|| {
            fs::File::options()
                .read(true)
                .share_mode(0)
                .open(&m.solver)
                .inspect_err(|e| assert_eq!(e.raw_os_error(), Some(32), "{e}"))
        });
        press(h, "Check files");
        wait(h, "check", |a| a.validation.work.is_none());
        h.get_by_label("Could not check the results.");
        let p = &h.state().validation;
        assert!(!p.old && p.next.is_some());
    });
}

#[test]
fn automatic_check_preserves_typing_and_uses_metadata() {
    with_page("while typing", |h, m| {
        compare_now(h);
        press(h, "Tolerances");
        enter(h, "0.0");
        let original = m.solver.metadata().unwrap().modified().unwrap();
        result(&m.solver, 3., true);
        fs::File::options()
            .write(true)
            .open(&m.solver)
            .unwrap()
            .set_modified(original)
            .unwrap();
        h.state_mut().validation.next = Some(Instant::now());
        h.run_steps(2);
        assert!(!h.get_by_label("Compare").accesskit_node().is_disabled());
        wait(h, "automatic check", |a| {
            a.validation.next.is_some_and(|t| t > Instant::now())
        });
        h.event(egui::Event::Text("5".into()));
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert_eq!(h.state().validation.limits.unwrap().water_surface, 0.05);
        assert!(!h.state().validation.old);
    });
}

#[test]
fn bad_tolerances_are_rejected() {
    with_page("bad numbers", |h, _| {
        compare_now(h);
        press(h, "Tolerances");
        for value in ["0,05", "NaN", "inf", "-1", ""] {
            enter(h, value);
            h.key_press(egui::Key::Enter);
            h.run_steps(4);
            h.get_by_label_contains("Use a point, such as 0.05");
            assert_eq!(h.state().validation.limits.unwrap().water_surface, 0.01);
        }
    });
}

#[test]
fn compare_keeps_the_edited_tolerance() {
    with_page("keep tolerances", |h, _| {
        compare_now(h);
        press(h, "Tolerances");
        for value in ["1e99", "1e-12", "0.05"] {
            enter(h, value);
            h.key_press(egui::Key::Enter);
            h.run_steps(4);
            assert_eq!(
                h.state().validation.limits.unwrap().water_surface,
                value.parse::<f64>().unwrap()
            );
            assert!(
                h.ctx
                    .content_rect()
                    .contains_rect(h.get_by_label("Count again").rect())
            );
        }
        press(h, "Count again");
        wait(h, "recount", |a| a.validation.work.is_none());
        compare_now(h);
        h.get_by_label("Tolerances changed");
        assert_eq!(table(h).settings.water_surface, 0.05);
    });
}

#[test]
fn tab_to_the_next_measure() {
    with_page("keyboard rows", |h, _| {
        compare_now(h);
        h.get_by_label("Highest water surface").focus();
        h.step();
        h.key_press(egui::Key::Tab);
        h.step();
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        let p = &h.state().validation;
        assert_eq!(
            p.table.as_ref().unwrap().rows[p.row.unwrap()].quantity,
            v::Quantity::WaterSurface
        );
    });
}

fn tsv(h: &Window) -> Vec<csv::StringRecord> {
    let text = h.state().validation.copy();
    csv::ReaderBuilder::new()
        .delimiter(b'\t')
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes())
        .records()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn quoted_names_cannot_swallow_columns_or_be_formulas() {
    with_page("quoted names", |h, _| {
        compare_now(h);
        for name in ["\"=1+1\"\tNorth", "  \"@test", " +1", "-1", "\"Unclosed"] {
            let c = table(h);
            let Some(Numbers::Differences(d)) = &mut c.rows[0].numbers else {
                panic!()
            };
            d.largest.as_mut().unwrap().place = v::Place::Name(vec![name.into()]);
            let rows = tsv(h);
            let header = rows.iter().find(|r| r.get(0) == Some("Where")).unwrap();
            let index = header.iter().position(|s| s == "Place").unwrap();
            let row = rows
                .iter()
                .find(|r| r.get(1) == Some("Highest water surface"))
                .unwrap();
            assert_eq!(row.len(), header.len());
            let expected = if name == "\"Unclosed" {
                name.into()
            } else {
                format!("'{name}")
            };
            assert_eq!(&row[index], expected);
        }
    });
}

fn extra(h: &mut Window) {
    let c = table(h);
    let mut row = c.rows[0].clone();
    row.kind = v::Kind::Cells("Main".into());
    row.quantity = v::Quantity::FloodedCells;
    row.unit = "ft²";
    row.wet_depth = Some(0.1);
    row.numbers = Some(Numbers::Flooded(v::Flooded {
        in_both: v::Cells {
            number: 3,
            area: 78.25,
        },
        in_one: [
            v::Cells {
                number: 4,
                area: 22.5,
            },
            v::Cells {
                number: 2,
                area: 11.5,
            },
        ],
        in_neither: 99,
        within: 2,
        ..Default::default()
    }));
    c.not_in_model.retain(|s| s != "2D areas");
    c.rows.push(row);
    let vol = c
        .rows
        .iter_mut()
        .find(|r| r.quantity == v::Quantity::VolumeError)
        .unwrap();
    vol.reason = None;
    vol.lacks.clear();
    vol.numbers = Some(Numbers::Volume([
        v::Volume {
            error: Some(-2.5),
            unit: "Acre Feet".into(),
            percent: Some(0.125),
        },
        v::Volume {
            error: Some(-3.),
            unit: "1000 ft^3".into(),
            percent: Some(0.25),
        },
    ]));
    h.run_steps(4);
}

#[test]
fn volume_keeps_each_unit_and_percent() {
    with_page("volume units", |h, _| {
        compare_now(h);
        extra(h);
        let rows = tsv(h);
        let row = rows
            .iter()
            .find(|r| r.get(1) == Some("Volume error"))
            .unwrap();
        for s in ["-2.5", "Acre Feet", "0.125", "-3", "1000 ft^3", "0.25"] {
            assert!(row.iter().any(|x| x == s), "{s}");
        }
        press(h, "Volume error");
        h.run_steps(4);
        h.get_by_label("First  -2.5 Acre Feet (0.125%)");
        h.get_by_label("Second  -3 × 1000 ft³ (0.25%)");
    });
}

#[test]
fn flooded_cells_keep_areas_and_depth_units() {
    with_page("flood units", |h, _| {
        compare_now(h);
        extra(h);
        let rows = tsv(h);
        let row = rows
            .iter()
            .find(|r| r.get(1) == Some("Flooded cells"))
            .unwrap();
        for s in ["ft²", "3", "78.25", "22.5", "11.5", "99"] {
            assert!(row.iter().any(|x| x == s), "{s}");
        }
        assert!(row.iter().filter(|&s| s == "ft").count() >= 2);
        h.get_by_label_contains("Wet above 0.1 ft");
    });
}

#[test]
fn copy_identifies_the_comparison() {
    with_page("table identity", |h, _| {
        compare_now(h);
        let c = table(h);
        c.settings.flow_share = 0.14;
        let hash = c.files[0]
            .sha256
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let text = h.state().validation.copy();
        for s in [
            "Small storm",
            "p01",
            "HEC-RAS",
            "Fast Unsteady Engine",
            "Second minus first",
            &hash,
            "Tolerances changed",
            "Not in this model",
            "Mean",
            "99%",
        ] {
            assert!(text.contains(s), "{s}");
        }
        assert!(!text.contains("14.000000000000002"));
    });
}

#[test]
fn evidence_is_visible_without_opening_a_row() {
    with_page("evidence", |h, _| {
        compare_now(h);
        extra(h);
        let c = table(h);
        let o = &mut c.files[0].origin;
        o.file.finished = Known(false);
        o.file.unstable = Known(v::Moment(1_704_150_000_000));
        o.record = Ok(v::Run {
            steps_redone: Known(7),
            steps_not_converged: Known(9),
            ..Default::default()
        });
        c.files[1].origin.record = Err(v::RecordIssue::Absent);
        c.times_left_out[0] = vec![v::Moment(1_704_139_200_000), v::Moment(1_704_142_800_000)];
        let r = c
            .rows
            .iter_mut()
            .find(|r| r.quantity == v::Quantity::Flow)
            .unwrap();
        r.left_out.times = [2, 0];
        let Some(Numbers::Differences(d)) = &mut r.numbers else {
            panic!()
        };
        d.missing = [1, 0];
        let numbers = c.rows[0].numbers.clone();
        let r = c
            .rows
            .iter_mut()
            .find(|r| r.quantity == v::Quantity::HighestVelocity)
            .unwrap();
        r.numbers = numbers;
        r.reason = None;
        r.lacks.clear();
        r.word = Some(v::Word::Differs);
        let Some(Numbers::Differences(d)) = &mut r.numbers else {
            panic!()
        };
        d.other_way = 1;
        let largest = d.largest.as_mut().unwrap();
        largest.values = [-10., 11.];
        largest.tolerance = c.settings.velocity;
        h.run_steps(5);
        picture(h, "validate-evidence");
        h.set_size([900., 560.].into());
        h.state_mut().settings.dark = true;
        h.run_steps(4);
        picture(h, "validate-evidence-small");
        h.set_size(SIZE.into());
        h.run_steps(4);
        for text in [
            "Unstable at 2024",
            "7 steps redone",
            "9 not converged",
            "As found",
            "1 missing in first",
            "1 reversed",
            "2 times left out",
            "Upper, 120",
            "Not compared",
            "unknown",
        ] {
            assert!(
                h.query_all_by_label_contains(text).next().is_some(),
                "{text}"
            );
            assert!(h.state().validation.copy().contains(text), "{text}");
        }
    });
}

#[test]
fn boundary_and_rounding_are_explained() {
    with_page("precision", |h, _| {
        compare_now(h);
        for (n, label) in [
            (0.0100004, "0.0100004 ft"),
            (0.010000000707805157, "> 0.010 ft"),
        ] {
            let Some(Numbers::Differences(d)) = &mut table(h).rows[0].numbers else {
                panic!()
            };
            d.largest.as_mut().unwrap().difference = n;
            h.run_steps(3);
            h.get_by_label(label);
        }
        let r = &mut table(h).rows[0];
        let Some(Numbers::Differences(d)) = &mut r.numbers else {
            panic!()
        };
        d.outside = 0;
        d.inside = 1;
        let l = d.largest.as_mut().unwrap();
        l.values = [5000., 5000.01025390625];
        l.difference = l.values[1] - l.values[0];
        r.word = Some(v::Word::WithinTolerance);
        h.run_steps(4);
        press(h, "Highest water surface");
        h.run_steps(4);
        h.get_by_label_contains("32-bit");
    });
}
struct Made {
    prj: PathBuf,
    project: PathBuf,
    native: PathBuf,
    solver: PathBuf,
}

/// The project's own result, a HEC-RAS run and a solver's run of p01. The plan in **Plans** is p02.
fn made(name: &str) -> Made {
    let (prj, _) = small_project(name);
    let solver = earlier(&prj, "p01", "solver", "written", input_of(&prj, "p01"));
    let project = prj.with_extension("p01.hdf");
    let native = prj.with_file_name("fast-unsteady-runs/hec-ras/M.p01-1/M.p01.hdf");
    fs::create_dir_all(native.parent().unwrap()).unwrap();
    let read = engine::written_ms(&prj.with_extension("p01")).unwrap();
    let record = serde_json::json!({"schema":"ras-commander-desktop-hec-ras-run/v1","plan":"p01",
        "hec_ras":"7.0.2","started_ms":read,"read_ms":read, "seconds":2.0});
    fs::write(native.with_file_name("run.json"), record.to_string()).unwrap();
    result(&native, 2., false);
    result(&project, 0., false);
    result(&solver, 1., true);
    Made {
        prj,
        project,
        native,
        solver,
    }
}

type Window = egui_kittest::Harness<'static, App>;

fn page(made: &Made) -> Window {
    let mut app = App::new(Settings::default());
    app.engine = None;
    app.hold_maps = true;
    open(&mut app, &made.prj);
    let mut h = sized(app, SIZE, 1.);
    press(&mut h, "Validate");
    h.run_steps(4);
    press(&mut h, "p01  Small storm");
    h.run_steps(4);
    h
}

fn click_during(h: &mut Window, name: &str, change: impl FnOnce(&mut App)) {
    h.get_by_label(name).hover();
    h.step();
    let pos = h.get_by_label(name).rect().center();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    h.event(button(true));
    h.step();
    change(h.state_mut());
    h.event(button(false));
    step_once(h);
}

#[test]
fn a_notice_keeps_the_click_and_keyboard_on_the_page() {
    with_page("notice while checking", |h, _| {
        compare_now(h);
        h.get_by_label("Tolerances").focus();
        h.step();
        let focused = |h: &Window| h.get_by_label("Tolerances").accesskit_node().is_focused();
        assert!(focused(h));
        let notice = |a: &mut App| a.report(Notice::General, "A notice".into());
        notice(h.state_mut());
        h.step();
        assert!(focused(h));
        h.state_mut().notices.clear();
        h.step();
        assert!(focused(h));
        click_during(h, "Tolerances", notice);
        assert!(h.state().validation.limits.is_some());
        h.step();
        click_during(h, "Check files", |a| a.notices.clear());
        assert!(h.state().validation.work.is_some());
        wait(h, "check", |a| a.validation.work.is_none());
    });
}

fn compare_now(h: &mut Window) {
    press(h, "Compare");
    compared(h);
}

fn compared(h: &mut Window) {
    let started = h.state().validation.work.is_some();
    wait(h, "comparison", |a| a.validation.work.is_none());
    h.run_steps(4);
    let page = &h.state().validation;
    assert!(
        page.table.is_some() || page.error.is_some(),
        "no answer from Compare: seen at work {started}, {} results, {:?}, asked to stop {}",
        page.entries.len(),
        page.notice,
        page.cancel.load(std::sync::atomic::Ordering::Relaxed),
    );
}

fn left(h: &Window) -> Vec<String> {
    let page = &h.state().validation;
    page.pair
        .iter()
        .filter_map(|&i| page.entries.get(i))
        .map(|e| format!("{} {}", e.name, e.when))
        .collect()
}

fn date(path: &Path, secs: u64) -> String {
    let at = std::time::SystemTime::now() + Duration::from_secs(secs);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
    chrono::DateTime::<chrono::Local>::from(at)
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

#[test]
fn solver_appears_as_soon_as_its_run_ends() {
    let _window = one_window();
    let (prj, engine) = small_project("rv1");
    let dir = prj.parent().unwrap().to_owned();
    does(&dir, "02", "hold");
    let mut app = App::new(Settings::default());
    app.engine = Some(engine);
    app.hold_maps = true;
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "assessment", checked);
    press(&mut h, "Run, Compute");
    wait(&mut h, "start", |a| {
        a.before.is_none() && !a.running.is_empty()
    });
    press(&mut h, "Validate");
    h.run_steps(4);
    let start = Instant::now();
    loop {
        let folder = fs::read_dir(dir.join("fast-unsteady-runs"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.join("results.partial").exists());
        if let Some(path) = folder {
            fs::write(path.join("go"), "finish").unwrap();
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "no folder");
        std::thread::sleep(Duration::from_millis(50));
    }
    wait(&mut h, "end", |a| !a.busy());
    h.run_steps(6);
    assert_eq!(h.state().validation.entries.len(), 1);
    drop(h);
    crate::tests::remove(dir);
}
#[test]
fn unreadable_results_and_failed_runs_say_why() {
    with_page("omissions", |h, _| {
        let app = h.state_mut();
        app.make
            .failed
            .insert("p01".into(), "Calculation interrupted".into());
        let p = Arc::make_mut(app.project.as_mut().unwrap());
        p.plans[0]
            .results_not_read
            .push("File still being written".into());
        p.hec_ras_runs[0].output = None;
        h.run_steps(3);
        for name in [
            "Calculation interrupted",
            "File still being written",
            "not there any more",
        ] {
            h.get_by_label_contains(name);
        }
    });
}
#[test]
fn limits_on_long_lists() {
    with_page("long lists", |h, _| {
        compare_now(h);
        let c = table(h);
        c.rows[0].left_out.times = [120, 0];
        c.times_left_out[0] = (0..120).map(v::Moment).collect();
        press(h, "Highest water surface");
        h.run_steps(4);
        h.get_by_label_contains("20 more");
    });
}

#[test]
fn arrival_during_a_refresh_stays_with_its_plan() {
    with_page("refresh in progress", |h, m| {
        compare_now(h);
        let answer = h.state_mut().validation.table.take().unwrap();
        for change in [false, true] {
            let (send, recv) = channel();
            let p = &mut h.state_mut().validation;
            p.work = Some(Job::Working(recv));
            p.cancel = Arc::default();
            if change {
                date(&m.project, 400);
            }
            read_again(h);
            let reply = if change {
                Arc::new((*answer).clone())
            } else {
                answer.clone()
            };
            send.send(Ok(Some(Answer::Compared(reply, Vec::new(), false))))
                .unwrap();
            h.run_steps(4);
            let p = &h.state().validation;
            assert_eq!(p.plan, Some(0));
            assert!(Arc::ptr_eq(&answer, p.table.as_ref().unwrap()));
            assert_eq!(p.old, change);
            if change {
                h.get_by_label_contains("Comparison stopped because");
            }
        }
    });
}

#[test]
fn record_issues_and_requested_solver_are_distinct() {
    with_page("record notes", |h, _| {
        assert!(left(h)[1].contains("requested Pure Rust"));
        h.state_mut().runs[0].report["engine_report"] =
            serde_json::json!({"solver":"native-skyline"});
        read_again(h);
        h.run_steps(3);
        assert!(left(h)[1].contains("the engine's own 1D solver"));
        compare_now(h);
        for (issue, msg) in [
            (v::RecordIssue::Unreadable, "Run record unreadable"),
            (
                v::RecordIssue::UnknownSchema,
                "Run record version not recognised",
            ),
            (v::RecordIssue::Unverified, "Run record not matched"),
        ] {
            table(h).files[0].origin.record = Err(issue);
            h.run_steps(4);
            assert!(h.query_all_by_label_contains(msg).next().is_some(), "{msg}");
        }
    });
}

#[test]
fn partial_times_and_repeat_extremes_have_names() {
    with_page("partial times", |h, _| {
        compare_now(h);
        let r = &mut table(h).rows[0];
        r.kind = v::Kind::Faces("North".into());
        let Some(Numbers::Differences(d)) = &mut r.numbers else {
            panic!()
        };
        let l = d.largest.as_mut().unwrap();
        l.place = v::Place::Number(42);
        l.times = [Some(v::Moment(0)), None];
        r.repeats = Some(v::Spread {
            distance: 0.5,
            unit: "ft".into(),
            place: Some(v::Place::Number(93)),
            runs: [0, 1],
            times: [Some(v::Moment(0)), Some(v::Moment(3600000))],
        });
        h.run_steps(4);
        press(h, "Highest water surface");
        h.run_steps(4);
        for s in [
            "face 42",
            "face 93",
            "First 1970",
            "Low run 1970",
            "High run 1970",
        ] {
            assert!(h.query_all_by_label_contains(s).next().is_some(), "{s}");
        }
    });
}

#[test]
fn signed_zero_is_zero() {
    with_page("signed zero", |h, _| {
        compare_now(h);
        let Some(Numbers::Differences(d)) = &mut table(h).rows[0].numbers else {
            panic!()
        };
        let l = d.largest.as_mut().unwrap();
        l.difference = -0.;
        l.values = [0., -0.];
        h.run_steps(4);
        assert!(h.query_all_by_label_contains("-0.000 ft").next().is_none());
        assert!(!h.state().validation.copy().contains("\t-0\t"));
    });
}

#[path = "last_tests.rs"]
mod last_tests;

#[path = "map_tests.rs"]
mod map_tests;

#[path = "report_tests.rs"]
mod report_tests;

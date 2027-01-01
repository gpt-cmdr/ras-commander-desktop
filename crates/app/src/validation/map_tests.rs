use super::*;

#[test]
fn difference_map_requires_a_comparison_and_names_a_row_without_a_place() {
    with_page("map row", |h, _| {
        assert!(h.state().validation.diff.map.is_none());
        compare_now(h);
        extra(h);
        press(h, "Volume error");
        h.run_steps(4);
        h.get_by_label("Volume error has no single place.");
        assert!(h.state().validation.diff.map.is_none());
    });
}

use crate::validate_tests::hdf;
#[path = "../../../core/tests/data/squares.rs"]
mod squares;

fn squares(path: &Path, metric: bool, second: bool) {
    fs::write(path, squares::squares(metric, second).bytes()).unwrap();
}

#[test]
fn difference_map_shows_the_highest_water_surface() {
    with_page("map squares", |h, m| {
        squares(&m.project, false, false);
        squares(&m.solver, false, true);
        compare_now(h);
        h.get_by_label("Highest water surface");
        assert!(h.state().validation.copy().contains("cell 0"));
        ready(h);
        h.get_by_label("Highest");
        h.get_by_label("2024-01-01 01:00:00");
    });
}

fn ready(h: &mut Window) {
    wait(h, "read differences", |a| {
        a.validation.diff.progress().is_none()
    });
    h.run_steps(8);
    h.get_by_label("Full extent");
    wait(h, "draw differences", |a| {
        !a.validation.diff.map.as_ref().unwrap().drawing()
    });
}

fn at(h: &Window, p: [f64; 2]) -> egui::Pos2 {
    h.state().validation.diff.map.as_ref().unwrap().seen_at(p)
}

fn click(h: &mut Window, p: egui::Pos2) {
    h.run_steps(4);
    h.hover_at(p);
    h.step();
    h.drag_at(p);
    h.step();
    h.drop_at(p);
    h.run_steps(3);
}

fn pixels(h: &mut Window, points: [[f64; 2]; 3], colors: [[u8; 3]; 3]) {
    let start = Instant::now();
    loop {
        let image = h.render().unwrap();
        let seen = points.map(|p| {
            let pos = at(h, p) * h.ctx.pixels_per_point();
            image.get_pixel(pos.x as u32, pos.y as u32).0
        });
        if seen
            .iter()
            .zip(colors)
            .all(|(a, b)| (0..3).all(|i| a[i].abs_diff(b[i]) < 9))
        {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(6),
            "at {points:?}: {seen:?} expected {colors:?}"
        );
        h.run_steps(3);
    }
}

const SHADES: [[u8; 3]; 3] = [[184, 72, 0], [0, 68, 135], [183, 189, 194]];

#[test]
fn difference_map_positions_colours_and_values() {
    for metric in [false, true] {
        with_page(if metric { "metric map" } else { "turned map" }, |h, m| {
            squares(&m.project, metric, false);
            squares(&m.solver, metric, true);
            compare_now(h);
            ready(h);
            let unit = if metric { "m" } else { "ft" };
            let xy = |x: f64| if metric { [x, 5.] } else { [95., 20. + x] };
            let cells = [5., 15., 25.].map(xy);
            h.get_by_label(&format!("cell 0 · First 11 · Second 13 · Δ 2 {unit}"));
            picture(
                h,
                if metric {
                    "difference-metres"
                } else {
                    "difference-turned"
                },
            );
            assert!((30.0..300.0).contains(&at(h, cells[0]).distance(at(h, cells[1]))));
            pixels(h, cells, SHADES);
            click(h, at(h, cells[1]));
            h.get_by_label(&format!("cell 1 · First 12 · Second 10.5 · Δ -1.5 {unit}"));
            press(h, "Highest velocity");
            ready(h);
            h.get_by_label(&format!("face 0 · First 1 · Second -3 · Δ 2 {unit}/s"));
            let faces = [0., 10., 20.].map(xy);
            let view = h
                .state()
                .validation
                .diff
                .map
                .as_ref()
                .unwrap()
                .drawn_at()
                .unwrap()
                .0;
            assert!(at(h, faces[0]).distance(view.center()) < 3.);
            press(h, "Full extent");
            h.run_steps(8);
            pixels(h, faces, SHADES);
            click(h, at(h, faces[1]));
            h.get_by_label(&format!("face 1 · First -3 · Second 1.5 · Δ -1.5 {unit}/s"));
            picture(
                h,
                if metric {
                    "difference-faces-metric"
                } else {
                    "difference-faces"
                },
            );
            press(h, "Close details");
            press(h, "Tolerances");
            enter(h, "1.75");
            press(h, "Count again");
            wait(h, "recount", |a| a.validation.work.is_none());
            press(h, "Highest water surface");
            ready(h);
            press(h, "Full extent");
            h.run_steps(8);
            pixels(h, cells, [SHADES[0], SHADES[2], SHADES[2]]);
            click(h, at(h, cells[1]));
            h.get_by_label(&format!("cell 1 · First 12 · Second 10.5 · Δ -1.5 {unit}"));
        });
    }
}

#[test]
fn difference_map_time_and_small_window() {
    let _window = one_window();
    let m = made("map size");
    squares(&m.project, false, false);
    squares(&m.solver, false, true);
    let mut a = App::new(Settings::default());
    a.engine = None;
    a.hold_maps = true;
    open(&mut a, &m.prj);
    let mut h = sized(a, [900., 560.], 2.);
    press(&mut h, "Validate");
    press(&mut h, "p01  Small storm");
    compare_now(&mut h);
    press(&mut h, "Water surface over time");
    ready(&mut h);
    for dark in [false, true] {
        h.state_mut().settings.dark = dark;
        h.run_steps(10);
        for name in [
            "Second minus first",
            "±0.01 ft",
            "−2",
            "+2",
            "2024-01-01 01:00:00",
            "Table",
        ] {
            assert!(
                h.ctx
                    .content_rect()
                    .contains_rect(h.get_by_label(name).rect())
            );
        }
        picture(
            &mut h,
            if dark {
                "difference-dark"
            } else {
                "difference-light"
            },
        );
    }
    let previous = h.state_mut().validation.diff.hold();
    h.run_steps(3);
    assert!(h.state().validation.diff.map.is_none());
    h.get_by_label("Output time").focus();
    h.step();
    h.key_press(egui::Key::ArrowLeft);
    h.run_steps(3);
    assert!(!previous());
    ready(&mut h);
    h.get_by_label("2024-01-01 00:00:00");
    h.get_by_label("+2");
    press(&mut h, "Full extent");
    h.run_steps(10);
    pixels(&mut h, [[95., 25.], [95., 35.], [95., 45.]], [SHADES[2]; 3]);
    press(&mut h, "Table");
    assert!(h.query_by_label("Full extent").is_none());
    drop(h);
    fs::remove_dir_all(m.prj.parent().unwrap()).unwrap();
}

#[test]
fn difference_map_changes_while_the_reader_is_busy() {
    with_page("map waits", |h, m| {
        squares(&m.project, false, false);
        squares(&m.solver, false, true);
        compare_now(h);
        ready(h);
        let late = h.state_mut().validation.diff.hold();
        h.run_steps(3);
        assert!(h.state().validation.diff.map.is_none());
        press(h, "Highest velocity");
        assert!(!late());
        ready(h);
        h.get_by_label_contains("face 0 · First 1");
        let late = h.state_mut().validation.diff.hold();
        h.run_steps(3);
        press(h, "Compare");
        assert!(!late());
        wait(h, "new comparison", |a| a.validation.work.is_none());
        ready(h);
        let late = h.state_mut().validation.diff.hold();
        h.run_steps(3);
        let view = h.state().map.camera();
        press(h, "Plans");
        assert!(h.query_by_label_contains("face 0 · First 1").is_none());
        assert!(late());
        h.run_steps(4);
        assert_eq!(view.center, h.state().map.camera().center);
        press(h, "Validate");
        ready(h);
        h.get_by_label_contains("face 0 · First 1");
        let late = h.state_mut().validation.diff.hold();
        h.run_steps(3);
        press(h, "Stop comparison");
        assert!(late());
        h.run_steps(3);
        h.get_by_label("Read map");
        assert!(h.state().validation.diff.map.is_none());
        press(h, "Read map");
        ready(h);
        let late = h.state_mut().validation.diff.hold();
        h.run_steps(3);
        press(h, "p02  Large storm");
        assert!(!late());
        h.run_steps(3);
        assert!(h.state().validation.diff.map.is_none());
    });
}

#[test]
fn difference_map_changed_file_is_refused() {
    with_page("map changed", |h, m| {
        squares(&m.project, false, false);
        squares(&m.solver, false, true);
        compare_now(h);
        ready(h);
        date(&m.solver, 120);
        press(h, "Highest velocity");
        wait(h, "changed", |a| a.validation.diff.progress().is_none());
        h.get_by_label("Out of date");
        assert!(h.state().validation.diff.map.is_none());
    });
}

#[test]
fn difference_map_flooded_missing_and_dry() {
    with_page("map flood", |h, m| {
        let path = "Results/Unsteady/Output/Output Blocks/Base Output/Summary Output/2D Flow Areas/A/Maximum Water Surface";
        let write = |first: f64, second: f64| {
            for (side, file) in [(false, &m.project), (true, &m.solver)] {
                let mut f = squares::squares(true, side);
                f.set(path, [0, usize::from(side)], 10.);
                f.set(path, [0, 2], if side { second } else { first });
                fs::write(file, f.bytes()).unwrap();
            }
        };
        write(11., 12.);
        compare_now(h);
        ready(h);
        press(h, "Flooded cells");
        ready(h);
        h.get_by_label("First only");
        h.get_by_label("Second only");
        let centers = [[5., 5.], [15., 5.], [25., 5.]];
        pixels(h, centers, [SHADES[0], SHADES[1], [18, 139, 137]]);
        picture(h, "difference-flood");
        write(f64::NAN, 12.);
        compare_now(h);
        ready(h);
        h.get_by_label("Missing");
        pixels(h, centers, [SHADES[0], SHADES[1], [57, 53, 67]]);
        write(10., 10.);
        compare_now(h);
        ready(h);
        h.get_by_label("Dry");
        pixels(h, centers, [SHADES[0], SHADES[1], [231, 223, 204]]);
    });
}

#[test]
fn difference_map_sections_are_matched_by_name() {
    use hdf::Values::*;
    with_page("map sections", |h, m| {
        for (file, second) in [(&m.project, false), (&m.solver, true)] {
            let mut f = hdf::File::default();
            let plan = "Plan Data/Plan Information";
            for (group, k, s) in [
                ("", "Units System", "SI Units"),
                ("Results/Unsteady", "Program Version", "HEC-RAS 7.0.2"),
                (plan, "Simulation Start Time", "01JAN2024 00:00:00"),
                (plan, "Simulation End Time", "01JAN2024 01:00:00"),
            ] {
                f.say(group, k, &[], Text(hdf::texts(&[s])));
            }
            f.put(
                "Results/Unsteady/Output/Output Blocks/Base Output/Unsteady Time Series/Time Date Stamp",
                &[2],
                Text(hdf::texts(&["01JAN2024 00:00:00", "01JAN2024 01:00:00"])),
            );
            let stations = if second {
                ["1000", "900", "800"]
            } else {
                ["800", "900", "1000"]
            };
            f.put(
                "Geometry/Cross Sections/Attributes",
                &[3],
                Columns(vec![
                    ("River", hdf::texts(&["River"; 3])),
                    ("Reach", hdf::texts(&["Upper"; 3])),
                    ("RS", hdf::texts(&stations)),
                ]),
            );
            f.put(
                "Geometry/Cross Sections/Polyline Info",
                &[3, 4],
                I32(vec![0, 2, 0, 1, 2, 2, 1, 1, 4, 2, 2, 1]),
            );
            f.put(
                "Geometry/Cross Sections/Polyline Parts",
                &[3, 2],
                I32(vec![0, 2, 0, 2, 0, 2]),
            );
            f.put(
                "Geometry/Cross Sections/Polyline Points",
                &[6, 2],
                F64(vec![0., 0., 0., 10., 10., 0., 10., 10., 20., 0., 20., 10.]),
            );
            let mut pairs = if second {
                vec![13.001, 10.5, 13.]
            } else {
                vec![11., 12., 13.]
            };
            pairs.extend([0.; 3]);
            f.put("Results/Unsteady/Output/Output Blocks/Base Output/Summary Output/Cross Sections/Maximum Water Surface",&[2,3],F64(pairs));
            fs::write(file, f.bytes()).unwrap();
        }
        compare_now(h);
        ready(h);
        pixels(h, [[0., 5.], [10., 5.], [20., 5.]], SHADES);
        click(h, at(h, [10., 5.]));
        h.get_by_label("River, Upper, 900 · First 12 · Second 10.5 · Δ -1.5 m");
        picture(h, "difference-sections");
    });
}

#[test]
fn difference_map_click_agrees_with_the_table() {
    with_page("map values", |h, m| {
        squares(&m.project, false, false);
        squares(&m.solver, false, true);
        compare_now(h);
        ready(h);
        click(h, at(h, [95., 35.]));
        click(h, at(h, [95., 25.]));
        let c = h.state().validation.table.as_ref().unwrap();
        let row = c
            .rows
            .iter()
            .find(|r| r.quantity == v::Quantity::HighestWaterSurface)
            .unwrap();
        let Some(Numbers::Differences(d)) = &row.numbers else {
            panic!()
        };
        let l = d.largest.as_ref().unwrap();
        h.get_by_label(&format!(
            "cell {} · First {} · Second {} · Δ {} {}",
            l.place, l.values[0], l.values[1], l.difference, row.unit
        ));
        press(h, "Volume error");
        h.run_steps(4);
        assert!(h.state().validation.diff.map.is_none());
        h.get_by_label_contains("Volume error · Not compared.");
    });
}

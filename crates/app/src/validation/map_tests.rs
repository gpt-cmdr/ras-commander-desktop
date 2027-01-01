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
pub(super) mod squares;

pub(super) fn squares(path: &Path, metric: bool, second: bool) {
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
            h.get_by_label(&format!("cell 0 · First 11 · Second 13 · Δ 2.000 {unit}"));
            picture(
                h,
                if metric {
                    "repair-normal"
                } else {
                    "repair-turned"
                },
            );
            assert!((30.0..300.0).contains(&at(h, cells[0]).distance(at(h, cells[1]))));
            pixels(h, cells, SHADES);
            click(h, at(h, cells[1]));
            h.get_by_label(&format!(
                "cell 1 · First 12 · Second 10.5 · Δ -1.500 {unit}"
            ));
            press(h, "Highest velocity");
            ready(h);
            h.get_by_label(&format!("face 0 · First 1 · Second -3 · Δ 2.000 {unit}/s"));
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
            h.get_by_label(&format!(
                "face 1 · First -3 · Second 1.5 · Δ -1.500 {unit}/s"
            ));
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
            h.get_by_label(&format!(
                "cell 1 · First 12 · Second 10.5 · Δ -1.500 {unit}"
            ));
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
        picture(&mut h, if dark { "repair-dark" } else { "repair-light" });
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
        swatch(h, "First only", 12., SHADES[1]);
        swatch(h, "Second only", 12., SHADES[0]);
        let centers = [[5., 5.], [15., 5.], [25., 5.]];
        pixels(h, centers, [SHADES[0], SHADES[1], [18, 139, 137]]);
        picture(h, "repair-flood");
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
        h.get_by_label("River, Upper, 900 · First 12 · Second 10.5 · Δ -1.500 m");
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
            "cell {} · First {} · Second {} · Δ {:.3} {}",
            l.place, l.values[0], l.values[1], l.difference, row.unit
        ));
        press(h, "Volume error");
        h.run_steps(4);
        assert!(h.state().validation.diff.map.is_none());
        h.get_by_label_contains("Volume error · Not compared.");
    });
}

fn series(h: &mut Window, m: &Made) {
    use hdf::Values::*;
    for (path, second) in [(&m.project, false), (&m.solver, true)] {
        let mut f = squares::squares(true, second);
        let dir = "Results/Unsteady/Output/Output Blocks/Base Output/Unsteady Time Series";
        f.put(
            &format!("{dir}/Time Date Stamp"),
            &[5],
            Text(
                (0..=4)
                    .map(|j| format!("01JAN2024 0{}:{:02}:00", j / 4, 15 * (j % 4)))
                    .collect(),
            ),
        );
        for (name, n) in [("Water Surface", 11), ("Face Velocity", 10)] {
            let t = f.table(&format!("{dir}/2D Flow Areas/A/{name}"));
            let F64(v) = &mut t.values else { panic!() };
            let mut more = v[..n].repeat(3);
            if second && name == "Water Surface" {
                more[n * 2 + 1] = 11.25;
            }
            more.extend_from_slice(v);
            *v = more;
            t.size[0] = 5;
        }
        fs::write(path, f.bytes()).unwrap();
    }
    compare_now(h);
    press(h, "Water surface over time");
    ready(h);
}

fn arrows(h: &mut Window, n: usize) {
    h.get_by_label("Output time").focus();
    h.step();
    for _ in 0..n {
        h.key_press(egui::Key::ArrowLeft);
        h.step();
    }
}

#[test]
fn difference_map_count_again_catches_a_disguised_change() {
    with_page("same date", |h, m| {
        replace_result(h, m, false);
        press(h, "Tolerances");
        press(h, "Count again");
        wait(h, "check hashes", |a| a.validation.work.is_none());
        h.get_by_label_contains("changed before recounting");
        press(h, "Tolerances");
        h.run_steps(8);
        assert!(h.query_by_label("Full extent").is_none());
        assert!(h.state().validation.diff.progress().is_none());
        h.set_size([900., 560.].into());
        h.run_steps(5);
        assert!(h.get_by_label("Map").accesskit_node().is_disabled());
    });
}

#[test]
fn difference_map_crossing_in_the_middle() {
    with_page("crossing", |h, m| {
        for (path, second) in [(&m.project, false), (&m.solver, true)] {
            fs::write(path, squares::crossing(second).bytes()).unwrap();
        }
        compare_now(h);
        ready(h);
        h.get_by_label("1 cell has no valid outline in the file and isn't drawn.");
        click(h, at(h, [25., 5.]));
        h.get_by_label_contains("cell 2 · First 13 · Second 13.001");
        pixels(
            h,
            [[5., 5.], [15., 5.], [25., 5.]],
            [SHADES[0], [222, 229, 235], SHADES[2]],
        );
        picture(h, "repair-crossing");
    });
}

#[test]
fn difference_map_extent_is_ready_before_the_window() {
    let mut shapes = layers::Shapes::default();
    shapes.push([[[0., 0.], [0., 1.], [1., 1.], [0., 0.]]]);
    let layer = shapes::differences(shapes, true, &Default::default(), &[Color32::BLUE]).unwrap();
    assert!(layer.clone().ambiguous_areas_measure().is_none());
}

#[test]
fn difference_map_dense_hits() {
    let _window = one_window();
    for cells in [true, false] {
        let mut shapes = layers::Shapes::default();
        // 1,200 strips within one point, and one distant strip to set the scale.
        for i in (0..1200).chain([1_000_000]) {
            let x = i as f64;
            if cells {
                shapes.push([[[x, 0.], [x, 1000.], [x + 1., 1000.], [x + 1., 0.], [x, 0.]]]);
            } else {
                shapes.push([[[x, 0.], [x, 1000.]]]);
            }
        }
        let layer =
            shapes::differences(shapes, cells, &Default::default(), &[Color32::BLUE]).unwrap();
        let m = Map::difference(layer, "m", None, None);
        let mut h = egui_kittest::Harness::builder()
            .with_size([900., 480.])
            .wgpu()
            .build_ui_state(
                |ui, s: &mut (Map, Option<usize>)| {
                    s.0.logic(ui.ctx(), None);
                    if let Some(i) = s.0.difference_view(ui, None) {
                        s.1 = Some(i)
                    }
                },
                (m, None),
            );
        h.run_steps(12);
        let p = h.state().0.seen_at([10.5, 500.]);
        h.hover_at(p);
        h.step();
        h.drag_at(p);
        h.step();
        h.drop_at(p);
        h.run_steps(4);
        let (map, hit) = h.state();
        if cells {
            assert_eq!(*hit, Some(10));
        } else {
            assert_eq!(*hit, None);
            assert!(map.notes.iter().any(|n| n.contains("Zoom in")));
        }
    }
}

#[test]
fn difference_map_fixed_panel_and_four_steps() {
    with_page("four steps", |h, m| {
        series(h, m);
        let pos = |h: &Window| h.get_by_label("Largest difference").rect().top();
        let edge = h
            .state()
            .validation
            .diff
            .map
            .as_ref()
            .unwrap()
            .drawn_at()
            .unwrap()
            .0
            .center_bottom();
        let old = pos(h);
        h.hover_at(edge);
        h.step();
        h.drag_at(edge);
        h.step();
        let taller = edge + egui::vec2(0., 55.);
        h.hover_at(taller);
        h.step();
        h.drop_at(taller);
        h.run_steps(4);
        let before = pos(h);
        assert!(before > old + 30., "{old} {before}");
        h.state_mut().validation.diff.paused = true;
        arrows(h, 4);
        h.run_steps(5);
        assert_eq!(pos(h), before);
        let pending = h
            .get_by_label_contains("Reading 2024-01-01 00:00:00")
            .rect();
        let shown = h.get_by_label("2024-01-01 01:00:00").rect();
        assert!(
            pending
                .y_range()
                .contains(h.get_by_label("Output time").rect().center().y)
        );
        assert!(
            shown.y_range().contains(
                h.get_by_label_contains("cell 0 · First 11")
                    .rect()
                    .center()
                    .y
            )
        );
        assert!(h.state().validation.diff.map.is_some());
        picture(h, "repair-reading");
        h.state_mut().validation.diff.paused = false;
        ready(h);
        h.get_by_label("2024-01-01 00:00:00");
        assert_eq!(pos(h), before);
        let late = h.state_mut().validation.diff.hold();
        h.run_steps(4);
        assert_eq!(pos(h), before);
        assert!(late());
        ready(h);
        assert_eq!(pos(h), before);
    });
}

#[test]
fn difference_map_drag_and_stop_keep_the_mesh() {
    with_page("drag time", |h, m| {
        series(h, m);
        let mesh = h.state().validation.diff.geometry();
        h.state_mut().validation.diff.paused = true;
        let bar = h.get_by_label("Output time").rect();
        let at = |k: f32| egui::pos2(bar.left() + k * bar.width(), bar.center().y);
        h.hover_at(at(0.98));
        h.step();
        h.drag_at(at(0.98));
        h.step();
        for x in [0.75, 0.5, 0.25, 0.] {
            h.hover_at(at(x));
            h.run_steps(2);
        }
        h.drop_at(at(0.));
        h.run_steps(3);
        assert_eq!(bar, h.get_by_label("Output time").rect());
        h.get_by_label_contains("Reading 2024-01-01 00:00:00");
        press(h, "Stop comparison");
        h.state_mut().validation.diff.paused = false;
        ready(h);
        h.get_by_label("2024-01-01 01:00:00");
        assert!(mesh.ptr_eq(&h.state().validation.diff.geometry()));
        arrows(h, 4);
        ready(h);
        assert!(mesh.ptr_eq(&h.state().validation.diff.geometry()));
        h.get_by_label("2024-01-01 00:00:00");
        assert!(bar.width() > 180.);
    });
}

#[test]
fn difference_map_every_height_and_tolerances() {
    with_page("room", |h, m| {
        series(h, m);
        h.get_by_label_contains("First  HEC-RAS").click();
        h.run_steps(14);
        for height in [800., 784., 750., 720., 680., 560.] {
            h.set_size([1100., height].into());
            h.run_steps(8);
            let button = h.query_by_label("Map").is_some();
            let showing = h.query_by_label("Full extent").is_some();
            assert!(button ^ showing, "{height}");
            if height == 750. {
                if button {
                    press(h, "Map");
                }
                h.run_steps(6);
                h.get_by_label("Full extent");
                picture(h, "repair-750");
                if button {
                    press(h, "Table");
                }
            }
        }
        press(h, "Map");
        press(h, "Tolerances");
        assert!(h.query_by_label("Table").is_none());
        press(h, "Tolerances");
        h.run_steps(5);
        assert_eq!(
            h.query_by_label("Table").is_some(),
            h.query_by_label("Full extent").is_some()
        );
    });
}

#[test]
fn difference_map_keeps_a_click_but_not_an_automatic_peak() {
    with_page("keep point", |h, m| {
        series(h, m);
        press(h, "Full extent");
        h.run_steps(8);
        h.get_by_label_contains("cell 0 · First 11");
        arrows(h, 1);
        ready(h);
        assert!(
            h.state()
                .validation
                .diff
                .map
                .as_ref()
                .unwrap()
                .pin
                .is_none()
        );
        assert!(h.query_by_label_contains("cell 0 · First 11").is_none());
        click(h, at(h, [15., 5.]));
        h.get_by_label_contains("cell 1 · First 12 · Second 12");
        arrows(h, 1);
        ready(h);
        h.get_by_label_contains("cell 1 · First 12 · Second 11.25");
        assert!(
            h.state()
                .validation
                .diff
                .map
                .as_ref()
                .unwrap()
                .pin
                .is_some()
        );
        press(h, "Full extent");
        h.get_by_label_contains("cell 1 · First 12 · Second 11.25");
    });
}

fn swatch(h: &mut Window, label: &str, offset: f32, expected: [u8; 3]) {
    let rect = h.get_by_label(label).rect();
    let x = rect.left() - offset;
    let image = h.render().unwrap();
    let rgb = image.get_pixel(x as u32, rect.center().y as u32).0;
    assert_eq!(&rgb[..3], expected, "{label} {rect:?} x={x}");
}

#[test]
fn difference_map_legend_signs() {
    with_page("map key", |h, m| {
        squares(&m.project, true, false);
        squares(&m.solver, true, true);
        compare_now(h);
        ready(h);
        swatch(h, "−2", 24., SHADES[1]);
        swatch(h, "+2", 10., SHADES[0]);
    });
}

#[test]
fn difference_map_ring() {
    with_page("marked", |h, m| {
        squares(&m.project, true, false);
        squares(&m.solver, true, true);
        compare_now(h);
        ready(h);
        let p = at(h, [5., 5.]);
        let image = h.render().unwrap();
        assert!((7..14).any(|j| {
            let [r, g, b, _] = image.get_pixel(p.x as u32 + j, p.y as u32).0;
            r > 155 && g < 50 && b > 90
        }));
    });
}

#[test]
fn difference_map_peak_time_only_at_peak() {
    with_page("peak only", |h, m| {
        squares(&m.project, true, false);
        squares(&m.solver, true, true);
        compare_now(h);
        ready(h);
        h.get_by_label("2024-01-01 01:00:00");
        click(h, at(h, [15., 5.]));
        assert!(h.query_by_label("2024-01-01 01:00:00").is_none());
    });
}

#[test]
fn difference_map_flood_legend_and_units() {
    with_page("wet colours", |h, m| {
        squares(&m.project, true, false);
        squares(&m.solver, true, true);
        compare_now(h);
        ready(h);
        press(h, "Flooded cells");
        ready(h);
        assert!(h.query_by_label("First only").is_none());
        assert!(h.query_by_label("Second only").is_none());
        click(h, at(h, [15., 5.]));
        assert!(h.query_by_label("±0.003 m").is_none());
        h.get_by_label_contains("Second 10.5 m · Wet in both");
    });
}

#[test]
fn difference_map_quick_steps_reuse_geometry() {
    with_page("same mesh", |h, m| {
        series(h, m);
        let original = h.state().validation.diff.geometry();
        h.state_mut().validation.diff.paused = true;
        arrows(h, 1);
        arrows(h, 1);
        h.state_mut().validation.diff.paused = false;
        ready(h);
        assert!(original.ptr_eq(&h.state().validation.diff.geometry()));
    });
}

const MAX_WATER: &str = "Results/Unsteady/Output/Output Blocks/Base Output/Summary Output/2D Flow Areas/A/Maximum Water Surface";

fn replace_result(h: &mut Window, m: &Made, unreadable_units: bool) {
    squares(&m.project, false, false);
    squares(&m.solver, false, true);
    compare_now(h);
    ready(h);
    let old = m.solver.metadata().unwrap();
    let mut f = squares::squares(false, true);
    f.set(MAX_WATER, [0, 0], 99.);
    if unreadable_units {
        f.say(
            "",
            "Units System",
            &[],
            hdf::Values::Text(hdf::texts(&["XX Customary"])),
        );
    }
    fs::write(&m.solver, f.bytes()).unwrap();
    fs::File::options()
        .write(true)
        .open(&m.solver)
        .unwrap()
        .set_modified(old.modified().unwrap())
        .unwrap();
    assert_eq!(old.len(), m.solver.metadata().unwrap().len());
}

fn check_files_now(h: &mut Window) {
    press(h, "Check files");
    wait(h, "check files", |a| a.validation.work.is_none());
}

#[test]
fn map_row_details_after_change() {
    with_page("details after change", |h, m| {
        replace_result(h, m, false);
        h.set_size([900., 560.].into());
        h.run_steps(6);
        check_files_now(h);
        h.get_by_label("Out of date");
        for (size, row) in [
            ([900., 560.], "Highest water surface"),
            (SIZE, "Highest velocity"),
        ] {
            h.set_size(size.into());
            h.run_steps(6);
            press(h, row);
            h.run_steps(5);
            assert!(h.query_by_label("Full extent").is_none());
            h.get_by_label("Close details");
            picture(
                h,
                if size == SIZE {
                    "details-wide"
                } else {
                    "details-small"
                },
            );
            press(h, "Close details");
        }
    });
}

#[test]
fn map_failed_recount_needs_a_check() {
    with_page("failed recount", |h, m| {
        replace_result(h, m, true);
        press(h, "Tolerances");
        press(h, "Count again");
        wait(h, "recount", |a| a.validation.work.is_none());
        h.get_by_label_contains("feet or in metres");
        press(h, "Tolerances");
        h.run_steps(8);
        assert!(h.query_by_label("Full extent").is_none());
        last_tests::minute(h);
        assert!(h.query_by_label("Full extent").is_none());
        let original = m.solver.metadata().unwrap().modified().unwrap();
        squares(&m.solver, false, true);
        fs::File::options()
            .write(true)
            .open(&m.solver)
            .unwrap()
            .set_modified(original)
            .unwrap();
        check_files_now(h);
        ready(h);
        h.get_by_label_contains("cell 0 · First 11 · Second 13");
    });
}

#[test]
fn map_toggle_during_file_check() {
    with_page("check with map", |h, m| {
        series(h, m);
        h.set_size([900., 560.].into());
        h.run_steps(6);
        press(h, "Map");
        let (tx, rx) = channel();
        let p = &mut h.state_mut().validation;
        p.work = Some(Job::Working(rx));
        p.checking = true;
        h.run_steps(4);
        h.get_by_label("Full extent");
        assert!(!h.get_by_label("Table").accesskit_node().is_disabled());
        press(h, "Table");
        h.get_by_label("What");
        tx.send(Ok(None)).unwrap();
    });
}

#[test]
fn map_date_check_keeps_hash_mismatch() {
    with_page("date after hash", |h, m| {
        replace_result(h, m, false);
        check_files_now(h);
        assert!(h.query_by_label("Full extent").is_none());
        last_tests::minute(h);
        assert!(h.query_by_label("Full extent").is_none());
        h.get_by_label("Out of date");
        compare_now(h);
        ready(h);
        h.get_by_label_contains("cell 0 · First 11 · Second 99");
    });
}

#[test]
fn map_largest_in_gap() {
    with_page("largest in gap", |h, m| {
        for (path, second) in [(&m.project, false), (&m.solver, true)] {
            let mut f = squares::crossing(second);
            if second {
                f.set(MAX_WATER, [0, 1], 20.);
            }
            fs::write(path, f.bytes()).unwrap();
        }
        compare_now(h);
        ready(h);
        h.get_by_label("The cell with the largest difference has no valid outline.");
        assert!(
            h.state()
                .validation
                .diff
                .map
                .as_ref()
                .unwrap()
                .pin
                .is_none()
        );
        picture(h, "largest-gap");
    });
}

#[test]
fn map_height_after_small_window() {
    with_page("map height", |h, m| {
        series(h, m);
        let panel = |h: &Window| {
            h.state()
                .validation
                .diff
                .map
                .as_ref()
                .unwrap()
                .drawn_at()
                .unwrap()
                .0
        };
        let before = panel(h);
        let edge = before.center_bottom();
        h.hover_at(edge);
        h.step();
        h.drag_at(edge);
        h.step();
        let end = edge + egui::vec2(0., 40.);
        h.hover_at(end);
        h.step();
        h.drop_at(end);
        h.run_steps(5);
        let chosen = panel(h).height();
        assert!(chosen > before.height() + 20.);
        h.set_size([900., 560.].into());
        h.run_steps(8);
        press(h, "Map");
        h.run_steps(6);
        h.get_by_label("Full extent");
        h.set_size(SIZE.into());
        h.run_steps(8);
        assert_eq!(panel(h).height(), chosen);
    });
}

#[test]
fn map_wrapped_warning_keeps_content() {
    with_page("wrapped warning", |h, m| {
        series(h, m);
        date(&m.prj.with_extension("p01"), 100);
        for size in [[1040., 650.], [1120., 636.]] {
            h.set_size(size.into());
            h.run_steps(5);
            compare_now(h);
            h.get_by_label_contains("The plan was edited");
            press(h, "Highest water surface");
            h.run_steps(8);
            if h.query_by_label("Map").is_some() {
                press(h, "Map");
                h.run_steps(8);
            }
            assert!(
                h.query_by_label("Full extent").is_some() || h.query_by_label("What").is_some(),
                "{size:?}"
            );
            picture(h, "map-warning");
        }
    });
}

#[test]
fn map_delta_uses_table_precision() {
    with_page("map precision", |h, m| {
        squares(&m.project, true, false);
        squares(&m.solver, true, true);
        compare_now(h);
        ready(h);
        click(h, at(h, [25., 5.]));
        h.get_by_label("cell 2 · First 13 · Second 13.001 · Δ 0.001 m");
    });
}

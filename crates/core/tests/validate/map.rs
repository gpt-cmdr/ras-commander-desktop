use super::*;
use ras_gui_core::validate::{Frame, MapReader, Moment, State};
use std::sync::Arc;

static GO: AtomicBool = AtomicBool::new(false);

fn reader(a: &File, b: &File, settings: Option<Settings>) -> (Written, Arc<Comparison>, MapReader) {
    let files = written(a, b);
    let c = Arc::new(
        compare(&files.0[0], &files.0[1], settings, &GO, &|_| {})
            .unwrap()
            .unwrap(),
    );
    (files, c.clone(), MapReader::new(c))
}

fn index(c: &Comparison, q: Quantity, k: Kind) -> usize {
    c.rows
        .iter()
        .position(|r| r.quantity == q && r.kind == k)
        .unwrap()
}

fn frame(map: &mut MapReader, i: usize, when: Option<Moment>) -> Frame {
    map.frame(i, when, &GO, &|_| {}).unwrap().unwrap()
}

#[test]
fn one_time_uses_both_clocks_and_refuses_a_time_only_one_file_has() {
    let [a, mut b] = thinned();
    b.put(
        &time(STAMPS),
        &[2],
        Values::Text(texts(&[TIMES[0], "02JAN2024 00:00:00:000"])),
    );
    let (_files, c, mut map) = reader(&a, &b, None);
    let times = map.times(&GO).unwrap().unwrap();
    assert_eq!(times.len(), 2);
    assert_eq!(times[1].to_string(), "2024-01-02 00:00:00");
    let i = index(&c, WaterSurface, Kind::CrossSections);
    let picture = frame(&mut map, i, Some(times[1]));
    assert_eq!(picture.samples[0].values, [Some(52.0); 2]);
    assert_eq!(picture.samples[0].state, State::Inside);
    for &extra in &c.times_left_out[0] {
        assert!(map.frame(i, Some(extra), &GO, &|_| {}).is_err());
    }
}

#[test]
fn every_place_adds_back_to_its_row() {
    use State::*;
    let mut a = mixed();
    let mut b = mixed();
    let mut flipped = mixed();
    add_sections(&mut flipped, &["900", "1000"]);
    for table in [
        time(&area("North", LEVEL)),
        high(&area("North", HIGHEST_LEVEL)),
    ] {
        for (cell, v) in [9.0, f64::NAN, 10.0].into_iter().enumerate() {
            a.set(&table, [0, cell], v);
        }
        b.set(&table, [0, 2], 10.0);
        b.set(&table, [0, 4], 9999.0);
    }
    for table in [
        time(&area("South", LEVEL)),
        high(&area("South", HIGHEST_LEVEL)),
    ] {
        a.set(&table, [0, 0], 20.0);
        b.set(&table, [0, 1], 20.0);
        a.set(&table, [0, 2], f64::INFINITY);
        b.set(&table, [0, 2], f64::NEG_INFINITY);
    }
    b.set(&high(&area("South", HIGHEST_SPEED)), [0, 1], -6.0);
    b.set(&time("Cross Sections/Velocity Channel"), [1, 1], f64::NAN);
    b.set(
        &high("Cross Sections/Maximum Channel Velocity"),
        [0, 1],
        -9.0,
    );
    b.set(&time("Storage Areas/Water Surface"), [1, 0], 29.0);
    b.set(&high("Storage Areas/Maximum Water Surface"), [0, 0], 29.0);
    for (left, right) in [(&a, &b), (&b, &a), (&b, &flipped)] {
        let (_files, c, mut map) = reader(left, right, None);
        let times = map.times(&GO).unwrap().unwrap();
        let mut checked = 0;
        for (i, r) in c
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.quantity <= Quantity::FloodedCells)
        {
            let over = matches!(r.quantity, WaterSurface | Velocity);
            let moments = if over {
                times.iter().copied().map(Some).collect()
            } else {
                vec![None]
            };
            let mut d = Differences::default();
            let mut flood = Flooded::default();
            let mut most = None;
            for when in moments {
                let picture = frame(&mut map, i, when);
                let expected = match r.kind {
                    Kind::Cells(_) => 3,
                    Kind::Faces(_) => 4,
                    _ => 2,
                };
                assert_eq!(picture.samples.len(), expected);
                assert_eq!(
                    Some(ras_gui_core::validate::Tolerance::Fixed(picture.tolerance)),
                    r.tolerance
                );
                assert_eq!(picture.wet_depth, r.wet_depth);
                assert_eq!(picture.reason, r.reason);
                for (j, s) in picture.samples.iter().enumerate() {
                    if matches!(r.kind, Kind::Cells(_) | Kind::Faces(_)) {
                        assert_eq!(s.place, Place::Number(j));
                    }
                    match s.state {
                        Inside => d.inside += 1,
                        Higher | Lower => d.outside += 1,
                        MissingFirst => d.missing[0] += 1,
                        MissingSecond => d.missing[1] += 1,
                        MissingBoth => d.missing_in_both += 1,
                        DryInBoth => d.dry_in_both += 1,
                        TooShallow => d.too_shallow += 1,
                        WetInOne => d.wet_in_one += 1,
                        WetInBoth => flood.in_both.number += 1,
                        OnlyFirst { within } | OnlySecond { within } => {
                            flood.in_one[usize::from(matches!(s.state, OnlySecond { .. }))]
                                .number += 1;
                            flood.within += u64::from(within);
                        }
                    }
                    if let Some(delta) = s.difference {
                        assert!(matches!(s.state, Inside | Higher | Lower));
                        if most
                            .as_ref()
                            .is_none_or(|(x, _, _, _): &(f64, _, _, _)| delta.abs() > x.abs())
                        {
                            most = Some((delta, s.place.clone(), s.values, when));
                        }
                    }
                }
            }
            match r.numbers.as_ref().unwrap() {
                Numbers::Differences(row) => {
                    assert_eq!(
                        (
                            d.inside,
                            d.outside,
                            d.missing,
                            d.missing_in_both,
                            d.dry_in_both,
                            d.too_shallow,
                            d.wet_in_one
                        ),
                        (
                            row.inside,
                            row.outside,
                            row.missing,
                            row.missing_in_both,
                            row.dry_in_both,
                            row.too_shallow,
                            row.wet_in_one
                        ),
                        "{r:?}"
                    );
                    assert_eq!(
                        most,
                        row.largest.as_ref().map(|l| (
                            l.difference,
                            l.place.clone(),
                            l.values.map(Some),
                            if over { l.times[0] } else { None }
                        ))
                    );
                }
                Numbers::Flooded(row) => {
                    assert_eq!(
                        (
                            flood.in_both.number,
                            flood.in_one.map(|a| a.number),
                            flood.within,
                            d.dry_in_both,
                            d.missing,
                            d.missing_in_both
                        ),
                        (
                            row.in_both.number,
                            row.in_one.map(|a| a.number),
                            row.within,
                            row.in_neither,
                            row.missing,
                            row.missing_in_both
                        )
                    );
                }
                _ => panic!(),
            }
            checked += 1;
        }
        assert_eq!(checked, 16);
    }
}

#[test]
fn rotated_and_metric_keep_their_positions_signs_and_units() {
    for (system, unit) in [("US Customary", "ft"), ("SI Units", "m")] {
        let mut a = mixed();
        a.say("", "Units System", &[], Values::Text(texts(&[system])));
        let path = |name: &str| mesh("North", name);
        let corners =
            (0..8).flat_map(|i| [100.0 - 10.0 * (i / 4) as f64, 20.0 + 10.0 * (i % 4) as f64]);
        a.put(
            &path("FacePoints Coordinate"),
            &[8, 2],
            Values::F64(corners.collect()),
        );
        a.put(
            &path("Cells Center Coordinate"),
            &[3, 2],
            Values::F64(vec![95., 25., 95., 35., 95., 45.]),
        );
        a.put(
            &path("Faces Perimeter Info"),
            &[4, 2],
            Values::I32(vec![0; 8]),
        );
        let line = |name: &str| format!("Geometry/Cross Sections/Polyline {name}");
        a.put(
            &line("Info"),
            &[2, 4],
            Values::I32(vec![0, 2, 0, 1, 2, 3, 1, 1]),
        );
        a.put(&line("Parts"), &[2, 2], Values::I32(vec![0, 2, 0, 3]));
        a.put(
            &line("Points"),
            &[5, 2],
            Values::F64(vec![0., 0., 1., 1., 1., 2., 1., 4., 9., 4.]),
        );
        let mut b = a.clone();
        for (q, series, k, values) in [
            (
                HighestWaterSurface,
                HIGHEST_LEVEL,
                cells("North"),
                [12.75, 11.25, 13.751],
            ),
            (
                HighestVelocity,
                HIGHEST_SPEED,
                faces("North"),
                [-2.0, 0.5, -1.626],
            ),
        ] {
            for (j, v) in values.into_iter().enumerate() {
                b.set(&high(&area("North", series)), [0, j], v);
            }
            let (_files, c, mut map) = reader(&a, &b, None);
            let i = index(&c, q, k);
            let pic = frame(&mut map, i, None);
            assert_eq!(pic.unit, c.rows[i].unit);
            assert_eq!(c.unit, unit);
            assert_eq!(
                pic.samples[..3].iter().map(|s| s.state).collect::<Vec<_>>(),
                [State::Higher, State::Lower, State::Inside]
            );
            let point = map.point(i, &GO).unwrap().unwrap();
            assert_eq!(
                point,
                if q == HighestVelocity {
                    [95., 30.]
                } else {
                    [95., 35.]
                }
            );
            let mut settings = Settings::of(unit);
            settings.water_surface = 5.;
            settings.velocity = 5.;
            let (_files, _, mut wider) = reader(&a, &b, Some(settings));
            for (old, new) in pic.samples.iter().zip(frame(&mut wider, i, None).samples) {
                assert_eq!(
                    (&old.place, old.values, old.difference),
                    (&new.place, new.values, new.difference)
                );
                assert_eq!(new.state, State::Inside);
            }
        }
        b.set(
            &high("Cross Sections/Maximum Channel Velocity"),
            [0, 1],
            -10.,
        );
        let (_files, c, mut map) = reader(&a, &b, None);
        let i = index(&c, HighestVelocity, Kind::CrossSections);
        assert_eq!(map.point(i, &GO).unwrap(), Some([4., 4.]));
        let s = &frame(&mut map, i, None).samples[1];
        assert_eq!(s.values, [Some(7.5), Some(-10.)]);
        assert_eq!(s.difference, Some(2.5));
        assert_eq!(s.state, State::Higher);
        let v = index(&c, VolumeError, Kind::WholeModel);
        assert!(map.point(v, &GO).unwrap_err().reason.contains("place"));
    }
}

#[test]
fn different_mesh_and_missing_series_refuse_only_their_own_rows() {
    let a = mixed();
    let mut b = mixed();
    b.set(&mesh("North", "FacePoints Coordinate"), [0, 0], 1.);
    b.remove(&time(&area("South", SPEED)));
    let (_files, c, mut map) = reader(&a, &b, None);
    for i in [
        index(&c, HighestWaterSurface, cells("North")),
        index(&c, Velocity, faces("South")),
    ] {
        let why = map.frame(i, None, &GO, &|_| {}).unwrap_err();
        assert_eq!(Some(why.reason), c.rows[i].reason);
    }
    let i = index(&c, HighestWaterSurface, cells("South"));
    assert_eq!(frame(&mut map, i, None).samples.len(), 3);
}

#[test]
fn zeros_missing_numbers_shallow_faces_and_shoreline_rounding() {
    let [mut a, mut b] = exact("US Customary", 0.0);
    let xs = high("Cross Sections/Maximum Channel Velocity");
    a.set(&xs, [0, 0], -0.0);
    b.set(&xs, [0, 1], f64::INFINITY);
    let (_files, c, mut map) = reader(&a, &b, None);
    let pic = frame(
        &mut map,
        index(&c, HighestVelocity, Kind::CrossSections),
        None,
    );
    assert_eq!(pic.samples[0].state, State::Inside);
    assert_eq!(pic.samples[1].values, [Some(0.), None]);
    assert_eq!(pic.samples[1].state, State::MissingSecond);
    let mut a = pure([0.; 3]);
    let mut b = a.clone();
    let path = high(&area("Area", HIGHEST_LEVEL));
    for (j, (x, y)) in [(10.101, 10.099), (10.0, 10.2), (10.0, 10.0)]
        .into_iter()
        .enumerate()
    {
        a.set(&path, [0, j], x);
        b.set(&path, [0, j], y);
    }
    let (_files, c, mut map) = reader(&a, &b, None);
    let f = frame(
        &mut map,
        index(&c, Quantity::FloodedCells, cells("Area")),
        None,
    );
    assert_eq!(f.unit, "ft");
    assert_eq!(f.samples[0].state, State::OnlyFirst { within: true });
    assert_eq!(f.samples[1].state, State::OnlySecond { within: false });
    assert_eq!(f.samples[2].state, State::DryInBoth);
    let v = frame(&mut map, index(&c, HighestVelocity, faces("Area")), None);
    assert_eq!(v.samples[0].state, State::WetInOne);
    assert_eq!(v.samples[1].state, State::Inside);
    assert_eq!(v.samples[3].state, State::TooShallow);
}

#[test]
fn stop_progress_and_changed_files_even_with_the_mesh_in_hand() {
    let (files, c, mut map) = reader(&mixed(), &mixed(), None);
    let i = index(&c, HighestVelocity, faces("South"));
    let stop = AtomicBool::new(false);
    let updates = RefCell::new(vec![]);
    let progress = |p| updates.borrow_mut().push(p);
    map.frame(i, None, &stop, &progress).unwrap().unwrap();
    let ps = updates.take();
    assert!(ps.is_sorted() && ps[0] == 0. && ps.last() == Some(&1.) && ps.len() > 2);
    let stopped = map.frame(i, None, &stop, &|p| {
        if p > 0. && p < 1. {
            stop.store(true, Ordering::Relaxed)
        }
    });
    assert!(stopped.unwrap().is_none());
    assert!(map.times(&stop).unwrap().is_none());
    assert!(map.point(i, &stop).unwrap().is_none());
    let change = |p: f64| {
        if p == 1. {
            std::fs::write(&files.0[1], b"changed").unwrap()
        }
    };
    let why = map.frame(i, None, &GO, &change).unwrap_err();
    assert!(why.reason.contains("Out of date"));
    assert!(
        map.frame(i, None, &GO, &progress)
            .unwrap_err()
            .reason
            .contains("Out of date")
    );
    assert!(map.times(&GO).unwrap_err().reason.contains("Out of date"));
    assert!(
        map.point(i, &GO)
            .unwrap_err()
            .reason
            .contains("Out of date")
    );
}

#[test]
fn one_time_uses_its_own_wetness_and_does_not_fill_an_unwritten_chunk() {
    let a = pure([0., 0.5, 0.0]);
    let mut b = a.clone();
    b.cut(&time(&area("Area", LEVEL)), &[1, 1], &[2]);
    b.set(&time(&area("Area", LEVEL)), [0, 0], 10.25);
    let (_files, c, mut map) = reader(&a, &b, None);
    let times = map.times(&GO).unwrap().unwrap();
    let i = index(&c, Quantity::FloodedCells, cells("Area"));
    let pic = frame(&mut map, i, Some(times[0]));
    assert_eq!(pic.samples[0].state, State::OnlySecond { within: false });
    assert_eq!(pic.samples[2].state, State::MissingSecond);
    assert_eq!(frame(&mut map, i, None).samples[0].state, State::WetInBoth);
    let v = index(&c, Velocity, faces("Area"));
    assert_eq!(
        frame(&mut map, v, Some(times[0])).samples[0].state,
        State::WetInOne
    );
    assert_eq!(
        frame(&mut map, v, Some(times[1])).samples[0].state,
        State::Inside
    );
}

#[test]
fn a_bend_belongs_to_the_face_and_a_missing_centre_has_no_position() {
    let mut a = pure([1.; 3]);
    a.put(
        &mesh("Area", "Faces Perimeter Info"),
        &[4, 2],
        Values::I32(vec![0, 1, 1, 0, 1, 0, 1, 0]),
    );
    a.put(
        &mesh("Area", "Faces Perimeter Values"),
        &[1, 2],
        Values::F64(vec![-2., 5.]),
    );
    let mut b = a.clone();
    b.set(&high(&area("Area", HIGHEST_SPEED)), [0, 0], 9.);
    b.set(&high(&area("Area", HIGHEST_LEVEL)), [0, 0], 15.);
    let (_files, c, map) = reader(&a, &b, None);
    let v = index(&c, HighestVelocity, faces("Area"));
    assert_eq!(map.point(v, &GO).unwrap(), Some([-2., 5.]));
    let i = index(&c, HighestWaterSurface, cells("Area"));
    assert!(map.point(i, &GO).is_err());
}

#[test]
fn flooded_at_a_time_uses_the_common_part_of_an_early_run() {
    let mut short = empty(
        "US Customary",
        &TIMES[..2],
        "01Jan2024 22:00:00",
        "02Jan2024 01:00:00",
    );
    add_area(&mut short, "Area", 10., [1.; 3], [100., 200., 300.]);
    let whole = pure([1.; 3]);
    let (_files, c, mut map) = reader(&whole, &short, None);
    assert!(c.windows[1].unwrap().ended_early);
    let i = index(&c, Quantity::FloodedCells, cells("Area"));
    assert!(map.frame(i, None, &GO, &|_| {}).is_err());
    let times = map.times(&GO).unwrap().unwrap();
    assert_eq!(times.len(), 2);
    for time in times {
        let f = frame(&mut map, i, Some(time));
        assert!(f.samples.iter().all(|s| s.state == State::WetInBoth));
        assert_eq!(f.reason, None);
        assert_eq!(f.wet_depth, Some(c.settings.wet_depth));
    }
}

#[test]
fn flooded_at_a_time_only_explains_the_series_for_its_own_area() {
    let a = mixed();
    let mut b = a.clone();
    for j in 0..3 {
        b.set(&high(&area("South", HIGHEST_LEVEL)), [0, j], f64::NAN);
    }
    b.remove(&time(&area("North", LEVEL)));
    let (_files, c, mut map) = reader(&a, &b, None);
    let at = Some(map.times(&GO).unwrap().unwrap()[0]);
    let south = index(&c, Quantity::FloodedCells, cells("South"));
    assert!(c.rows[south].reason.is_some());
    let pic = frame(&mut map, south, at);
    assert_eq!(pic.reason, None);
    assert!(pic.samples.iter().all(|s| s.state == State::WetInBoth));
    let north = index(&c, Quantity::FloodedCells, cells("North"));
    let e = map.frame(north, at, &GO, &|_| {}).unwrap_err();
    assert_eq!(
        Some(e.reason),
        row(&c, WaterSurface, &cells("North")).reason
    );
    let mut absent = (*c).clone();
    absent
        .rows
        .retain(|r| r.quantity != WaterSurface || r.kind != cells("South"));
    let i = index(&absent, Quantity::FloodedCells, cells("South"));
    let e = MapReader::new(Arc::new(absent))
        .frame(i, at, &GO, &|_| {})
        .unwrap_err();
    assert!(e.reason.contains("South") && e.reason.contains("Water surface over time"));
}

#[test]
fn map_keeps_the_last_digit_of_single_precision_levels_and_velocities() {
    let mut a = mixed();
    let mut b = mixed();
    for (path, base, edge) in [
        (high(&area("North", HIGHEST_LEVEL)), 100., 100.01_f32),
        (high(&area("North", HIGHEST_SPEED)), 0., 0.1_f32),
        (high("Cross Sections/Maximum Channel Velocity"), 0., 0.1_f32),
    ] {
        for (j, v) in [edge, edge.next_up()].into_iter().enumerate() {
            a.set(&path, [0, j], base);
            b.set(&path, [0, j], v.into());
        }
    }
    let (_files, c, mut map) = reader(&a, &b, None);
    for (q, k) in [
        (HighestWaterSurface, cells("North")),
        (HighestVelocity, faces("North")),
        (HighestVelocity, Kind::CrossSections),
    ] {
        let i = index(&c, q, k);
        let pic = frame(&mut map, i, None);
        assert_eq!(differences(&c.rows[i]).outside, 1);
        assert!(pic.samples[0].difference.unwrap() > pic.tolerance);
        assert_eq!(pic.samples[0].state, State::Inside, "{q}");
        assert_eq!(pic.samples[1].state, State::Higher);
    }
}

#[test]
fn the_time_must_fit_the_row() {
    let (_files, c, mut map) = reader(&mixed(), &mixed(), None);
    let at = Some(map.times(&GO).unwrap().unwrap()[0]);
    for (q, t) in [(HighestWaterSurface, at), (WaterSurface, None)] {
        let i = index(&c, q, cells("North"));
        assert!(map.frame(i, t, &GO, &|_| {}).is_err());
    }
}

#[cfg(windows)]
#[test]
fn an_exclusive_lock_keeps_the_read_error_and_releasing_it_restores_the_map() {
    use std::os::windows::fs::OpenOptionsExt;
    let (files, c, mut map) = reader(&mixed(), &mixed(), None);
    let i = index(&c, HighestWaterSurface, cells("South"));
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&files.0[1])
        .unwrap();
    let expected = std::fs::File::open(&files.0[1]).unwrap_err();
    let e = map.frame(i, None, &GO, &|_| {}).unwrap_err();
    assert!(e.reason.contains("can't be read"), "{e:?}");
    assert_eq!(e.detail, Some(expected.to_string()));
    drop(held);
    assert_eq!(frame(&mut map, i, None).samples.len(), 3);
}

#[test]
fn identical_rows_have_no_place_to_jump_to() {
    let a = mixed();
    let (_files, c, map) = reader(&a, &a, None);
    let i = index(&c, HighestVelocity, faces("South"));
    assert_eq!(c.rows[i].word, Some(Word::Identical));
    assert!(map.point(i, &GO).is_err());
}

fn pond_point(
    rings: &[&[[f64; 2]]],
    which: usize,
) -> Result<Option<[f64; 2]>, ras_gui_core::validate::Refused> {
    let mut a = mixed();
    let mut info = Vec::new();
    let mut parts = Vec::new();
    let mut xy = Vec::new();
    let neighbour = [[2., 2.], [6., 2.], [6., 8.], [2., 8.]];
    for polygon in [rings, &[&neighbour[..]][..]] {
        let start = xy.len() / 2;
        let part = parts.len() / 2;
        for ring in polygon {
            parts.extend([(xy.len() / 2 - start) as i32, ring.len() as i32]);
            xy.extend(ring.iter().flatten().copied());
        }
        info.extend([
            start as i32,
            (xy.len() / 2 - start) as i32,
            part as i32,
            polygon.len() as i32,
        ]);
    }
    let path = |part: &str| format!("Geometry/Storage Areas/Polygon {part}");
    a.put(&path("Info"), &[2, 4], Values::I32(info));
    a.put(&path("Parts"), &[parts.len() / 2, 2], Values::I32(parts));
    a.put(&path("Points"), &[xy.len() / 2, 2], Values::F64(xy));
    let mut b = a.clone();
    b.set(
        &high("Storage Areas/Maximum Water Surface"),
        [0, which],
        45.,
    );
    let (_files, c, map) = reader(&a, &b, None);
    map.point(index(&c, HighestWaterSurface, Kind::StorageAreas), &GO)
}

#[test]
fn the_jump_lands_strictly_inside_the_right_storage_area() {
    let u = [
        [0., 0.],
        [8., 0.],
        [8., 8.],
        [6., 8.],
        [6., 2.],
        [2., 2.],
        [2., 8.],
        [0., 8.],
        [0., 0.],
    ];
    let [x, y] = pond_point(&[&u], 0).unwrap().unwrap();
    assert!(
        0. < x && x < 8. && 0. < y && y < 8. && (y < 2. || !(2. ..=6.).contains(&x)),
        "{x} {y}"
    );
    assert_eq!(pond_point(&[&u], 1).unwrap(), Some([4., 5.]));
    let triangle = [[0., 0.], [6., 0.], [0., 3.]];
    assert_eq!(pond_point(&[&triangle], 0).unwrap(), Some([2., 1.]));
}

#[test]
fn a_storage_area_with_a_hole_never_chooses_the_hole() {
    let outer = [[0., 0.], [8., 0.], [8., 8.], [0., 8.]];
    let hole = [[2., 2.], [6., 2.], [6., 6.], [2., 6.]];
    let [x, y] = pond_point(&[&outer, &hole], 0).unwrap().unwrap();
    assert!(
        0. < x
            && x < 8.
            && 0. < y
            && y < 8.
            && (!(2. ..=6.).contains(&x) || !(2. ..=6.).contains(&y))
    );
}

#[test]
fn a_figure_eight_lands_inside_a_lobe_even_when_the_middle_is_the_crossing() {
    let eight = [[0., 0.], [4., 4.], [0., 4.], [4., 0.]];
    let [x, y] = pond_point(&[&eight], 0).unwrap().unwrap();
    assert!(
        0. < y && y < 4. && (x - 2.).abs() < (y - 2.).abs(),
        "{x} {y}"
    );
}

#[test]
fn repeated_corners_do_not_move_the_jump() {
    let ring = [[0., 0.], [6., 0.], [6., 0.], [0., 3.], [0., 0.]];
    assert_eq!(pond_point(&[&ring], 0).unwrap(), Some([2., 1.]));
}

#[test]
fn flat_storage_outlines_have_no_area() {
    for ring in [
        [[0., 0.], [2., 0.], [4., 0.], [0., 0.]],
        [[0., 0.], [2., 2.], [4., 4.], [0., 0.]],
    ] {
        let reason = pond_point(&[&ring], 0).unwrap_err().reason;
        assert!(
            reason.contains("no area") && !reason.contains("damaged"),
            "{reason}"
        );
    }
}

#[test]
fn nonfinite_storage_outlines_are_damaged() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let ring = [[0., 0.], [2., 0.], [2., bad], [0., 2.]];
        assert!(
            pond_point(&[&ring], 0)
                .unwrap_err()
                .reason
                .contains("damaged")
        );
    }
}

#[path = "../data/squares.rs"]
mod squares;

#[test]
fn outlines_follow_the_frames_even_when_sections_have_another_order() {
    let mut a = squares::squares(false, false);
    let mut b = squares::squares(false, true);
    for f in [&mut a, &mut b] {
        f.put(
            "Geometry/Cross Sections/Attributes",
            &[2],
            Values::Columns(vec![
                ("River", texts(&["White"; 2])),
                ("Reach", texts(&["Upper"; 2])),
                ("RS", texts(&["900", "1000"])),
            ]),
        );
        f.put(
            &high("Cross Sections/Maximum Water Surface"),
            &[2, 2],
            Values::F64(vec![12., 14., 0., 0.]),
        );
        f.put(
            "Geometry/Cross Sections/Polyline Info",
            &[2, 4],
            Values::I32(vec![0, 2, 0, 1, 2, 2, 1, 1]),
        );
        f.put(
            "Geometry/Cross Sections/Polyline Parts",
            &[2, 2],
            Values::I32(vec![0, 2, 0, 2]),
        );
        f.put(
            "Geometry/Cross Sections/Polyline Points",
            &[4, 2],
            Values::F64(vec![1., 1., 1., 4., 2., 1., 2., 4.]),
        );
    }
    let (_files, c, mut map) = reader(&a, &b, None);
    for (kind, q, expected) in [
        (Kind::CrossSections, HighestWaterSurface, vec![2., 1.]),
        (cells("A"), HighestWaterSurface, vec![100.; 3]),
        (faces("A"), HighestVelocity, vec![100.; 4]),
    ] {
        let i = index(&c, q, kind);
        let frame = frame(&mut map, i, None);
        let outlines = map.outlines(i, &frame, &GO).unwrap().unwrap();
        assert_eq!(outlines.len(), frame.samples.len());
        let xs = outlines
            .iter()
            .take(expected.len())
            .map(|parts| parts.flatten().map(|p| p[0]).reduce(f64::max).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(xs, expected);
    }
}

#[test]
fn difference_map_only_the_invalid_ring_is_absent() {
    let (_files, c, mut map) = reader(&squares::crossing(false), &squares::crossing(true), None);
    let i = index(&c, HighestWaterSurface, cells("A"));
    let mut f = frame(&mut map, i, None);
    let shapes = map.outlines(i, &f, &GO).unwrap().unwrap();
    assert_eq!(
        shapes.iter().map(|p| p.count()).collect::<Vec<_>>(),
        [1, 0, 1]
    );
    f.samples.swap(1, 2);
    assert!(map.outlines(i, &f, &GO).is_err());
}

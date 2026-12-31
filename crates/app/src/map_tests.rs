//! The map and its layers in the real window, without a screen.

use super::tests::*;
use super::*;
use crate::legend::Legend;
use crate::tree::Files;
use egui_kittest::{Harness, kittest::Queryable};
use ras_gui_core::layers::Layers;
use ras_gui_core::mapper::{self, Mapper};
use rustgis_engine::data::raster::{self, ColorHint, Crs, GeoTransform, geotiff};
use std::time::Instant;

/// A folder of this test's own.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ras-gui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A square GeoTIFF near Muncie whose values are whole numbers from 0 to 9.
fn geotiff(path: &Path, cells: u32) {
    let transform = GeoTransform {
        origin_x: 405900.0,
        origin_y: 1800200.0,
        pixel_width: 300.0 / f64::from(cells),
        pixel_height: -300.0 / f64::from(cells),
    };
    let values = (0..cells * cells).map(|i| ((i / cells) * 10 / cells) as f32);
    let r = raster::Raster::new(
        "r",
        cells,
        cells,
        vec![values.collect()],
        transform,
        Crs::Epsg(2965),
        Some(-9999.0),
        ColorHint::Gray,
        "Float32",
    );
    std::fs::write(path, geotiff::write(&r.unwrap(), 0).unwrap()).unwrap();
}

/// A project's folder with a terrain, a land cover and RAS Mapper's list of them.
fn mapped(name: &str) -> PathBuf {
    let dir = folder(name);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    for (file, cells) in [("ground", 40), ("cover", 20)] {
        let hdf = format!("{file}.hdf");
        std::fs::copy(data.join(&hdf), dir.join(&hdf)).unwrap();
        geotiff(&dir.join(format!("{file}.tif")), cells);
    }
    std::fs::write(dir.join("a.prj"), "EPSG:2965").unwrap();
    std::fs::write(
        dir.join("a.rasmap"),
        r#"<RASMapper><RASProjectionFilename Filename=".\a.prj" />
          <Features /><Geometries Checked="True" Expanded="True">
            <Layer Name="Gone" Type="RASGeometry" Filename=".\a.g09.hdf" /></Geometries>
          <Results Checked="True" Expanded="True">
            <Layer Name="Before" Type="RASResults" Filename=".\a.p01.hdf">
              <Layer Name="depth" Type="RASResultsMap" Checked="True"><MapParameters MapType="depth" />
                <SurfaceFill Colors="-16711681,-16777077" Values="0,8" /></Layer></Layer></Results>
          <MapLayers Expanded="True">
            <Layer Name="Tiles" Type="WMSLayer" Filename=".\tiles.xml" />
            <Layer Name="Land cover" Type="LandCoverLayer" Filename=".\cover.hdf" /></MapLayers>
          <Terrains Checked="True" Expanded="True">
            <Layer Name="Ground" Type="TerrainLayer" Filename=".\ground.hdf" /></Terrains></RASMapper>"#,
    )
    .unwrap();
    dir
}

/// A plan's results: a cross section, and a mesh with its highest depths.
fn results(depths: [f64; 3]) -> Layers {
    let line = [[405950.0, 1799950.0], [406150.0, 1800150.0]];
    let mut cells = layers::Shapes::default();
    for x in [405950.0, 406000.0, 406050.0] {
        let (y, side) = (1800000.0, 50.0);
        cells.push([[[x, y], [x + side, y], [x + side, y + side], [x, y + side]]]);
    }
    let column = |plus: f64| layers::Column::Number(depths.map(|d| Some(d + plus)).into());
    let mesh = layers::Layer {
        name: "Cell Faces".into(),
        kind: layers::LayerKind::Cells,
        columns: vec![
            ("max_depth".into(), column(0.0)),
            ("max_wse".into(), column(900.0)),
        ],
        shapes: cells,
    };
    Layers {
        layers: vec![line_layer("Cross Sections", &line), mesh],
        results: true,
        sources: vec!["ground.hdf".into()],
        ..Layers::default()
    }
}

/// Puts a plan's results on the map with the rest of the project's layers.
fn show(map: &mut Map, dir: &Path, file: &str, depths: [f64; 3]) {
    let file = dir.join(file);
    let mapper = mapper::read(&dir.join("a.prj"));
    let made = map::make(&file, Some(results(depths)), mapper, wish("", "ft")).unwrap();
    map.show(file, made).unwrap();
}

/// The same without a window, which would put the layers on the map after a few frames.
fn show_now(map: &mut Map, dir: &Path, file: &str, depths: [f64; 3]) {
    show(map, dir, file, depths);
    map.land();
}

/// Waits until every layer that is turned on was read.
fn read_all(map: &mut Map) {
    let ctx = egui::Context::default();
    let start = Instant::now();
    map.logic(&ctx, None);
    while map.busy() {
        assert!(start.elapsed() < Duration::from_secs(60), "timed out");
        std::thread::sleep(Duration::from_millis(5));
        map.logic(&ctx, None);
    }
    for row in &map.rows {
        assert!(row.dead || row.problem.is_none(), "{:?}", row.problem);
    }
}

fn turn(map: &mut Map, name: &str, on: bool) {
    map.turn(map.row(name), on);
}

/// The layers that show, the one on top first.
fn showing(map: &Map) -> Vec<&str> {
    let rows = map.rows.iter().zip(tree::showing(&map.rows));
    let rows = rows.filter(|(r, on)| *on && r.draws());
    rows.map(|(r, _)| r.name.as_str()).collect()
}

#[test]
fn what_nobody_waits_for_is_not_made_ready_for_the_map() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/data");
    let file = data.join("mesh-2d-no-xs.hdf");
    let asked = std::cell::Cell::new(0);
    let most = std::cell::Cell::new(usize::MAX);
    let read = || {
        asked.set(0);
        let wanted = || (asked.set(asked.get() + 1), asked.get() <= most.get()).1;
        map::read(&file, None, wish("", "ft"), &wanted).err()
    };
    assert_eq!(read(), None);
    let all = asked.get();
    asked.set(0);
    let read_only = || (asked.set(asked.get() + 1), true).1;
    layers::read_while(&file, &read_only).unwrap();
    assert!(asked.get() > 1, "the file was read without asking");
    assert_eq!(all, asked.get() + 1, "its layers are made without asking");
    for n in [0, 1, all - 1] {
        most.set(n);
        assert_eq!(read().as_deref(), Some(layers::GIVEN_UP));
        assert_eq!(asked.get(), n + 1);
    }
}

#[test]
fn layers_are_read_once_turned_on_and_away_from_the_windows_thread() {
    let _window = one_window();
    let dir = mapped("rasters");
    let mut map = Map::default();
    map.streets = false;
    show_now(&mut map, &dir, "a.p01.hdf", [1.0, 2.0, 3.0]);
    // The terrain is wanted, and it is another thread that reads it.
    map.logic(&egui::Context::default(), None);
    assert_eq!(map.reading(), Some("Ground"));
    assert!(!showing(&map).contains(&"Ground"));
    // One that is turned off again before it is read does not show.
    turn(&mut map, "Land cover", true);
    turn(&mut map, "Land cover", false);
    read_all(&mut map);
    let model = ["Cross Sections", "Cell Faces", "Depth (Max)"];
    assert_eq!(showing(&map)[..3], model, "cells show over the depths");
    assert_eq!(showing(&map)[3..], ["Ground"]);
    assert!(
        map.rows[map.row("Land cover")].what.is_some(),
        "it was read"
    );
    turn(&mut map, "Land cover", true);
    read_all(&mut map);
    assert_eq!(showing(&map)[3..], ["Land cover", "Ground"]);
    let cover = &map.rows[map.row("Land cover")];
    assert!(matches!(&cover.legend, Some(Legend::Classes(c)) if c.len() == 10));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_list_is_ras_mappers_and_says_what_cannot_be_shown() {
    let dir = mapped("list");
    let files = Files {
        results: vec![
            ("Before".into(), dir.join("a.p01.hdf")),
            ("After".into(), dir.join("a.p02.hdf")),
        ],
        ..Files::default()
    };
    let list = |mapper, shown: &str| {
        let shown = dir.join(shown);
        let (rows, main) = tree::list(mapper, &files, Some((&shown, true)));
        assert_eq!(rows[main.unwrap()].path, Some(shown));
        let line = |r: &tree::Row| format!("{}{}", "  ".repeat(r.level), r.name);
        let on = rows.iter().filter(|r| r.on).map(|r| r.name.clone());
        let on: Vec<_> = on.collect();
        let dead = rows.iter().filter(|r| r.dead);
        let dead: Vec<_> = dead.map(|r| r.problem.clone().unwrap()).collect();
        let lines: Vec<_> = rows.iter().map(line).collect();
        (lines, on, dead)
    };
    let (lines, on, dead) = list(mapper::read(&dir.join("a.prj")), "a.p02.hdf");
    let expected = [
        "Features",
        "Geometries",
        "  Gone",
        "Results",
        "  Before",
        "  After",
        "Map Layers",
        "  Tiles",
        "  Land cover",
        "Terrains",
        "  Ground",
    ];
    assert_eq!(lines, expected);
    // Of the results, the plan that is selected and not the one RAS Mapper had ticked.
    assert_eq!(on, ["Geometries", "Results", "After", "Terrains"]);
    assert_eq!(dead.len(), 3, "{dead:?}");
    assert_eq!(dead[0], "a.g09.hdf is missing");
    assert_eq!(dead[1], "a.p01.hdf is missing");
    assert!(dead[2].contains("does not draw"), "{dead:?}");
    // A project RAS Mapper has not been opened for has its plans.
    let (lines, ..) = list(Mapper::default(), "a.p02.hdf");
    assert_eq!(lines[2..5], ["Results", "  Before", "  After"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_box_turns_everything_below_it_off_and_everything_above_it_on() {
    let dir = mapped("boxes");
    let mut map = Map::default();
    map.streets = false;
    show_now(&mut map, &dir, "a.p01.hdf", [1.0, 2.0, 3.0]);
    turn(&mut map, "Results", false);
    assert!(showing(&map).is_empty());
    assert!(map.explained().is_none(), "a legend of nothing");
    turn(&mut map, "WSE (Max)", true);
    let all = ["Cross Sections", "Cell Faces", "Depth (Max)", "WSE (Max)"];
    assert_eq!(showing(&map), all);
    let top = map.explained().unwrap();
    assert_eq!(map.rows[top].name, "Depth (Max)", "the legend's layer");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Puts results from RAS Mapper's list on the map, as if they had been read from their file.
fn add_results(map: &mut Map, name: &str, depths: [f64; 3]) {
    add_results_at(map, map.row(name), depths);
}

fn add_results_at(map: &mut Map, i: usize, depths: [f64; 3]) {
    let place = map::Place {
        crs: "EPSG:2965".into(),
        unit: "ft".into(),
        placed: true,
    };
    let read = shapes::rows(results(depths), &[], &map.rows[i], &place).unwrap();
    let row = &mut map.rows[i];
    (row.dead, row.problem) = (false, None);
    let key = row.key.clone();
    map.turn(i, true);
    map.add(&key, Ok(read));
}

#[test]
fn a_picture_holds_the_results_that_were_asked_for_and_no_others() {
    let dir = mapped("picture");
    let mut map = Map::default();
    map.streets = false;
    show_now(&mut map, &dir, "a.p02.hdf", [1.0, 2.0, 3.0]);
    read_all(&mut map);
    let alone = map.picture().unwrap();
    let layers = ["Cross Sections", "Cell Faces", "Depth (Max)"];
    assert_eq!(alone.layers, layers);
    assert_eq!(alone.around, ["Terrains: Ground"]);
    assert!(alone.left_out.is_empty());
    assert_eq!(alone.depths.as_ref().unwrap().0, "Depth (Max)");
    let alone = alone.draw().unwrap();

    // Another plan's depths have the same name, and would lie in the same place.
    add_results(&mut map, "Before", [8.0; 3]);
    let shown: Vec<String> = showing(&map).into_iter().map(Into::into).collect();
    assert_eq!(shown.iter().filter(|n| *n == "Depth (Max)").count(), 2);
    let picture = map.picture().unwrap();
    assert_eq!(picture.layers, layers);
    let before = ("Results: Before".to_owned(), dir.join("a.p01.hdf"));
    assert_eq!(picture.left_out, [before]);
    assert!(picture.draw().unwrap() == alone, "the other results show");
    assert_eq!(showing(&map), shown, "the window changed");

    // Without its own depths, there are none to explain.
    let own = map.row("a.p02.hdf");
    let depth = own
        + map.rows[own..]
            .iter()
            .position(|r| r.map == Some(0))
            .unwrap();
    map.turn(depth, false);
    let picture = map.picture().unwrap();
    assert_eq!(picture.layers, layers[..2]);
    assert!(picture.depths.is_none());
    assert!(picture.draw().unwrap() != alone);

    // The street map under it all does not pass for it either.
    map.set_streets(true).unwrap();
    assert!(map.picture().unwrap().draw().is_ok());
    for name in &layers[..2] {
        let row = map.rows[own..].iter().position(|r| r.name == *name);
        map.see_through(own + row.unwrap(), 100);
    }
    let picture = map.picture().unwrap();
    assert!(picture.layers.is_empty());
    assert!(picture.draw().unwrap_err().contains("can be seen"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Changes RAS Mapper's list.
fn relist(dir: &Path, from: &str, to: &str) {
    let list = dir.join("a.rasmap");
    let text = std::fs::read_to_string(&list).unwrap();
    assert!(text.contains(from));
    std::fs::write(list, text.replacen(from, to, 1)).unwrap();
}

#[test]
fn other_results_stay_out_of_a_picture_wherever_they_are_listed() {
    let dir = mapped("anywhere");
    relist(
        &dir,
        "<Features />",
        r#"<Features Checked="True"><Layer Name="Before" Type="RASResults" Filename=".\b.p01.hdf" />
           </Features>"#,
    );
    let mut map = Map::default();
    map.streets = false;
    show_now(&mut map, &dir, "a.p02.hdf", [1.0, 2.0, 3.0]);
    read_all(&mut map);
    let alone = map.picture().unwrap().draw().unwrap();
    // Two that have the same name.
    let both = map
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.name == "Before");
    let both: Vec<usize> = both.map(|(i, _)| i).collect();
    assert_eq!(both.len(), 2);
    for i in both.into_iter().rev() {
        add_results_at(&mut map, i, [8.0; 3]);
    }
    let left_out = [
        ("Features: Before", "b.p01.hdf"),
        ("Results: Before", "a.p01.hdf"),
    ];
    let left_out = left_out.map(|(name, file)| (name.to_owned(), dir.join(file)));
    let picture = map.picture().unwrap();
    assert_eq!(picture.left_out, left_out);
    assert_eq!(picture.around, ["Terrains: Ground"]);
    assert!(picture.draw().unwrap() == alone, "the other results show");
    // The window's boxes count, not whether anything can be seen of them there.
    for i in 0..map.rows.len() {
        if map.rows[i].draws() && map.rows[i].key.contains("p01") {
            map.see_through(i, 100);
        }
    }
    assert_eq!(map.picture().unwrap().left_out, left_out);
    turn(&mut map, "Results", false);
    turn(&mut map, "Results", true);
    let i = map
        .rows
        .iter()
        .position(|r| r.key.contains("a.p01"))
        .unwrap();
    map.turn(i, false);
    assert_eq!(map.picture().unwrap().left_out, left_out[..1]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn what_shows_stays_when_the_same_file_is_read_again() {
    let dir = mapped("again");
    let mut map = Map::default();
    map.streets = false;
    show_now(&mut map, &dir, "a.p02.hdf", [1.0, 2.0, 3.0]);
    add_results(&mut map, "Before", [8.0; 3]);
    let own = map.row("a.p02.hdf");
    let of = |map: &Map, i: usize| {
        let below = i + 1..tree::end(&map.rows, i);
        let rows = map.rows[below].iter();
        let rows = rows.map(|r| (r.name.clone(), (r.on, r.open), r.transparency));
        rows.collect::<Vec<_>>()
    };
    let before = of(&map, own);
    // The other results' depths are switched off, and their cells made see-through.
    let other = map.row("Before");
    for i in other + 1..tree::end(&map.rows, other) {
        match map.rows[i].map {
            Some(_) => map.turn(i, false),
            None => map.see_through(i, 70),
        }
    }
    assert_eq!(of(&map, own), before);
    let there = map.picture().unwrap().layers;
    show_now(&mut map, &dir, "a.p02.hdf", [1.0, 2.0, 3.0]);
    assert_eq!(of(&map, map.row("a.p02.hdf")), before);
    assert_eq!(map.picture().unwrap().layers, there);
    // Also when the other ones are still being read, and their layers not in the list, while the
    // user changes the ones that are.
    let depth = |map: &Map, name: &str| {
        let i = map.row(name);
        let mut below = i + 1..tree::end(&map.rows, i);
        below.find(|&k| map.rows[k].map == Some(0)).unwrap()
    };
    let other = [8.0; 3];
    add_results(&mut map, "Before", other);
    let i = depth(&map, "Before");
    map.turn(i, true);
    show_now(&mut map, &dir, "a.p02.hdf", [1.0, 2.0, 3.0]);
    let i = depth(&map, "a.p02.hdf");
    map.turn(i, false);
    add_results(&mut map, "Before", other);
    assert!(map.rows[depth(&map, "Before")].on);
    assert!(!map.rows[depth(&map, "a.p02.hdf")].on);
    // One that was folded stays folded when it is read again.
    map.fold(map.row("Before"), false);
    show_now(&mut map, &dir, "a.p02.hdf", [1.0, 2.0, 3.0]);
    add_results(&mut map, "Before", other);
    assert!(!map.rows[map.row("Before")].open);

    // A plan that was not looked at yet gets the choice, and one that was keeps its own.
    let before = of(&map, map.row("a.p02.hdf"));
    show_now(&mut map, &dir, "a.p03.hdf", [1.0, 2.0, 3.0]);
    let new = map.row("a.p03.hdf");
    assert!(!map.rows[depth(&map, "a.p03.hdf")].on);
    assert!(of(&map, new).iter().any(|(_, _, through)| *through == 70));
    for i in new + 1..tree::end(&map.rows, new) {
        let on = map.rows[i].on;
        map.turn(i, !on);
        map.see_through(i, 20);
        map.fold(i, false);
    }
    show_now(&mut map, &dir, "a.p02.hdf", [1.0, 2.0, 3.0]);
    assert_eq!(of(&map, map.row("a.p02.hdf")), before);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_that_is_listed_twice_is_read_for_both() {
    let dir = mapped("twice");
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/data");
    std::fs::copy(data.join("mesh-2d-no-xs.hdf"), dir.join("a.g01.hdf")).unwrap();
    relist(
        &dir,
        r#"<Layer Name="Gone" Type="RASGeometry" Filename=".\a.g09.hdf" />"#,
        r#"<Layer Name="First" Type="RASGeometry" Filename=".\a.g01.hdf" />
           <Layer Name="Second" Type="RASGeometry" Filename=".\A.g01.hdf" />"#,
    );
    let mut map = Map::default();
    map.streets = false;
    show_now(&mut map, &dir, "a.p02.hdf", [1.0, 2.0, 3.0]);
    for name in ["Second", "First"] {
        turn(&mut map, name, true);
        read_all(&mut map);
        assert!(
            map.rows[map.row(name)].what.is_none(),
            "{name} was not read"
        );
    }
    let first = map.row("First");
    map.turn(first, false);
    assert!(map.rows[map.row("Second")].on);
    let mut keys: Vec<&str> = map.rows.iter().map(|r| r.key.as_str()).collect();
    keys.sort_unstable();
    let all = keys.len();
    keys.dedup();
    assert_eq!(keys.len(), all);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_layer_moves_among_those_beside_it() {
    let dir = mapped("order");
    let mut map = Map::default();
    map.streets = false;
    show_now(&mut map, &dir, "a.p01.hdf", [1.0, 2.0, 3.0]);
    turn(&mut map, "WSE (Max)", true);
    let wse = map.row("WSE (Max)");
    assert_eq!(map.place_of(wse), Some((2, 3)), "after Geometry and Depth");
    map.shift(wse, map::Move::Up);
    assert_eq!(showing(&map)[2..], ["WSE (Max)", "Depth (Max)"]);
    assert_eq!(map.layer_names()[2..], ["WSE (Max)", "Depth (Max)"]);
    map.shift(map.row("WSE (Max)"), map::Move::Top);
    assert_eq!(map.layer_names()[0], "WSE (Max)");
    assert_eq!(map.layer_names().len(), 4, "the others came along");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn plans_are_drawn_with_the_same_colours_until_the_user_changes_them() {
    let dir = mapped("colours");
    let mut map = Map::default();
    map.streets = false;
    let highest = |map: &Map| map.depth_classes().last().unwrap().2;
    show_now(&mut map, &dir, "a.p01.hdf", [1.0, 2.0, 3.0]);
    assert_eq!(highest(&map), 8.0, "RAS Mapper's own");
    show_now(&mut map, &dir, "a.p02.hdf", [10.0, 20.0, 30.0]);
    assert_eq!(highest(&map), 8.0);
    assert_eq!(map.ramps[2].range(), (901.0, 903.0), "of the first plan");
    map.choose_range(0, Some((0.0, 25.0)));
    assert_eq!(highest(&map), 25.0);
    show_now(&mut map, &dir, "a.p01.hdf", [1.0, 2.0, 3.0]);
    assert_eq!(highest(&map), 25.0);
    map.choose_range(0, None);
    assert_eq!(highest(&map), 8.0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn reloading_keeps_what_was_chosen_for_the_map_and_another_project_does_not() {
    let project = |name: &str| Project {
        path: name.into(),
        title: name.into(),
        units: "US customary",
        plans: vec![],
        notes: vec![],
        hec_ras_runs: vec![],
    };
    let dir = mapped("reload");
    let ctx = egui::Context::default();
    let mut app = App::new(Settings {
        no_street_map: true,
        ..Settings::default()
    });
    let open = |app: &mut App, name: &str| {
        app.opened(Path::new(name), Ok((project(name), vec![])), &ctx);
        show_now(&mut app.map, &dir, "a.p01.hdf", [1.0, 2.0, 3.0]);
        turn(&mut app.map, "WSE (Max)", true);
        assert!(!app.map.streets, "the street map came back by itself");
    };
    let state = |app: &App| {
        let map = &app.map;
        let row = |name: &str| &map.rows[map.row(name)];
        let shown: Vec<_> = showing(map).into_iter().map(String::from).collect();
        let cover = row("Land cover");
        (shown, cover.on, cover.transparency, row("Geometry").open)
    };
    open(&mut app, "a.prj");
    let first = state(&app);
    let names = ["Cross Sections", "Cell Faces", "Depth (Max)", "WSE (Max)"];
    assert_eq!(first, (names.map(String::from).into(), false, 0, true));
    turn(&mut app.map, "Cross Sections", false);
    turn(&mut app.map, "Land cover", true);
    app.map.see_through(app.map.row("Land cover"), 40);
    app.map.fold(app.map.row("Geometry"), false);
    app.map.shift(app.map.row("WSE (Max)"), map::Move::Top);
    app.crs = "EPSG:2965".into();
    open(&mut app, "a.prj");
    let names = ["WSE (Max)", "Cell Faces", "Depth (Max)"];
    let kept = (names.map(String::from).into(), true, 40, false);
    assert_eq!(state(&app), kept);
    assert_eq!(app.crs, "EPSG:2965");
    app.opened(Path::new("b.prj"), Ok((project("b.prj"), vec![])), &ctx);
    assert!(app.map.empty(), "another project's map is still there");
    open(&mut app, "b.prj");
    assert_eq!(state(&app), first);
    assert_eq!(app.crs, "");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_selected_plan_shows_however_its_box_was_left() {
    let dir = mapped("selected");
    let mut map = Map::default();
    map.streets = false;
    let plans = ["a.p01.hdf", "a.p02.hdf"];
    show_now(&mut map, &dir, plans[0], [1.0, 2.0, 3.0]);
    let all = showing(&map).len();
    assert!(all > 0);
    let own = |map: &Map| {
        let mut rows = map.rows.iter();
        rows.position(|r| r.path.is_some() && r.path == map.shown)
            .unwrap()
    };
    let i = own(&map);
    map.turn(i, false);
    assert!(showing(&map).is_empty());
    // It stays off when the same plan is read again, and not when it is selected again.
    show_now(&mut map, &dir, plans[0], [1.0, 2.0, 3.0]);
    assert!(!map.rows[own(&map)].on);
    for plan in [plans[1], plans[0]] {
        show_now(&mut map, &dir, plan, [1.0, 2.0, 3.0]);
        assert!(map.rows[own(&map)].on, "{plan}");
        assert_eq!(showing(&map).len(), all, "{plan}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_is_drawn_with_the_coordinate_system_it_states() {
    let place = |crs: &str| map::Place {
        placed: !crs.is_empty(),
        crs: crs.into(),
        unit: "ft".into(),
    };
    let left = |stated: Option<&str>, place: &map::Place| {
        let read = Layers {
            crs: stated.map(String::from),
            ..results([1.0; 3])
        };
        let drawn = shapes::rows(read, &[], &tree::Row::default(), place).unwrap();
        let extents = drawn.rows.iter().filter(|r| r.draws());
        extents.map(|r| r.extent.min_x).fold(f64::MAX, f64::min)
    };
    let (indiana, texas) = ("EPSG:2965", "EPSG:2278");
    let here = left(None, &place(indiana));
    let there = left(None, &place(texas));
    assert!((here - there).abs() > 10.0, "{here}, {there}");
    // On the map of a model in Indiana.
    assert_eq!(left(Some(texas), &place(indiana)), there);
    assert_eq!(left(Some("nonsense"), &place(indiana)), here);
    // A drawing without a place has none to give to this file.
    assert_eq!(left(Some(texas), &place("")), left(None, &place("")));
}

#[test]
fn the_coordinate_system_can_be_entered_where_only_a_terrain_waits_for_it() {
    let _window = one_window();
    let dir = mapped("terrain-only");
    std::fs::remove_file(dir.join("a.prj")).unwrap();
    let project = |plans| Project {
        path: dir.join("a.prj"),
        title: "a".into(),
        units: "US customary",
        plans,
        notes: vec![],
        hec_ras_runs: vec![],
    };
    let mut app = App::new(Settings {
        no_street_map: true,
        ..Settings::default()
    });
    let path = dir.join("a.prj");
    app.opened(
        &path,
        Ok((project(vec![]), vec![])),
        &egui::Context::default(),
    );
    let mut h = harness(app);
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.run_steps(3);
    assert!(h.state().map.shown.is_none() && h.state().map.empty());
    h.get_by_label("Coordinate system");
    h.state_mut().crs = "EPSG:2965".into();
    h.run_steps(2);
    press(&mut h, "Apply");
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.run_steps(3);
    let map = &h.state().map;
    assert!(map.placed && !map.rows[map.row("Ground")].dead);
    // Entered while another file is being read, it is for that one.
    let other = dir.join("a.p02.hdf");
    let (_hold, reading) = std::sync::mpsc::channel();
    h.state_mut().map_job = Some((other.clone(), Job::Working(reading)));
    let (send, chosen) = std::sync::mpsc::channel();
    send.send(Some(Ok("EPSG:2278".to_owned()))).unwrap();
    h.state_mut().projection = Some(Job::Working(chosen));
    h.state_mut().hold_maps = true;
    h.run_steps(2);
    let state = h.state();
    assert_eq!(state.crs, "EPSG:2278");
    assert_eq!(state.map_job.as_ref().map(|j| &j.0), Some(&other));
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn without_a_projection_file_the_terrains_coordinate_system_is_used() {
    let dir = mapped("projection");
    std::fs::remove_file(dir.join("a.prj")).unwrap();
    let mut map = Map::default();
    map.streets = false;
    show_now(&mut map, &dir, "a.p01.hdf", [1.0, 2.0, 3.0]);
    assert!(!map.placed, "a position was guessed");
    let missing = "The project's projection file a.prj is missing.";
    assert_eq!(map.notes[0], missing);
    assert!(map.rows[map.row("Ground")].dead);
    // RAS Mapper writes this file beside a terrain.
    let vrt = "<VRTDataset><SRS>EPSG:2965</SRS></VRTDataset>";
    std::fs::write(dir.join("ground.vrt"), vrt).unwrap();
    show_now(&mut map, &dir, "a.p01.hdf", [1.0, 2.0, 3.0]);
    assert!(map.placed);
    assert_eq!(map.notes.len(), 2, "{:?}", map.notes);
    assert_eq!(map.notes[0], missing);
    assert!(map.notes[1].contains("coordinate system of Ground"));
    read_all(&mut map);
    assert!(showing(&map).contains(&"Ground"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_projection_file_can_be_chosen() {
    let dir = folder("choose");
    let file = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        map::projection(&path)
    };
    assert_eq!(file("a.prj", " EPSG:2965\n"), Ok("EPSG:2965".into()));
    let project = file("b.prj", "Proj Title=Muncie\nCurrent Plan=p04\n").unwrap_err();
    assert!(project.contains("A HEC-RAS project file ends in .prj too"));
    assert_eq!(file("c.prj", "").unwrap_err(), "c.prj is empty.");
    std::fs::remove_dir_all(&dir).unwrap();

    // What was chosen is used at once.
    let _window = one_window();
    let line = [[405950.0, 1799950.0], [406150.0, 1800150.0]];
    let layers = Layers {
        layers: vec![line_layer("Cross Sections", &line)],
        ..Layers::default()
    };
    let shown = Path::new("a.g01.hdf");
    let made = map::make(shown, Some(layers), Mapper::default(), wish("", "ft")).unwrap();
    let mut app = App::new(Settings::default());
    open(&mut app, &small_project("choose").0);
    let mut h = harness(app);
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.state_mut().map.show(shown.into(), made).unwrap();
    h.run_steps(3);
    h.get_by_label("Choose a .prj file…");
    picture(&mut h, "no-coordinates");
    h.state_mut().projection = Some(Job::Ready(Some(Ok("EPSG:2965".into()))));
    h.step();
    assert_eq!(h.state().crs, "EPSG:2965");
    assert_eq!(h.state().map_job.as_ref().unwrap().0, shown);
}

/// What lies under a mesh shone through between its small cells, so depths looked paler than their
/// colours in the legend.
#[test]
fn small_cells_have_the_colours_of_the_legend() {
    let _window = one_window();
    let mut cells = layers::Shapes::default();
    let n = 250;
    for i in 0..n * n {
        let (x, y) = (f64::from(i % n) * 10.0, f64::from(i / n) * 10.0);
        cells.push([[[x, y], [x + 10.0, y], [x + 10.0, y + 10.0], [x, y + 10.0]]]);
    }
    let depths = layers::Column::Number(vec![Some(7.6); (n * n) as usize]);
    let mesh = layers::Layer {
        name: "Cell Faces".into(),
        kind: layers::LayerKind::Cells,
        columns: vec![("max_depth".into(), depths)],
        shapes: cells,
    };
    let layers = Layers {
        layers: vec![mesh],
        results: true,
        ..Layers::default()
    };
    let file = Path::new("a.p01.hdf");
    let made = map::make(file, Some(layers), Mapper::default(), wish("", "ft")).unwrap();
    let mut app = App::new(Settings::default());
    open(&mut app, &small_project("cells").0);
    let mut h = harness(app);
    wait(&mut h, "map", |a| a.map_job.is_none());
    h.state_mut().map.show(file.into(), made).unwrap();
    settle(&mut h);
    picture(&mut h, "small-cells");
    // The class from 7.5 to 7.75 ft.
    let expected = [0, 125, 196];
    let far = |c: &[u8; 4]| (0..3).any(|k| c[k].abs_diff(expected[k]) > 8);
    // On a busy computer the map takes longer to get its last picture.
    let start = Instant::now();
    loop {
        let image = h.render().unwrap();
        let mut colors: Vec<_> = (0..60)
            .map(|i| image.get_pixel(560 + i * 4, 470).0)
            .collect();
        colors.sort();
        if !colors.iter().any(far) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{colors:?}");
        h.run_steps(2);
    }
}

/// The list and the legend as a user sees and uses them.
#[test]
fn the_list_and_the_legend_are_used_in_the_window() {
    let _window = one_window();
    let dir = mapped("window");
    let mut app = App::new(Settings {
        no_street_map: true,
        ..Settings::default()
    });
    let (prj, _) = small_project("layers");
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "map", |a| a.map_job.is_none());
    show(&mut h.state_mut().map, &dir, "a.p01.hdf", [1.0, 2.0, 9.0]);
    wait(&mut h, "terrain", |a| !a.map.busy());
    settle(&mut h);
    picture(&mut h, "layers");
    h.get_by_label("Colours from 0.00 to 8.00");
    // Folding a group hides what is below it, and leaves it on the map.
    h.get_by_label("Cross Sections");
    press(&mut h, "Layers of Geometry");
    assert!(h.query_by_label("Cross Sections").is_none());
    assert!(showing(&h.state().map).contains(&"Cross Sections"));
    // The menu of a layer.
    let depth = h.get_by_role_and_label(egui::Role::CheckBox, "Depth (Max)");
    depth.click_secondary();
    h.run_steps(3);
    picture(&mut h, "layer-menu");
    press(&mut h, "Move to the Top");
    assert_eq!(showing(&h.state().map)[0], "Depth (Max)");
    // Classes have a list as long as the map allows.
    let map = &mut h.state_mut().map;
    turn(map, "Results", false);
    turn(map, "Land cover", true);
    wait(&mut h, "land cover", |a| !a.map.busy());
    h.run_steps(3);
    picture(&mut h, "classes");
    let last = h.get_by_label("Class 9");
    let id = egui::Id::unique("legend");
    let legend = h.ctx.memory(|m| m.area_rect(id)).unwrap();
    assert!(legend.contains_rect(last.rect()), "it is cut off");
    // Escape leaves a number of the colours' range first, then the range, then the window.
    turn(&mut h.state_mut().map, "Results", true);
    h.run_steps(3);
    h.state_mut().engine_files = true;
    h.step();
    press(&mut h, "Range…");
    h.run_steps(2);
    h.get_by_role_and_label(egui::Role::SpinButton, "Highest")
        .focus();
    h.run_steps(2);
    assert!(h.ctx.text_edit_focused());
    for (range, engine) in [(true, true), (false, true), (false, false)] {
        h.key_press(egui::Key::Escape);
        h.step();
        let left = (egui::Popup::is_any_open(&h.ctx), h.state().engine_files);
        assert_eq!(left, (range, engine));
    }
    // The legend can be hidden.
    press(&mut h, "Legend");
    assert!(h.query_by_label("Class 9").is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Hundreds of layers, none of which is turned on, are neither read nor slow to list.
#[test]
fn a_long_list_stays_quick() {
    let _window = one_window();
    let dir = folder("many");
    let layer = |i: usize| {
        let path = dir.join(format!("{i}.shp"));
        std::fs::write(&path, "").unwrap();
        mapper::Item {
            name: format!("Layer {i}"),
            on: false,
            open: false,
            path,
            what: mapper::What::Shapes(None),
        }
    };
    let mut mapper = Mapper::default();
    mapper.group("Map Layers").items = (0..500).map(layer).collect();
    let made = map::make(Path::new(""), None, mapper, wish("EPSG:2965", "ft")).unwrap();
    let mut app = App::new(Settings::default());
    app.map.streets = false;
    app.map.show("".into(), made).unwrap();
    let mut h = Harness::builder()
        .with_size([300.0, 700.0])
        .build_ui_state(|ui, app: &mut App| app.layer_list(ui), app);
    h.run_steps(3);
    assert!(!h.state().map.busy());
    let mut times = [0; 21].map(|_| {
        let start = Instant::now();
        h.step();
        start.elapsed()
    });
    times.sort();
    println!("a frame of 500 layers: {:?}", times[10]);
    assert!(times[10] < Duration::from_millis(60), "{times:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Opens the project in `RAS_GUI_TEST_STALL_PRJ` and prints how long the window's own thread was
/// busy in its longest frame, while the map loads and afterwards. In a long frame the window does
/// not answer and the spinner stands still.
#[test]
fn a_large_project_opens_without_a_long_frame() {
    let Some(prj) = std::env::var_os("RAS_GUI_TEST_STALL_PRJ") else {
        return;
    };
    let _window = one_window();
    let mut h = harness(App::new(Settings::default()));
    h.run_steps(4);
    let ctx = h.ctx.clone();
    h.state_mut().open_project(Path::new(&prj), &ctx);
    let mut frames = Frames::new();
    frames.of(&mut h, "opening", |a| a.opening.is_some());
    h.state_mut().map.streets = false;
    frames.of(&mut h, "reading layers", |a| a.map_job.is_some());
    let rasters = |a: &App| a.map.busy();
    frames.of(&mut h, "reading rasters", rasters);
    frames.count(&mut h, "drawing", 200);
    picture(&mut h, "stall");
    // The whole map is replaced.
    h.state_mut().open_project(Path::new(&prj), &ctx);
    frames.of(&mut h, "reloading", |a| a.opening.is_some());
    h.state_mut().map.streets = false;
    frames.of(&mut h, "reading layers again", |a| a.map_job.is_some());
    frames.of(&mut h, "reading rasters again", rasters);
    frames.count(&mut h, "drawing again", 100);
    println!("longest frame: {} ms", frames.longest);
    // Reading the rasters in a frame took 370 ms with small ones and 3.5 s with large ones.
    assert!(frames.longest < 250);
}

/// The time the window's thread needs for its frames.
struct Frames {
    start: Instant,
    longest: u128,
}

impl Frames {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            longest: 0,
        }
    }

    fn one(&mut self, h: &mut Harness<'static, App>, what: &str) {
        let t = Instant::now();
        h.step();
        let ms = t.elapsed().as_millis();
        if ms > 60 {
            println!("{:?} {what}: a frame of {ms} ms", self.start.elapsed());
        }
        self.longest = self.longest.max(ms);
        std::thread::sleep(Duration::from_millis(8));
    }

    /// Draws while this holds.
    fn of(&mut self, h: &mut Harness<'static, App>, what: &str, busy: impl Fn(&App) -> bool) {
        while busy(h.state()) {
            self.one(h, what);
        }
        println!("{:?} {what}: done", self.start.elapsed());
    }

    fn count(&mut self, h: &mut Harness<'static, App>, what: &str, n: usize) {
        for _ in 0..n {
            self.one(h, what);
        }
        println!("{:?} {what}: done", self.start.elapsed());
    }
}

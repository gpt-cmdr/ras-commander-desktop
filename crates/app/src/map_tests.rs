//! The map and its layers in the real window, without a screen.

use super::tests::*;
use super::*;
use crate::legend::Legend;
use crate::tree::Files;
use egui_kittest::{Harness, kittest::Queryable};
use ras_gui_core::layers::Layers;
use ras_gui_core::mapper::{self, Mapper};
use rustgis_engine::data::raster::{self, ColorHint, Crs, GeoTransform, geotiff};
use rustgis_engine::render::rustgis_tiles::cache;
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
    geotiff_in(path, cells, Crs::Epsg(2965));
}

fn geotiff_in(path: &Path, cells: u32, crs: Crs) {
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
        crs,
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
fn terrain_transparency_comes_from_ras_mapper_unless_it_is_the_default() {
    let dir = folder("alpha");
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    std::fs::copy(data.join("ground.hdf"), dir.join("ground.hdf")).unwrap();
    let layer = |name: &str, alpha: Option<&str>| {
        let tag = alpha
            .map(|a| format!(" AlphaTag=\"{a}\""))
            .unwrap_or_default();
        format!(
            "<Layer Name=\"{name}\" Type=\"TerrainLayer\" Filename=\".\\ground.hdf\">\
             <Symbology><SurfaceFill Colors=\"\" Values=\"\"{tag} /></Symbology></Layer>"
        )
    };
    let xml = format!(
        "<RASMapper><Terrains Checked=\"True\" Expanded=\"True\">{}{}{}{}{}{}</Terrains></RASMapper>",
        layer("Half", Some("128")),
        layer("Full", Some("255")),
        layer("Unset", None),
        layer("Text", Some("nonsense")),
        layer("Low", Some("-3")),
        layer("High", Some("999")),
    );
    std::fs::write(dir.join("a.rasmap"), xml).unwrap();
    let (rows, _) = tree::list(mapper::read(&dir.join("a.prj")), &Files::default(), None);
    let got: Vec<u8> = rows
        .iter()
        .filter(|r| r.level == 1)
        .map(|r| r.transparency)
        .collect();
    assert_eq!(got, [50, 35, 35, 35, 35, 35]);
    let kinds: Vec<&str> = rows
        .iter()
        .filter(|r| r.level == 1)
        .map(|r| r.kind)
        .collect();
    assert_eq!(kinds, ["Terrain"; 6]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_chosen_terrain_transparency_wins_over_ras_mappers() {
    let dir = folder("alpha-wins");
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    std::fs::copy(data.join("ground.hdf"), dir.join("ground.hdf")).unwrap();
    std::fs::write(dir.join("a.prj"), "EPSG:2965").unwrap();
    std::fs::write(
        dir.join("a.rasmap"),
        r#"<RASMapper><RASProjectionFilename Filename=".\a.prj" />
          <Terrains Checked="True" Expanded="True">
            <Layer Name="Ground" Type="TerrainLayer" Filename=".\ground.hdf">
              <Symbology><SurfaceFill Colors="" Values="" AlphaTag="128" /></Symbology>
            </Layer></Terrains></RASMapper>"#,
    )
    .unwrap();
    let mut map = Map::default();
    show_now(&mut map, &dir, "a.p01.hdf", [1.0, 2.0, 3.0]);
    assert_eq!(map.rows[map.row("Ground")].transparency, 50);
    map.see_through(map.row("Ground"), 10);
    show_now(&mut map, &dir, "a.p01.hdf", [1.0, 2.0, 3.0]);
    assert_eq!(
        map.rows[map.row("Ground")].transparency,
        10,
        "the user's wins"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_folder_order_selects_the_file_without_starting_it() {
    use crate::layer_properties::{folder_command, folder_reason};
    let row = |path: Option<PathBuf>, there: bool| tree::Row {
        path,
        there,
        ..tree::Row::default()
    };
    assert_eq!(
        folder_reason(&row(None, false)).as_deref(),
        Some("This layer has no file of its own.")
    );
    assert_eq!(
        folder_reason(&row(Some(PathBuf::from("gone.hdf")), false)).as_deref(),
        Some("gone.hdf is missing")
    );
    assert_eq!(
        folder_reason(&row(Some(PathBuf::from("here.hdf")), true)),
        None
    );
    #[cfg(windows)]
    for file in [
        r"C:\My Models, 100% & Co\Terrain & Übung.hdf",
        r"\\server\share\My Model\file.hdf",
    ] {
        let command = folder_command(Path::new(file)).unwrap();
        assert!(format!("{command:?}").ends_with(&format!(" /select,\"{file}\"")));
        let args: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, [format!("/select,\"{file}\"")], "{file}");
    }
    #[cfg(not(windows))]
    {
        let command = folder_command(Path::new("/home/user/My Model/file.hdf")).unwrap();
        assert_eq!(command.get_program().to_string_lossy(), "xdg-open");
        let args: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, ["/home/user/My Model"]);
        assert_eq!(
            folder_command(Path::new("file.hdf"))
                .unwrap()
                .get_args()
                .next()
                .unwrap(),
            "."
        );
    }
}

#[cfg(windows)]
#[test]
fn explorer_gets_an_absolute_windows_path() {
    let file = Path::new("./Terrain/a b.hdf");
    let command = layer_properties::folder_command(file).unwrap();
    let path = std::env::current_dir().unwrap().join(r"Terrain\a b.hdf");
    assert!(format!("{command:?}").ends_with(&format!(" /select,\"{}\"", path.display())));
    assert_eq!(
        Path::new(command.get_program()),
        PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("explorer.exe")
    );
}

#[cfg(windows)]
#[test]
fn explorer_rejects_unsafe_file_names() {
    for file in ["a\"b", "a\nb", "a\rb", "a\0b"] {
        assert!(layer_properties::folder_command(Path::new(file)).is_err());
    }
}

fn layer_window(name: &str) -> (PathBuf, Harness<'static, App>) {
    let dir = mapped(name);
    let mut app = App::new(Settings::default());
    let (prj, _) = small_project(&format!("window-{name}"));
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "map", |a| a.map_job.is_none());
    show_now(&mut h.state_mut().map, &dir, "a.p01.hdf", [1., 2., 3.]);
    wait(&mut h, "terrain", |a| !a.map.busy());
    (dir, h)
}

fn properties(h: &mut Harness<'static, App>, name: &str) {
    let ctx = h.ctx.clone();
    let i = h.state().map.row(name);
    h.state_mut().open_properties(i, &ctx);
    wait(h, "properties", |a| {
        a.properties.as_ref().is_some_and(|p| p.ready())
    });
}

fn check_extent(unit: &str, crs: &str, name: &str) {
    let _window = one_window();
    let (dir, mut h) = layer_window(name);
    let file = dir.join("a.p01.hdf");
    let mut layers = results([1., 2., 3.]);
    layers.crs = (!crs.is_empty()).then(|| crs.into());
    let made = map::make(&file, Some(layers), Mapper::default(), wish("", unit)).unwrap();
    h.state_mut().map.show(file, made).unwrap();
    h.state_mut().map.land();
    h.set_size(egui::vec2(900., 560.));
    properties(&mut h, "Depth (Max)");
    picture(&mut h, name);
    let label = if unit.is_empty() {
        "unit unknown"
    } else {
        unit
    };
    h.get_by_label(&format!(
        "West 405950 to east 406100, south 1800000 to north 1800050 ({label})"
    ));
    if !crs.is_empty() {
        h.get_by_label(crs);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn placed_feet_in_properties() {
    check_extent("ft", "EPSG:2965", "placed-feet");
}
#[test]
fn unplaced_feet_in_properties() {
    check_extent("ft", "", "unplaced-feet");
}
#[test]
fn metres_in_properties() {
    check_extent("m", "", "metres");
}
#[test]
fn unknown_units_in_properties() {
    check_extent("", "", "unknown-units");
}

#[test]
fn terrain_properties_use_the_files_system() {
    let _window = one_window();
    let (dir, mut h) = layer_window("own-system");
    std::fs::write(
        dir.join("ground.vrt"),
        "<VRTDataset><SRS>EPSG:2278</SRS></VRTDataset>",
    )
    .unwrap();
    show_now(&mut h.state_mut().map, &dir, "a.p01.hdf", [1., 2., 3.]);
    read_all(&mut h.state_mut().map);
    properties(&mut h, "Ground");
    picture(&mut h, "terrain-properties");
    h.get_by_label("EPSG:2965");
    h.get_by_label("West 405900 to east 406200, south 1799900 to north 1800200 (ft)");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn terrain_metres_stay_with_the_tiles_system() {
    let _window = one_window();
    let (dir, mut h) = layer_window("tile-system");
    geotiff_in(&dir.join("ground.tif"), 40, Crs::Epsg(32616));
    std::fs::write(
        dir.join("ground.vrt"),
        "<VRTDataset><SRS>EPSG:2965</SRS></VRTDataset>",
    )
    .unwrap();
    show_now(&mut h.state_mut().map, &dir, "a.p01.hdf", [1., 2., 3.]);
    read_all(&mut h.state_mut().map);
    h.set_size(egui::vec2(900., 560.));
    properties(&mut h, "Ground");
    picture(&mut h, "terrain-metres");
    h.get_by_label("EPSG:32616");
    h.get_by_label("West 405900 to east 406200, south 1799900 to north 1800200 (m)");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_unusable_results_system_defers_to_the_project() {
    let _window = one_window();
    let (dir, mut h) = layer_window("bad-system");
    for text in ["nonsense", ""] {
        let file = dir.join("a.p01.hdf");
        let mut layers = results([1., 2., 3.]);
        layers.crs = Some(text.into());
        let made = map::make(
            &file,
            Some(layers),
            Mapper::default(),
            wish("EPSG:2965", "ft"),
        )
        .unwrap();
        h.state_mut().map.show(file, made).unwrap();
        h.state_mut().map.land();
        properties(&mut h, "Depth (Max)");
        h.get_by_label("EPSG:2965 (of the project)");
        h.get_by_label("West 405950 to east 406100, south 1800000 to north 1800050 (ft)");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
#[test]
fn explorer_does_not_substitute_a_different_file() {
    for path in [
        r"\\?\Volume{1234}\ground.tif",
        r"\\?\C:\ground.tif.",
        r"\\.\C:\ground.tif",
        "//./C:/ground.tif",
        r"\\?\UNC\.\C:\ground.tif",
        r"C:\ground.tif ",
        r"C:\data.\ground.tif",
    ] {
        assert!(
            layer_properties::folder_command(Path::new(path)).is_err(),
            "{path}"
        );
    }
    for path in [
        r"\\?\C:\data\ground.tif",
        r"\\?\UNC\server\share\ground.tif",
        r".\data\..\ground.tif",
    ] {
        let command = layer_properties::folder_command(Path::new(path)).unwrap();
        assert!(!format!("{command:?}").contains(r"\\?\"));
    }
}

#[test]
fn escape_before_the_first_window_frame() {
    let _window = one_window();
    let mut h = harness(App::new(Settings::default()));
    h.state_mut().engine_files = true;
    h.key_press(egui::Key::Escape);
    h.step();
    assert!(!h.state().engine_files);
}

#[test]
fn escape_closes_the_menu_before_properties() {
    let _window = one_window();
    let (dir, mut h) = layer_window("escape-menu");
    properties(&mut h, "Land cover");
    h.get_by_role_and_label(egui::Role::CheckBox, "Depth (Max)")
        .click_secondary();
    h.run_steps(3);
    h.get_by_label("Open Folder");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Open Folder").is_none());
    assert!(h.state().properties.is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn escape_closes_only_the_front_window() {
    let _window = one_window();
    let (dir, mut h) = layer_window("properties-front");
    h.state_mut().engine_files = true;
    h.run_steps(3);
    properties(&mut h, "Land cover");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().properties.is_none());
    assert!(h.state().engine_files);
    properties(&mut h, "Land cover");
    h.ctx.move_to_top(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::unique("Engine files"),
    ));
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!h.state().engine_files && h.state().properties.is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reading_the_project_again_closes_properties() {
    let _window = one_window();
    let (dir, mut h) = layer_window("refresh-properties");
    properties(&mut h, "Land cover");
    read_again(&mut h);
    assert!(h.state().properties.is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_folder_has_one_file_heading() {
    let _window = one_window();
    let (dir, mut h) = layer_window("file-heading");
    std::fs::create_dir(dir.join("a.g09.hdf")).unwrap();
    properties(&mut h, "Gone");
    h.get_by_label("It is a folder, not a file.");
    assert_eq!(h.get_all_by_label("File").count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn restored_files_have_one_answer() {
    let _window = one_window();
    let (dir, mut h) = layer_window("restored");
    std::fs::write(dir.join("a.g09.hdf"), "restored").unwrap();
    properties(&mut h, "Gone");
    h.get_by_label("Yes");
    assert_eq!(h.get_all_by_label("a.g09.hdf is missing").count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn missing_layers_have_no_extent() {
    let _window = one_window();
    let (dir, mut h) = layer_window("no-extent");
    properties(&mut h, "Gone");
    assert!(h.query_by_label("Extent").is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_menu_names_the_network_computer() {
    let _window = one_window();
    let (dir, mut h) = layer_window("remote-menu");
    let i = h.state().map.row("Land cover");
    for file in [
        r"\\server\share\a.hdf",
        r"\\?\UNC\server\share\a.hdf",
        "//server/share/a.hdf",
    ] {
        h.state_mut().map.rows[i].path = Some(file.into());
        h.run_steps(2);
        h.get_by_role_and_label(egui::Role::CheckBox, "Land cover")
            .click_secondary();
        h.run_steps(3);
        if file.starts_with("//") {
            picture(&mut h, "layer-menu-network");
        }
        h.get_by_label(r"Open Folder on \\server");
        h.get_by_label(r"Properties… on \\server");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn listed(name: &str, attributes: &str) -> tree::Row {
    let dir = folder(name);
    std::fs::write(dir.join("cover.hdf"), "cover").unwrap();
    let xml = format!(
        r#"<RASMapper><MapLayers><Layer Name="Test" {attributes} /></MapLayers></RASMapper>"#
    );
    std::fs::write(dir.join("a.rasmap"), xml).unwrap();
    let (rows, _) = tree::list(mapper::read(&dir.join("a.prj")), &Files::default(), None);
    let row = rows.into_iter().find(|r| r.name == "Test").unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    row
}

#[test]
fn old_land_cover_points_to_the_existing_file() {
    let row = listed("old-cover", r#"Type="LandCover" Filename="cover.tif""#);
    assert!(layer_properties::folder_reason(&row).is_none());
    assert!(row.path.unwrap().ends_with("cover.hdf"));
}

#[test]
fn no_filename_means_no_file() {
    let row = listed("no-file", r#"Type="WMSLayer""#);
    assert!(row.path.is_none());
}

#[test]
fn a_file_says_its_size_and_date() {
    use crate::layer_properties::{date_text, size_text};
    let at = |s| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
    assert_eq!(date_text(at(951_782_399)), "2000-02-28 23:59 UTC");
    assert_eq!(date_text(at(951_782_400)), "2000-02-29 00:00 UTC");
    let sizes = [0, 1, 1023, 1536, 5 << 20, 3 << 30].map(size_text);
    let texts = [
        "0 bytes",
        "1 byte",
        "1023 bytes",
        "1.5 KB",
        "5.0 MB",
        "3.0 GB",
    ];
    assert_eq!(sizes, texts);
}

/// The menu of a layer in the window: a folder that can be opened, the Properties of a layer
/// that is there, and of one whose file is missing. Open Folder is never pressed here, so no
/// Explorer is started.
#[test]
fn the_layer_menu_opens_a_folder_and_shows_properties() {
    use egui_kittest::kittest::NodeT as _;
    let _window = one_window();
    let dir = mapped("layermenu");
    let mut app = App::new(Settings::default());
    let (prj, _) = small_project("menuapp");
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "map", |a| a.map_job.is_none());
    show(&mut h.state_mut().map, &dir, "a.p01.hdf", [1.0, 2.0, 9.0]);
    wait(&mut h, "terrain", |a| !a.map.busy());
    settle(&mut h);
    // A layer with a file that is there.
    let cover = h.get_by_role_and_label(egui::Role::CheckBox, "Land cover");
    cover.click_secondary();
    h.run_steps(3);
    picture(&mut h, "layer-menu-cover");
    let open = h.get_by_label("Open Folder");
    assert!(!open.accesskit_node().is_disabled(), "the file is there");
    press(&mut h, "Properties…");
    wait(&mut h, "properties", |a| {
        a.properties.as_ref().is_some_and(|p| p.ready())
    });
    h.run_steps(3);
    picture(&mut h, "layer-properties");
    h.get_by_label("Kind");
    // It is off, so its file, which can name another system, was not read.
    h.get_by_label("Known once the layer is switched on");
    h.get_by_label(&dir.join("cover.hdf").display().to_string());
    h.get_by_label("Yes");
    // Escape closes it.
    h.input_mut().events.push(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);
    assert!(h.state().properties.is_none(), "Escape did not close it");
    // A layer without a file of its own.
    let depth = h.get_by_role_and_label(egui::Role::CheckBox, "Depth (Max)");
    depth.click_secondary();
    h.run_steps(3);
    let open = h.get_by_label("Open Folder");
    assert!(open.accesskit_node().is_disabled(), "it has no file");
    press(&mut h, "Properties…");
    wait(&mut h, "properties", |a| {
        a.properties.as_ref().is_some_and(|p| p.ready())
    });
    h.get_by_label("No file of its own.");
    h.state_mut().properties = None;
    h.run_steps(2);
    // A layer whose file is missing.
    let gone = h.get_by_role_and_label(egui::Role::CheckBox, "Gone");
    gone.click_secondary();
    h.run_steps(3);
    picture(&mut h, "layer-menu-missing");
    let open = h.get_by_label("Open Folder");
    assert!(open.accesskit_node().is_disabled(), "the file is missing");
    press(&mut h, "Properties…");
    wait(&mut h, "properties", |a| {
        a.properties.as_ref().is_some_and(|p| p.ready())
    });
    h.run_steps(3);
    picture(&mut h, "layer-properties-missing");
    // Once beside the row in the list, and once in its Properties.
    assert_eq!(h.get_all_by_label("a.g09.hdf is missing").count(), 2);
    h.get_by_label("No");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_layer_menu_opens_with_the_keyboard() {
    use egui_kittest::kittest::NodeT as _;
    let _window = one_window();
    let dir = mapped("layer keys");
    let mut app = App::new(Settings::default());
    let (prj, _) = small_project("layer keys app");
    open(&mut app, &prj);
    let mut h = harness(app);
    wait(&mut h, "map", |a| a.map_job.is_none());
    show(&mut h.state_mut().map, &dir, "a.p01.hdf", [1.0, 2.0, 9.0]);
    wait(&mut h, "terrain", |a| !a.map.busy());
    settle(&mut h);
    // The last one has no box to tick, because its file is missing.
    for (key, with, name) in [
        (egui::Key::F10, egui::Modifiers::SHIFT, "Land cover"),
        (egui::Key::Menu, egui::Modifiers::NONE, "Land cover"),
        (egui::Key::Menu, egui::Modifiers::NONE, "Gone"),
    ] {
        let row = h.get_by_role_and_label(egui::Role::CheckBox, name).rect();
        let mut tabs = 0;
        while h.ctx.memory(|m| m.focused()).is_none_or(|id| {
            let on = h.ctx.read_response(id);
            on.is_none_or(|r| r.rect.center().distance(row.center()) > 1.0)
        }) {
            tabs += 1;
            assert!(tabs < 200, "Tab does not reach {name}");
            h.key_press(egui::Key::Tab);
            h.step();
        }
        h.key_press_modifiers(with, key);
        h.run_steps(3);
        let items = ["Zoom to Layer", "Properties…"].map(|n| h.get_by_label(n).rect());
        let menu = items[0].union(items[1]);
        // Below the name, or above it where there is no room.
        let away = (menu.top() - row.bottom()).max(row.top() - menu.bottom());
        assert!(
            (0.0..40.0).contains(&away) && menu.left() < row.right(),
            "{menu:?}, {row:?}"
        );
        if key == egui::Key::F10 {
            picture(&mut h, "layer-menu, keyboard");
        }
        let there = |h: &Harness<'static, App>| {
            let item = h.get_by_label("Properties…");
            item.accesskit_node().is_focused()
        };
        for _ in 0..9 {
            if !there(&h) {
                h.key_press(egui::Key::ArrowDown);
                h.run_steps(2);
            }
        }
        assert!(
            there(&h),
            "the arrow keys do not reach Properties of {name}"
        );
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert!(h.state().properties.is_some(), "{name}");
        assert!(h.query_by_label("Zoom to Layer").is_none(), "{name}");
        h.state_mut().properties = None;
        h.run_steps(2);
    }
    drop(h);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(prj.parent().unwrap()).unwrap();
}

#[test]
fn a_box_turns_everything_below_it_off_and_everything_above_it_on() {
    let dir = mapped("boxes");
    let mut map = Map::default();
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
    // It asks for street tiles, and all tests share the places they are kept in.
    let _window = one_window();
    let dir = mapped("picture");
    let mut map = Map::default();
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
    // What a layer says about itself comes with the picture it is in.
    for (name, note) in [("Ground", "no prj"), ("Before", "old"), ("Tiles", "off")] {
        let i = map.row(name);
        for i in i..tree::end(&map.rows, i) {
            map.rows[i].notes.push(note.into());
        }
    }
    let shown: Vec<String> = showing(&map).into_iter().map(Into::into).collect();
    assert_eq!(shown.iter().filter(|n| *n == "Depth (Max)").count(), 2);
    let picture = map.picture().unwrap();
    assert_eq!(picture.layers, layers);
    let before = ("Results: Before".to_owned(), dir.join("a.p01.hdf"));
    assert_eq!(picture.left_out, [before]);
    assert_eq!(picture.notes, ["Ground: no prj"]);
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
    let mut app = App::new(Settings::default());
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
    app.open_properties(app.map.row("Depth (Max)"), &ctx);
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
    assert!(app.properties.is_none());
    app.open_properties(app.map.row("Depth (Max)"), &ctx);
    assert_eq!(state(&app), kept);
    assert_eq!(app.crs, "EPSG:2965");
    app.opened(Path::new("b.prj"), Ok((project("b.prj"), vec![])), &ctx);
    assert!(app.properties.is_none());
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
    // A system without a place on the ground was drawn off the coast of Africa.
    let local = r#"LOCAL_CS["Local",UNIT["metre",1]]"#;
    assert_eq!(left(Some(local), &place(indiana)), here);
    assert!(place("ENGINEERING").system().is_err());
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
    let mut app = App::new(Settings::default());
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
fn a_project_with_a_local_system_has_no_position() {
    let dir = mapped("local-system");
    let local = r#"LOCAL_CS["Local",UNIT["metre",1]]"#;
    std::fs::write(dir.join("a.prj"), local).unwrap();
    let mut map = Map::default();
    show_now(&mut map, &dir, "a.p01.hdf", [1.0, 2.0, 3.0]);
    assert!(!map.placed, "it lies in Africa: {:?}", map.extent());
    let why = "The project's projection file names a coordinate system without a place on a map of \
               the Earth.";
    assert_eq!(map.notes[0], why);
    // A terrain can still have a place. The map says why the project has none.
    let vrt = "<VRTDataset><SRS>EPSG:2965</SRS></VRTDataset>";
    std::fs::write(dir.join("ground.vrt"), vrt).unwrap();
    show_now(&mut map, &dir, "a.p01.hdf", [1.0, 2.0, 3.0]);
    assert!(map.placed);
    assert_eq!(map.notes[0], why);
    assert!(map.notes[1].contains("coordinate system of Ground"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Without a geometry to check it, any text went through, and a shapefile was drawn in Africa.
#[test]
fn a_typed_system_is_checked_before_anything_is_drawn_with_it() {
    let line = || Layers {
        layers: vec![line_layer(
            "Lines",
            &[[405950.0, 1799950.0], [406150.0, 1800150.0]],
        )],
        ..Layers::default()
    };
    let make = |text: &str, read: Option<Layers>| {
        map::make(
            Path::new("a.g01.hdf"),
            read,
            Mapper::default(),
            wish(text, "ft"),
        )
    };
    let local = r#"LOCAL_CS["Local",UNIT["metre",1]]"#;
    let without = "a coordinate system without a place on a map of the Earth.";
    for read in [None, Some(line())] {
        for (text, says) in [
            ("ENGINEERING", format!("ENGINEERING names {without}")),
            (local, format!("{local} names {without}")),
            ("EPSG:4978", format!("EPSG:4978 names {without}")),
            (
                "nonsense",
                "nonsense names a coordinate system this program doesn't know.".into(),
            ),
            (
                &format!("{local}{}", " ".repeat(40) + "x"),
                "The text names a coordinate system this program doesn't know.".into(),
            ),
        ] {
            assert_eq!(make(text, read.clone()).err(), Some(says));
        }
        // As ArcGIS writes it with a system for heights, and with a mark for the encoding.
        let feet = r#"PROJCS["NAD_1983_StatePlane_Indiana_East_FIPS_1301_Feet",GEOGCS["GCS_North_American_1983",DATUM["D_North_American_1983",SPHEROID["GRS_1980",6378137.0,298.257222101]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["False_Easting",328083.3333333333],PARAMETER["False_Northing",820208.3333333333],PARAMETER["Central_Meridian",-85.66666666666667],PARAMETER["Scale_Factor",0.9999666666666667],PARAMETER["Latitude_Of_Origin",37.5],UNIT["Foot_US",0.3048006096012192]]"#;
        let heights = r#"VERTCS["NAVD_1988",VDATUM["North_American_Vertical_Datum_1988"],PARAMETER["Vertical_Shift",0.0],PARAMETER["Direction",1.0],UNIT["Meter",1.0]]"#;
        for text in [format!("{feet},{heights}"), "\u{feff}2965".into()] {
            let mut map = Map::default();
            let made = make(&text, read.clone()).unwrap();
            map.show("a.g01.hdf".into(), made).unwrap();
            assert!(map.placed);
        }
    }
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
    h.state_mut().hold_maps = true;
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
    let mut app = App::new(Settings::default());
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

#[test]
fn a_layer_without_a_file_says_so_once() {
    let _window = one_window();
    let layer = |name: &str, what| mapper::Item {
        name: name.into(),
        on: false,
        open: false,
        path: PathBuf::new(),
        what,
    };
    let mut mapper = Mapper::default();
    mapper.group("Map Layers").items = vec![
        layer("Unnamed", mapper::What::Shapes(None)),
        layer("From the web", mapper::What::Other("Not drawn here.")),
    ];
    let made = map::make(Path::new(""), None, mapper, wish("EPSG:2965", "ft")).unwrap();
    let mut app = App::new(Settings::default());
    app.map.show("".into(), made).unwrap();
    let mut h = harness(app);
    let ctx = h.ctx.clone();
    for (name, more) in [("Unnamed", None), ("From the web", Some("Not drawn here."))] {
        let rows = &h.state().map.rows;
        let i = rows.iter().position(|r| r.name == name).unwrap();
        h.state_mut().open_properties(i, &ctx);
        h.run_steps(3);
        // Fails when it is there twice.
        h.get_by_label("No file of its own.");
        assert_eq!(
            h.query_by_label("Not drawn here.").is_some(),
            more.is_some()
        );
    }
}

/// Its tiles tell another server where the model is.
#[test]
fn the_street_map_is_only_there_once_it_was_turned_on() {
    let _window = one_window();
    let made = || {
        map::make(
            Path::new(""),
            None,
            Mapper::default(),
            wish("EPSG:2965", "ft"),
        )
    };
    let mut map = Map::default();
    map.show("".into(), made().unwrap()).unwrap();
    assert_eq!(map.tile_sources(), 0);
    let mut app = App::new(Settings::default());
    app.map.show("".into(), made().unwrap()).unwrap();
    let mut h = Harness::builder()
        .with_size([300.0, 700.0])
        .build_ui_state(|ui, app: &mut App| app.layer_list(ui), app);
    h.run_steps(3);
    let tiles = |app: &App| app.map.tile_sources();
    assert_eq!(tiles(h.state()), 0);
    h.get_by_label("from openstreetmap.org");
    h.get_by_label("Street map").click();
    h.run_steps(3);
    assert_eq!(tiles(h.state()), 1);
    // It stays for another project in this window, until it is turned off.
    let app = h.state_mut();
    app.map.forget(false).unwrap();
    assert_eq!((tiles(app), app.map.placed), (0, false));
    app.map.show("".into(), made().unwrap()).unwrap();
    assert_eq!(tiles(app), 1);
    h.run_steps(3);
    h.get_by_label("Street map").click();
    h.run_steps(3);
    assert_eq!(tiles(h.state()), 0);
}

/// The person has to see where the tiles come from before ticking it.
#[test]
fn the_street_map_says_where_it_comes_from_in_a_narrow_list_and_with_large_text() {
    let _window = one_window();
    for (width, text) in [
        (200.0, 1.0),
        (200.0, 2.0),
        (230.0, 1.0),
        (230.0, 2.0),
        (300.0, 2.0),
    ] {
        let made = map::make(
            Path::new(""),
            None,
            Mapper::default(),
            wish("EPSG:2965", "ft"),
        );
        let mut app = App::new(Settings::default());
        app.map.show("".into(), made.unwrap()).unwrap();
        let mut h = Harness::builder()
            .with_size([width, 700.0])
            .wgpu()
            .build_ui_state(|ui, app: &mut App| app.layer_list(ui), app);
        h.ctx.all_styles_mut(|s| {
            s.spacing.item_spacing = egui::vec2(9.0, 5.0);
            for font in s.text_styles.values_mut() {
                font.size *= text;
            }
        });
        h.run_steps(4);
        for label in ["Street map", "from openstreetmap.org"] {
            let end = h.get_by_label(label).rect().right();
            assert!(end <= width, "{label} ends at {end} of {width}");
        }
        picture(&mut h, &format!("street map {width} {text}"));
    }
}

/// A picture for an agent takes seconds, and its tiles are asked for last.
#[test]
fn a_picture_asks_for_no_tiles_once_the_street_map_was_turned_off() {
    let _window = one_window();
    let asked = Asked::new();
    let dir = mapped("street map off");
    let mut map = Map::default();
    show_now(&mut map, &dir, "a.p02.hdf", [1.0, 2.0, 3.0]);
    read_all(&mut map);
    map.set_streets(true).unwrap();
    let (stays, off) = (map.picture().unwrap(), map.picture().unwrap());
    let (with, tiles) = asked.during(|| stays.draw());
    map.set_streets(false).unwrap();
    let (without, none) = asked.during(|| off.draw());
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(with.is_ok() && without.is_ok());
    assert!(tiles > 0, "the test sees no tiles at all");
    assert_eq!(none, 0);
}

/// Counts what the tile server would be asked. The other tests get their tiles as before, also when
/// this one fails.
struct Asked(std::sync::mpsc::Receiver<String>);

impl Asked {
    fn new() -> Self {
        let (asked, asks) = std::sync::mpsc::channel();
        cache::set_fetcher(move |url, done| {
            let _ = asked.send(url);
            done(Err("no tiles in tests".into()));
        });
        Self(asks)
    }

    /// How many tiles are asked for meanwhile, when there are none from before.
    fn during<T>(&self, does: impl FnOnce() -> T) -> (T, usize) {
        cache::clear();
        self.0.try_iter().count();
        let done = does();
        (done, self.0.try_iter().count())
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        cache::clear_fetcher();
        cache::clear();
    }
}

/// The program started with the choices kept in this folder, on a model with a real position.
fn started(dir: &Path) -> Harness<'static, App> {
    let mut app = App::new(settings::load_from(Some(dir.join("choices"))));
    app.engine = None;
    app.hold_maps = true;
    // The box is in reach then.
    app.plan_panel = false;
    let project = Project {
        path: dir.join("a.prj"),
        title: "Streets".into(),
        units: "US customary",
        plans: vec![],
        notes: vec![],
        hec_ras_runs: vec![],
    };
    let ctx = egui::Context::default();
    app.start_agent_access(&ctx);
    app.opened(&dir.join("a.prj"), Ok((project, vec![])), &ctx);
    app.map_job = None;
    let model = Some(results([1.0, 2.0, 3.0]));
    let file = dir.join("a.p01.hdf");
    let made = map::make(&file, model, Mapper::default(), wish("EPSG:2965", "ft"));
    app.map.show(file, made.unwrap()).unwrap();
    // Two windows are open at once here, and none of them is looked at.
    let mut h = Harness::builder().with_size(SIZE).build_ui_state(
        |ui, app: &mut App| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx, None);
            app.ui(ui);
        },
        app,
    );
    wait(&mut h, "the map", |a| !a.map.busy());
    settle(&mut h);
    h
}

fn ticked(h: &Harness<'static, App>) -> bool {
    use egui_kittest::kittest::NodeT as _;
    let row = h.get_by_label("Street map");
    row.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

/// They asked in another way, and its tiles tell another server where the model is.
#[test]
fn no_start_asks_for_street_tiles_whatever_an_earlier_version_saved() {
    let _window = one_window();
    let asked = Asked::new();
    let dir = folder("streets before");
    for old in [
        r#"{"street_map":true}"#,
        r#"{"street_map":false}"#,
        r#"{"no_street_map":true}"#,
        r#"{"no_street_map":false}"#,
        r#"{"street_map":true,"engine":5}"#,
    ] {
        for program in ["ras-commander-desktop", "ras-commander-fast-gui"] {
            let choices = dir.join("choices");
            let _ = std::fs::remove_dir_all(&choices);
            std::fs::create_dir_all(choices.join(program)).unwrap();
            std::fs::write(choices.join(program).join("settings.json"), old).unwrap();
            let (h, tiles) = asked.during(|| started(&dir));
            assert_eq!((tiles, ticked(&h)), (0, false), "{program}: {old}");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Clicks both switches.
fn switches(h: &mut Harness<'static, App>) {
    press(h, "Street map");
    h.state_mut().agent.shown = true;
    h.run_steps(3);
    press(h, "Allow an agent to use this window");
    h.state_mut().agent.shown = false;
    h.run_steps(2);
}

/// Whether the street map and agent access are on.
fn both(h: &Harness<'static, App>) -> (bool, bool) {
    (ticked(h), h.state().agent.server.is_some())
}

const ON: (bool, bool) = (true, true);
const OFF: (bool, bool) = (false, false);

fn notices(h: &Harness<'static, App>, words: &str) -> usize {
    let all = &h.state().notices;
    all.iter().filter(|(_, said)| said.contains(words)).count()
}

fn read_only(file: &Path, on: bool) {
    let mut marks = std::fs::metadata(file).unwrap().permissions();
    marks.set_readonly(on);
    std::fs::set_permissions(file, marks).unwrap();
}

#[test]
fn nothing_but_a_click_turns_agent_access_or_the_street_map_on() {
    let _window = one_window();
    let asked = Asked::new();
    let dir = folder("switches");
    let own = dir.join("choices/ras-commander-desktop");
    let file = own.join("settings.json");
    let next = || {
        let (h, tiles) = asked.during(|| started(&dir));
        assert_eq!(tiles > 0, ticked(&h));
        both(&h)
    };
    // Another choice, which saves the settings.
    let theme = |h: &mut Harness<'static, App>| {
        let settings = &mut h.state_mut().settings;
        settings.dark = !settings.dark;
        settings.save().unwrap();
    };
    // Nothing can be made in this folder, which is a file.
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("on"), "").unwrap();
    let mut a = started(&dir);
    switches(&mut a);
    assert_eq!(both(&a), ON);
    assert_eq!(notices(&a, "will be off at the next start"), 2);
    std::fs::remove_file(own.join("on")).unwrap();
    theme(&mut a);
    assert_eq!(next(), OFF);

    let mut b = started(&dir);
    switches(&mut b);
    let mut c = started(&dir);
    assert_eq!((both(&b), both(&c)), (ON, ON));
    switches(&mut b);
    // Each window stays as it is, and the last click counts for the next one.
    assert_eq!((both(&b), both(&c), next()), (OFF, ON, OFF));
    std::fs::write(&file, "{").unwrap();
    assert_eq!(next(), OFF);
    theme(&mut c);
    assert_eq!(next(), OFF);
    std::fs::remove_file(&file).unwrap();
    theme(&mut c);
    assert_eq!(next(), OFF);

    switches(&mut b);
    read_only(&file, true);
    switches(&mut b);
    assert_eq!(next(), OFF);
    read_only(&file, false);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(windows)]
#[test]
fn an_off_that_cannot_be_kept_names_the_file_to_delete() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let _window = one_window();
    let _asked = Asked::new();
    let dir = folder("switches held");
    let mut h = started(&dir);
    let settings = h.state().settings.file.clone().unwrap();
    let file = settings.with_file_name("on").join("street-map");
    switches(&mut h);
    read_only(&file, true);
    switches(&mut h);
    assert_eq!((both(&h), both(&started(&dir))), (OFF, OFF));
    switches(&mut h);
    assert_eq!(notices(&h, "next start"), 0);
    let mut alone = std::fs::File::options();
    let held = alone.read(true).share_mode(1).open(&file).unwrap();
    switches(&mut h);
    let named = format!("delete the file {}", file.display());
    assert_eq!((both(&h), notices(&h, &named)), (OFF, 1));
    drop(held);
    assert_eq!(both(&started(&dir)), (true, false), "as it said");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The window that is ended in the next test, in a process of its own.
#[test]
fn a_window_is_ended_by_force_right_after_an_off() {
    let Some(dir) = std::env::var_os("DESKTOP_SWITCHES_TEST").map(PathBuf::from) else {
        return;
    };
    let _asked = Asked::new();
    let mut h = started(&dir);
    assert_eq!(both(&h), ON);
    switches(&mut h);
    std::fs::write(dir.join("ended"), "").unwrap();
    std::process::abort();
}

#[test]
fn an_off_counts_although_the_window_is_ended_while_the_settings_are_held() {
    let _window = one_window();
    let asked = Asked::new();
    let dir = folder("switches ended");
    let mut h = started(&dir);
    switches(&mut h);
    let settings = h.state().settings.file.clone().unwrap();
    drop(h);
    let mut lock = std::fs::File::options();
    let lock = lock.write(true).create(true).truncate(false);
    let lock = lock.open(settings.with_extension("lock")).unwrap();
    lock.lock().unwrap();
    let ended = "map_tests::a_window_is_ended_by_force_right_after_an_off";
    let ended = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", ended])
        .env("DESKTOP_SWITCHES_TEST", &dir)
        .status();
    assert!(!ended.unwrap().success() && dir.join("ended").exists());
    drop(lock);
    let (h, tiles) = asked.during(|| started(&dir));
    assert_eq!((tiles, both(&h)), (0, OFF));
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
    frames.of(&mut h, "reading layers", |a| a.map_job.is_some());
    let rasters = |a: &App| a.map.busy();
    frames.of(&mut h, "reading rasters", rasters);
    frames.count(&mut h, "drawing", 200);
    picture(&mut h, "stall");
    // The whole map is replaced.
    h.state_mut().open_project(Path::new(&prj), &ctx);
    frames.of(&mut h, "reloading", |a| a.opening.is_some());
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

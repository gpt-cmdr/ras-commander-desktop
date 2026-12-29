//! The map and its layers in the real window, without a screen.

use super::tests::*;
use super::*;
use egui_kittest::Harness;
use ras_gui_core::layers::Layers;
use ras_gui_core::mapper::{Class, Mapper, Pixels, Raster};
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

fn raster(name: &str, file: &Path, style: Style) -> Raster {
    Raster {
        name: name.into(),
        kind: "Terrain".into(),
        path: file.with_extension("hdf"),
        checked: false,
        crs: None,
        style,
        pixels: Ok(Pixels::Files(vec![file.into()])),
        note: None,
    }
}

/// A plan's cross section over a terrain and a land cover.
fn small_map(dir: &Path) -> (Layers, Mapper) {
    let (ground, cover) = (dir.join("ground.tif"), dir.join("cover.tif"));
    geotiff(&ground, 40);
    geotiff(&cover, 20);
    let line = [[405950.0, 1799950.0], [406150.0, 1800150.0]];
    let layers = Layers {
        layers: vec![line_layer("Cross sections", &line)],
        sources: vec!["ground.hdf".into()],
        ..Layers::default()
    };
    let class = |id: i64| Class {
        id,
        name: format!("Class {id}"),
        detail: String::new(),
        color: None,
    };
    let mapper = Mapper {
        crs: Some("EPSG:2965".into()),
        rasters: vec![
            raster(
                "Land cover",
                &cover,
                Style::Classes((0..10).map(class).collect()),
            ),
            raster("Ground", &ground, Style::Terrain { colors: Vec::new() }),
        ],
        ..Mapper::default()
    };
    (layers, mapper)
}

#[test]
fn rasters_are_read_away_from_the_windows_thread() {
    let _window = one_window();
    let dir = folder("rasters");
    let (layers, mapper) = small_map(&dir);
    let mut app = App::new(Settings::default());
    app.map.streets = false;
    let ctx = egui::Context::default();
    let made = map::make(layers, mapper, app.map.wish("", "ft")).unwrap();
    app.map.show("a.hdf".into(), made).unwrap();
    app.map.restore(&ctx);
    // The terrain is wanted, and it is another thread that reads it.
    assert!(app.map.pictures[1].on && app.map.pictures[1].busy());
    assert!(!app.map.layer_names().contains(&"Ground".to_owned()));
    app.map.show_picture(0, true, &ctx);
    assert!(app.map.pictures[0].busy());
    // One that is turned off again before it is read is not shown.
    app.map.show_picture(0, false, &ctx);
    app.map.land();
    let start = Instant::now();
    while app.map.busy() {
        assert!(start.elapsed() < Duration::from_secs(60), "timed out");
        std::thread::sleep(Duration::from_millis(5));
        app.map.logic(&ctx, None);
    }
    for p in &app.map.pictures {
        assert_eq!(p.problem, None, "{}", p.raster.name);
    }
    assert!(!app.map.pictures[0].on);
    assert_eq!(app.map.classes(&app.map.pictures[0]).len(), 10);
    assert_eq!(
        app.map.layer_names(),
        ["Cross sections", "Land cover", "Ground"],
        "the one on top first"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn reloading_keeps_what_was_chosen_for_the_map_and_another_project_does_not() {
    let project = |name: &str| Project {
        path: name.into(),
        title: name.into(),
        units: "English",
        plans: vec![],
        notes: vec![],
    };
    let dir = folder("reload");
    let ctx = egui::Context::default();
    let mut app = App::new(Settings {
        no_street_map: true,
        ..Settings::default()
    });
    let open = |app: &mut App, name: &str| {
        app.opened(Path::new(name), Ok((project(name), vec![])), &ctx);
        assert!(app.map.shown.is_none(), "another map is still there");
        let (layers, mapper) = small_map(&dir);
        let made = map::make(layers, mapper, app.map.wish(&app.crs, "ft")).unwrap();
        app.map.show("a.hdf".into(), made).unwrap();
        app.map.restore(&ctx);
    };
    let on = |app: &App| {
        let map = &app.map;
        assert!(!map.streets, "the street map came back by itself");
        (map.vectors[0].on, map.pictures[0].on, map.pictures[1].on)
    };
    open(&mut app, "a.prj");
    assert_eq!(on(&app), (true, false, true));
    app.map.show_vector(0, false).unwrap();
    app.map.show_picture(0, true, &ctx);
    app.map.show_picture(1, false, &ctx);
    app.crs = "EPSG:2965".into();
    open(&mut app, "a.prj");
    assert_eq!(on(&app), (false, true, false));
    assert_eq!(app.crs, "EPSG:2965");
    open(&mut app, "b.prj");
    assert_eq!(on(&app), (true, false, true));
    assert_eq!(app.crs, "");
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

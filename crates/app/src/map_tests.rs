//! The map and its layers in the real window, without a screen.

use super::tests::*;
use super::*;
use egui_kittest::Harness;
use std::time::Instant;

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
    println!("longest frame: {} ms", frames.longest);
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

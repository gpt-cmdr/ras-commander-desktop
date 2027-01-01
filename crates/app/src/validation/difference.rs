//! The only picture that can arrive belongs to the current row and time.
//! Dropping the receiver also stops a read when a plan or pair goes away.
use super::*;
use crate::map::{Place as Ground, STREETS_CREDIT, Streets, difference_png};
use rustgis_engine::{
    data::value::Value,
    geom::Coord,
    map::{Camera, Layer},
};
use v::{Kind, Quantity::*, State::*};

const COLORS: [Color32; 12] = [
    Color32::from_rgb(183, 189, 194),
    Color32::from_rgb(97, 183, 225),
    Color32::from_rgb(35, 126, 190),
    Color32::from_rgb(0, 68, 135),
    Color32::from_rgb(255, 186, 85),
    Color32::from_rgb(238, 124, 19),
    Color32::from_rgb(184, 72, 0),
    Color32::from_rgb(18, 139, 137),
    Color32::from_rgb(231, 223, 204),
    Color32::from_rgb(57, 53, 67),
    Color32::from_rgb(94, 82, 67),
    Color32::from_rgb(112, 166, 125),
];

fn largest(r: &Row) -> Option<&v::Largest> {
    match &r.numbers {
        Some(Numbers::Differences(d)) => d.largest.as_ref(),
        _ => None,
    }
}

fn mapped(r: &Row) -> bool {
    matches!(
        r.kind,
        Kind::Cells(_) | Kind::Faces(_) | Kind::CrossSections
    ) && r.quantity <= FloodedCells
        && r.numbers.is_some()
        && r.word != Some(v::Word::NotCompared)
}

fn shade(s: &v::Sample, edge: f64) -> usize {
    match s.state {
        Inside => 0,
        Lower | Higher => {
            let size = s.difference.unwrap().abs();
            let step = 1 + usize::from(size > edge / 3.) + usize::from(size > 2. * edge / 3.);
            step + if s.state == Higher { 3 } else { 0 }
        }
        WetInBoth => 7,
        OnlyFirst { .. } => 3,
        OnlySecond { .. } => 6,
        DryInBoth => 8,
        MissingFirst | MissingSecond | MissingBoth => 9,
        TooShallow => 10,
        WetInOne => 11,
    }
}

#[derive(Clone)]
struct Geometry {
    reader: v::MapReader,
    layer: Layer,
    omitted: usize,
}

struct Picture {
    geometry: Geometry,
    clicked: Option<Coord>,
    times: Vec<v::Moment>,
    frame: v::Frame,
    time: Option<v::Moment>,
    key: Vec<(usize, String)>,
    at: Option<usize>,
    jump: Option<[f64; 2]>,
    largest_missing: bool,
}

type Read = Result<Option<Picture>, v::Refused>;

/// A map without a place on the Earth, as the page shows it.
fn plain(unit: &str) -> Ground {
    Ground {
        unit: unit.into(),
        ..Default::default()
    }
}

/// The colours that stand before an entry of the key.
fn shades(k: usize, q: v::Quantity) -> [usize; 3] {
    match (k, q) {
        (_, FloodedCells) => [k; 3],
        (3, _) => [3, 2, 1],
        (6, _) => [4, 5, 6],
        _ => [k; 3],
    }
}

/// The picture of a report: the chosen row if it has a map, otherwise the highest water surface, and
/// without one the first row that has a map.
pub(super) fn drawn(
    c: &Arc<v::Comparison>,
    chosen: Option<usize>,
    streets: Option<&Streets>,
    stop: &AtomicBool,
    say: &dyn Fn(f64),
) -> Result<Option<v::report::Picture>, String> {
    let first = |cells: bool| {
        c.rows.iter().position(|r| {
            r.quantity == HighestWaterSurface
                && mapped(r)
                && matches!(r.kind, Kind::Cells(_)) == cells
        })
    };
    let row = chosen
        .filter(|&i| mapped(&c.rows[i]))
        .or_else(|| first(true))
        .or_else(|| first(false))
        .or_else(|| c.rows.iter().position(mapped))
        .ok_or("No row with a map was compared.")?;
    let mut streets = streets.cloned();
    let mut unplaced = None;
    if let Some(s) = &mut streets {
        // A result that states its own coordinate system is drawn with that, as on the map.
        if let Ok(Some(own)) = ras_gui_core::layers::system(&c.files[0].path)
            && let Ok(crs) = crate::map::on_the_ground(&own)
        {
            s.place.crs = crs;
        }
        if let Err(e) = s.place.system() {
            unplaced = Some(format!("The street map is left out: {e}."));
            streets = None;
        }
    }
    let ground = streets
        .as_ref()
        .map_or_else(|| plain(c.unit), |s| s.place.clone());
    let read = read(c.clone(), row, None, None, &ground, stop, say);
    let Some(p) = read.map_err(|e| e.reason)? else {
        return Ok(None);
    };
    let q = c.rows[row].quantity;
    let ring = match p.jump.filter(|_| p.at.is_some()) {
        Some(at) => shapes::on_map(&[vec![at; 2]], None, &ground)?
            .first()
            .and_then(|line| line.first().copied()),
        None => None,
    };
    let (png, with) = difference_png(p.geometry.layer, ring, streets.as_ref())?;
    let mut notes: Vec<_> = omitted(p.geometry.omitted, p.largest_missing)
        .into_iter()
        .collect();
    notes.extend(unplaced);
    if streets.is_some() && !with {
        notes.push("The street map could not be loaded.".into());
    }
    let color = |k: usize| {
        let [r, g, b, _] = COLORS[k].to_array();
        [r, g, b]
    };
    let mut key = Vec::new();
    for (k, what) in p.key {
        let mut colors = shades(k, q).map(color).to_vec();
        colors.dedup();
        key.push((colors, what));
    }
    Ok(Some(v::report::Picture {
        png,
        row,
        time: p.time,
        marked: ring.is_some(),
        key,
        notes,
        credit: with.then(|| STREETS_CREDIT.into()),
    }))
}

/// What the map says of cells that it can't draw.
fn omitted(number: usize, largest: bool) -> Option<String> {
    Some(match number {
        0 => return None,
        1 if largest => "The cell with the largest difference has no valid outline.".into(),
        1 => "1 cell has no valid outline in the file and isn't drawn.".into(),
        n if largest => format!(
            "{n} cells have no valid outline, including the one with the largest difference."
        ),
        n => format!("{n} cells have no valid outline in the file and aren't drawn."),
    })
}

fn read(
    c: Arc<v::Comparison>,
    index: usize,
    time: Option<v::Moment>,
    previous: Option<Geometry>,
    ground: &Ground,
    stop: &AtomicBool,
    say: &dyn Fn(f64),
) -> Read {
    let (mut reader, layer) = match previous {
        Some(g) => (g.reader, Some((g.layer, g.omitted))),
        None => (v::MapReader::new(c.clone()), None),
    };
    let r = &c.rows[index];
    let most = largest(r);
    let over = matches!(r.quantity, WaterSurface | Velocity);
    let mut times = Vec::new();
    let mut time = time;
    if over && time.is_none() {
        let Some(both) = reader.times(stop)? else {
            return Ok(None);
        };
        time = most
            .and_then(|l| l.times[0])
            .or_else(|| both.first().copied());
        times = both;
    }
    let Some(frame) = reader.frame(index, time, stop, &|p| say(p * 0.7))? else {
        return Ok(None);
    };
    let (mut layer, omitted) = if let Some(layer) = layer {
        layer
    } else {
        let Some(shapes) = reader.outlines(index, &frame, stop)? else {
            return Ok(None);
        };
        say(0.8);
        let cells = matches!(r.kind, Kind::Cells(_));
        let omitted = shapes
            .iter()
            .map(|mut parts| usize::from(parts.next().is_none()))
            .sum();
        let layer = shapes::differences(shapes, cells, ground, &COLORS);
        let layer = layer.map_err(|reason| v::Refused {
            reason,
            detail: None,
        })?;
        (layer, omitted)
    };
    say(0.9);
    let edge = most.map_or(0., |l| l.difference.abs());
    let mut used = [false; COLORS.len()];
    let mut values = Vec::with_capacity(frame.samples.len());
    for s in &frame.samples {
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let k = shade(s, edge);
        used[k] = true;
        values.push(Value::Int(k as i64));
    }
    layer
        .dataset
        .features
        .set_column(0, values)
        .map_err(|_| v::Refused {
            reason: "The places no longer match the map.".into(),
            detail: None,
        })?;
    let mut key = if r.quantity == FloodedCells {
        [
            (3, "First only".into()),
            (7, "Both".into()),
            (6, "Second only".into()),
        ]
        .into_iter()
        .filter(|(k, _)| used[*k])
        .collect()
    } else {
        let mut key = vec![(0, format!("±{} {}", decimal(frame.tolerance), frame.unit))];
        if matches!(&r.numbers, Some(Numbers::Differences(d)) if d.outside > 0) {
            let rounded = size(edge);
            let edge = if rounded.parse::<f64>().is_ok_and(|n| n > frame.tolerance) {
                rounded
            } else {
                decimal(edge)
            };
            key.insert(0, (3, format!("−{edge}")));
            key.push((6, format!("+{edge}")));
        }
        key
    };
    for (i, name) in [
        (8, "Dry"),
        (9, "Missing"),
        (10, "Too shallow"),
        (11, "Wet in one"),
    ] {
        if used[i] {
            key.push((i, name.into()));
        }
    }
    let mut jump = None;
    let mut largest_missing = false;
    let mut at = None;
    if let Some(l) = most
        && r.word != Some(v::Word::Identical)
        && (!over || time == l.times[0])
    {
        at = frame.samples.iter().position(|s| s.place == l.place);
        if at.is_some_and(|i| omitted == 0 || !layer.projected_extents()[i].is_empty()) {
            jump = reader.point(index, stop)?;
        } else {
            largest_missing = at.is_some();
            at = None;
        }
    }
    Ok(Some(Picture {
        geometry: Geometry {
            layer,
            reader,
            omitted,
        },
        clicked: None,
        times,
        frame,
        time,
        key,
        at,
        jump,
        largest_missing,
    }))
}

#[derive(Default)]
pub(super) struct Difference {
    pub(super) index: Option<usize>,
    #[cfg(test)]
    pub(super) paused: bool,
    job: Option<Job<Read>>,
    stop: Arc<AtomicBool>,
    percent: Arc<AtomicUsize>,
    error: Option<v::Refused>,
    pub(super) map: Option<Box<Map>>,
    picture: Option<Box<Picture>>,
    camera: Option<Camera>,
    times: Vec<v::Moment>,
    time: Option<v::Moment>,
    zoom: bool,
    pub(super) expanded: bool,
}

impl Drop for Difference {
    fn drop(&mut self) {
        self.cancel();
        self.map = None;
        if let Some(p) = self.picture.take() {
            std::thread::spawn(move || drop(p));
        }
    }
}

impl Difference {
    #[cfg(test)]
    pub(super) fn hold(&mut self) -> impl FnOnce() -> bool + use<> {
        let picture = self.picture.take().unwrap();
        self.map = None;
        let (tx, rx) = channel();
        self.job = Some(Job::Working(rx));
        move || tx.send(Ok(Some(*picture))).is_ok()
    }

    #[cfg(test)]
    pub(super) fn geometry(&self) -> std::sync::Weak<()> {
        self.picture
            .as_ref()
            .unwrap()
            .geometry
            .layer
            .dataset
            .features
            .geometry_key()
    }

    pub(super) fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub(super) fn progress(&self) -> Option<String> {
        self.job
            .as_ref()
            .map(|_| format!("Reading map  {}%", self.percent.load(Ordering::Relaxed)))
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) -> bool {
        #[cfg(test)]
        if self.paused {
            return false;
        }
        let Some(job) = &mut self.job else {
            return false;
        };
        ctx.request_repaint_after(Duration::from_millis(80));
        job.poll_or(|| {
            Err(v::Refused {
                reason: "Map reading interrupted.".into(),
                detail: None,
            })
        });
        if let Some(Job::Ready(answer)) = self.job.take_if(|j| j.ready().is_some()) {
            if self.stop.load(Ordering::Relaxed) {
                if let Some(p) = &self.picture {
                    self.time = p.time;
                }
                return false;
            }
            match answer {
                Ok(Some(mut p)) => {
                    if !p.times.is_empty() {
                        self.times = std::mem::take(&mut p.times);
                    }
                    self.time = p.time;
                    if let Some(map) = self.map.take() {
                        self.camera = Some(map.camera());
                        if let Some(old) = &self.picture
                            && old.clicked.is_some()
                            && let Some(i) = old.at
                            && p.frame
                                .samples
                                .get(i)
                                .is_some_and(|s| s.place == old.frame.samples[i].place)
                        {
                            p.clicked = old.clicked;
                            p.at = Some(i);
                        }
                    }
                    if let Some(old) = self.picture.replace(Box::new(p)) {
                        std::thread::spawn(move || drop(old));
                    }
                }
                Err(e) => {
                    let old = e.reason.starts_with("Out of date.");
                    self.error = Some(e);
                    self.map = None;
                    self.picture = None;
                    return old;
                }
                Ok(None) => (),
            }
        }
        false
    }

    pub(super) fn select(&mut self, c: &v::Comparison, i: usize, small: bool) {
        *self = Self::default();
        self.index = Some(i);
        self.zoom = true;
        self.expanded = small && mapped(&c.rows[i]);
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        c: &Arc<v::Comparison>,
        i: usize,
        time: Option<v::Moment>,
    ) {
        self.cancel();
        self.time = time;
        self.stop = Arc::default();
        self.percent = Arc::default();
        self.error = None;
        let (cancel, percent, c) = (self.stop.clone(), self.percent.clone(), c.clone());
        let cache = self.picture.as_ref().map(|p| p.geometry.clone());
        self.job = Some(Job::start(ctx, move || {
            let result = read(c.clone(), i, time, cache, &plain(c.unit), &cancel, &|p| {
                percent.store((100. * p) as usize, Ordering::Relaxed)
            });
            if result
                .as_ref()
                .is_err_and(|e| e.reason.starts_with("Out of date."))
            {
                for f in &c.files {
                    check_folder(&f.path).map_err(|e| v::Refused {
                        reason: "The results folder is unavailable. The map can't be read.".into(),
                        ..e
                    })?;
                }
            }
            result
        }));
    }

    pub(super) fn panel(&mut self, ui: &mut Ui, c: &Arc<v::Comparison>, small: bool) {
        let Some(i) = self.index.or_else(|| c.rows.iter().position(mapped)) else {
            ui.weak("No rows to map.");
            return;
        };
        self.index = Some(i);
        let r = &c.rows[i];
        let mut time = self.time;
        let h = ui.available_height();
        let id = if small {
            "difference_small"
        } else {
            "difference"
        };
        let panel = egui::Panel::top(id).frame(egui::Frame::NONE);
        let panel = if small {
            panel.resizable(false).exact_size(h)
        } else {
            panel
                .resizable(true)
                .min_size(210.)
                .default_size(h * 0.4)
                .max_size(h - 155.)
        };
        panel.show(ui, |ui| {
            ui.take_available_height();
            look::dense(ui);
            if !mapped(r) {
                ui.label(
                    if r.numbers.is_none() || r.word == Some(v::Word::NotCompared) {
                        format!("{} · Not compared.", r.quantity)
                    } else if r.quantity == VolumeError {
                        "Volume error has no single place.".into()
                    } else {
                        format!("{} · No map for this row.", r.quantity)
                    },
                );
                return;
            }
            ui.horizontal_wrapped(|ui| {
                let full = ui
                    .add_enabled(self.picture.is_some(), egui::Button::new("Full extent"))
                    .clicked();
                if full
                    && let Some(map) = &mut self.map
                    && let Err(e) = map.zoom_full()
                {
                    map.notes.push(e);
                }
                let what = match r.quantity {
                    HighestWaterSurface | WaterSurface => "Water surface",
                    HighestVelocity | Velocity => "Velocity",
                    _ => "Flooded",
                };
                ui.strong(format!("{what} · {}", r.kind));
                if let Some(t) = time {
                    let mut j = self.times.binary_search(&t).unwrap();
                    // Reserve the same space throughout a drag.
                    let label = if self.job.is_some() {
                        format!("Reading {t}")
                    } else {
                        t.to_string()
                    };
                    ui.add_sized(
                        [155., ui.spacing().interact_size.y],
                        egui::Label::new(label),
                    );
                    let width = (ui.available_size_before_wrap().x - 4.).max(100.);
                    ui.scope_builder(
                        egui::UiBuilder::new().scope_id(egui::Id::unique("validation_output_time")),
                        |ui| {
                            ui.spacing_mut().slider_width = width;
                            let slider = egui::Slider::new(&mut j, 0..=self.times.len() - 1)
                                .show_value(false);
                            let response = ui.add(slider).accessible_name("Output time");
                            // egui locks arrows only after a full frame with focus.
                            if response.has_focus()
                                && ui.input(|i| {
                                    i.key_pressed(egui::Key::ArrowLeft)
                                        || i.key_pressed(egui::Key::ArrowRight)
                                })
                            {
                                ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
                            }
                            if response.changed() {
                                time = Some(self.times[j]);
                            }
                        },
                    );
                } else if !matches!(r.quantity, WaterSurface | Velocity) {
                    ui.label("Highest");
                    if let Some(l) = largest(r)
                        && let Some(p) = &self.picture
                        && p.at.is_some_and(|a| p.frame.samples[a].place == l.place)
                    {
                        ui.label(when(l.times, ["First", "Second"]));
                    }
                }
            });
            let Some(p) = self.picture.as_mut() else {
                if let Some(e) = &self.error {
                    ui.label(&e.reason);
                    if let Some(detail) = &e.detail {
                        ui.collapsing("Details", |ui| ui.label(detail));
                    }
                }
                if self.job.is_some() {
                    ui.label("Reading map…");
                } else if (!self.stop.load(Ordering::Relaxed) && self.error.is_none())
                    || ui.button("Read map").clicked()
                {
                    self.start(ui.ctx(), c, i, time);
                }
                return;
            };
            let layer = &p.geometry.layer;
            let map = self.map.get_or_insert_with(|| {
                let mut m = Box::new(Map::difference(layer.clone(), c.unit, self.camera, p.jump));
                m.pin = p.clicked.or(m.pin);
                m
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(if r.quantity == HighestVelocity {
                    "Second minus first · sizes"
                } else if r.quantity == FloodedCells {
                    "Flooded"
                } else {
                    "Second minus first"
                });
                for (k, label) in &p.key {
                    let shades = shades(*k, r.quantity);
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(21., 12.), egui::Sense::hover());
                    for (i, shade) in shades.iter().enumerate() {
                        let min = rect.min + egui::vec2(7. * i as f32, 0.);
                        let swatch = egui::Rect::from_min_size(min, egui::vec2(7., 12.));
                        ui.painter().rect_filled(swatch, 0., COLORS[*shade]);
                    }
                    ui.label(label);
                }

                if let Some(d) = p.frame.wet_depth {
                    ui.label(format!("Wet above {} {}", decimal(d), c.unit));
                }
            });
            if let Some(text) = omitted(p.geometry.omitted, p.largest_missing) {
                ui.label(text);
            }
            ui.horizontal_wrapped(|ui| {
                if let Some(shown) = p.time {
                    ui.set_min_height(ui.spacing().interact_size.y);
                    if self.job.is_some() {
                        ui.label(shown.to_string());
                    }
                }
                if let Some(at) = p.at {
                    let s = &p.frame.samples[at];
                    let unit = p.frame.unit;
                    let value = |x| {
                        if s.difference.is_some() {
                            decimal(x)
                        } else {
                            format!("{} {unit}", decimal(x))
                        }
                    };
                    let [a, b] = s.values.map(|v| v.map_or_else(|| "missing".into(), value));
                    let delta = match s.state {
                        Inside | Higher | Lower => {
                            format!(
                                "Δ {}",
                                delta(s.difference.unwrap(), p.frame.tolerance, unit)
                            )
                        }
                        MissingFirst | MissingSecond | MissingBoth => "Missing".into(),
                        OnlyFirst { .. } => "First only".into(),
                        OnlySecond { .. } => "Second only".into(),
                        WetInBoth => "Wet in both".into(),
                        DryInBoth => "Dry".into(),
                        TooShallow => "Too shallow".into(),
                        WetInOne => "Wet in one".into(),
                    };
                    ui.label(format!(
                        "{} · First {a} · Second {b} · {delta}",
                        place(r, &s.place)
                    ));
                }
            });
            for e in &map.notes {
                ui.label(e);
            }
            map.logic(ui.ctx(), None);
            let jump = p.at.filter(|_| self.zoom).map(|i| (layer, i));
            if let Some(at) = map.difference_view(ui, jump) {
                p.at = Some(at);
                p.clicked = map.pin;
                ui.ctx().request_repaint();
            } else if map.pin.is_none() {
                p.at = None;
                p.clicked = None;
            }
        });
        if time != self.time {
            self.zoom = false;
            self.start(ui.ctx(), c, i, time);
        }
    }
}

#[test]
fn difference_map_auxiliary_states_are_separate() {
    // Luminance after complete red and green deficiency (Machado, 2009).
    for weights in [[0.114, 0.783, 0.103], [0.278, 0.667, 0.055]] {
        let light = |k: usize| {
            let [r, g, b, _] = egui::Rgba::from(COLORS[k]).to_array();
            116. * (r * weights[0] + g * weights[1] + b * weights[2]).cbrt() - 16.
        };
        for (a, b) in [(10, 11), (2, 10), (2, 11)] {
            assert!((light(a) - light(b)).abs() >= 10.);
        }
    }
}

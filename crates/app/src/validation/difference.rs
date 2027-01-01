//! The only picture that can arrive belongs to the current row and time.
//! Dropping the receiver also stops a read when a plan or pair goes away.
use super::*;
use rustgis_engine::{
    data::value::Value,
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
    Color32::from_rgb(150, 117, 178),
    Color32::from_rgb(215, 107, 170),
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

struct Picture {
    reader: v::MapReader,
    layer: Layer,
    times: Vec<v::Moment>,
    frame: v::Frame,
    time: Option<v::Moment>,
    key: Vec<(usize, String)>,
    at: Option<usize>,
    jump: Option<[f64; 2]>,
}

type Read = Result<Option<Picture>, v::Refused>;

fn read(
    c: Arc<v::Comparison>,
    index: usize,
    time: Option<v::Moment>,
    previous: Option<(v::MapReader, Layer)>,
    stop: &AtomicBool,
    say: &dyn Fn(f64),
) -> Read {
    let (mut reader, layer) = match previous {
        Some((reader, layer)) => (reader, Some(layer)),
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
    let mut layer = if let Some(layer) = layer {
        layer
    } else {
        let Some(shapes) = reader.outlines(index, &frame, stop)? else {
            return Ok(None);
        };
        say(0.8);
        let cells = matches!(r.kind, Kind::Cells(_));
        shapes::differences(shapes, cells, c.unit == "ft", &COLORS)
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
        vec![
            (3, "First only".into()),
            (7, "Both".into()),
            (6, "Second only".into()),
        ]
    } else {
        let mut key = vec![(0, format!("±{} {}", decimal(frame.tolerance), frame.unit))];
        if used[1..7].contains(&true) || edge > frame.tolerance {
            key.insert(0, (3, format!("−{}", size(edge))));
            key.push((6, format!("+{}", size(edge))));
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
    let mut at = None;
    if let Some(l) = most
        && r.word != Some(v::Word::Identical)
        && (!over || time == l.times[0])
    {
        jump = reader.point(index, stop)?;
        at = frame.samples.iter().position(|s| s.place == l.place);
    }
    Ok(Some(Picture {
        layer,
        reader,
        times,
        frame,
        time,
        key,
        at,
        jump,
    }))
}

#[derive(Default)]
pub(super) struct Difference {
    pub(super) index: Option<usize>,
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

    pub(super) fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub(super) fn progress(&self) -> Option<String> {
        self.job
            .as_ref()
            .map(|_| format!("Reading map  {}%", self.percent.load(Ordering::Relaxed)))
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) -> bool {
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
                return false;
            }
            match answer {
                Ok(Some(mut p)) => {
                    if !p.times.is_empty() {
                        self.times = std::mem::take(&mut p.times);
                    }
                    self.time = p.time;
                    self.picture = Some(Box::new(p));
                }
                Err(e) => {
                    let old = e.reason.starts_with("Out of date.");
                    self.error = Some(e);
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
        if let Some(m) = self.map.take() {
            self.camera = Some(m.camera());
        }
        let cache = self.picture.take().map(|p| (p.reader, p.layer));
        self.job = Some(Job::start(ctx, move || {
            read(c, i, time, cache, &cancel, &|p| {
                percent.store((100. * p) as usize, Ordering::Relaxed)
            })
        }));
    }

    pub(super) fn panel(&mut self, ui: &mut Ui, c: &Arc<v::Comparison>, small: bool) {
        let Some(i) = self.index.or_else(|| c.rows.iter().position(mapped)) else {
            ui.weak("No rows to map.");
            return;
        };
        self.index = Some(i);
        let r = &c.rows[i];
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
        let compact = small || self.picture.is_none();
        let mut time = self.time;
        let mut draw = |ui: &mut Ui| {
            look::dense(ui);
            ui.horizontal_wrapped(|ui| {
                let full = ui
                    .add_enabled(self.picture.is_some(), egui::Button::new("Full extent"))
                    .clicked();
                if full && let (Some(map), Some(p)) = (&mut self.map, &mut self.picture) {
                    p.at = None;
                    map.pin = None;
                    if let Err(e) = map.zoom_full() {
                        map.notes.push(e);
                    }
                }
                let what = match r.quantity {
                    HighestWaterSurface | WaterSurface => "Water surface",
                    HighestVelocity | Velocity => "Velocity",
                    _ => "Flooded",
                };
                ui.strong(format!("{what} · {}", r.kind));
                if let Some(t) = time {
                    let mut j = self.times.binary_search(&t).unwrap();
                    ui.label(t.to_string());
                    let slider =
                        egui::Slider::new(&mut j, 0..=self.times.len() - 1).show_value(false);
                    if ui.add(slider).accessible_name("Output time").changed() {
                        time = Some(self.times[j]);
                    }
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
            if time != self.time {
                return;
            }
            let Some(p) = self.picture.as_mut() else {
                if let Some(e) = &self.error {
                    ui.label(&e.reason);
                    if let Some(detail) = &e.detail {
                        ui.collapsing("Details", |ui| ui.label(detail));
                    }
                }
                if self.job.is_some() {
                    ui.spinner();
                } else if (!self.stop.load(Ordering::Relaxed) && self.error.is_none())
                    || ui.button("Read map").clicked()
                {
                    self.start(ui.ctx(), c, i, time);
                }
                return;
            };
            let layer = &p.layer;
            let map = self.map.get_or_insert_with(|| {
                Box::new(Map::difference(layer.clone(), c.unit, self.camera, p.jump))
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
                    let shades = match (*k, r.quantity) {
                        (_, FloodedCells) => [*k; 3],
                        (3, _) => [3, 2, 1],
                        (6, _) => [4, 5, 6],
                        _ => [*k; 3],
                    };
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(21., 12.), egui::Sense::hover());
                    for (i, shade) in shades.iter().enumerate() {
                        let min = rect.min + egui::vec2(7. * i as f32, 0.);
                        let swatch = egui::Rect::from_min_size(min, egui::vec2(7., 12.));
                        ui.painter().rect_filled(swatch, 0., COLORS[*shade]);
                    }
                    ui.label(label);
                }
                if r.quantity == FloodedCells {
                    ui.label(format!("±{} {}", decimal(p.frame.tolerance), p.frame.unit));
                }
                if let Some(d) = p.frame.wet_depth {
                    ui.label(format!("Wet above {} {}", decimal(d), c.unit));
                }
            });
            if let Some(at) = p.at {
                let s = &p.frame.samples[at];
                let [a, b] = s
                    .values
                    .map(|v| v.map_or_else(|| "missing".into(), decimal));
                let unit = p.frame.unit;
                let delta = match s.state {
                    Inside | Higher | Lower => {
                        format!("Δ {} {unit}", decimal(s.difference.unwrap()))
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
            for e in &map.notes {
                ui.label(e);
            }
            map.logic(ui.ctx(), None);
            if let Some(at) = map.difference_view(ui, self.zoom) {
                p.at = Some(at);
                ui.ctx().request_repaint();
            }
        };
        if compact {
            draw(ui);
        } else {
            let h = ui.available_height();
            egui::Panel::top("difference")
                .resizable(true)
                .min_size(210.)
                .default_size(h * 0.5)
                .max_size(h - 155.)
                .frame(egui::Frame::NONE)
                .show(ui, draw);
        }
        if time != self.time {
            self.zoom = false;
            self.start(ui.ctx(), c, i, time);
        }
    }
}

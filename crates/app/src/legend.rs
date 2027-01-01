//! RAS Mapper's colours, and the legend that says what they mean.

use eframe::egui::{self, Color32, Popup, PopupCloseBehavior, RichText, Ui};
use ras_gui_core::mapper::{Color, Colors};
use rustgis_engine::map::{Marker, Renderer, Rgba, Symbol};
use std::collections::{BTreeMap, BTreeSet};

/// RAS Mapper's own colours, for a project without any. The values are in feet, and in feet per
/// second.
const DEPTH: [(f64, Color); 2] = [(0.0, [0, 255, 255, 255]), (15.0, [0, 0, 139, 255])];
const VELOCITY: [(f64, Color); 7] = [
    (0.0, [0, 0, 139, 255]),
    (2.0, [0, 0, 255, 255]),
    (4.0, [144, 238, 144, 255]),
    (6.0, [255, 255, 0, 255]),
    (8.0, [255, 165, 0, 255]),
    (10.0, [255, 69, 0, 255]),
    (15.0, [139, 0, 0, 255]),
];
/// Those of a water surface and of a terrain go over the range of the data.
const WSE: [(f64, Color); 7] = [
    (0.0, [127, 255, 0, 255]),
    (1.0, [0, 128, 0, 255]),
    (2.0, [255, 255, 0, 255]),
    (3.0, [255, 165, 0, 255]),
    (4.0, [255, 0, 0, 255]),
    (5.0, [255, 192, 203, 255]),
    (6.0, [255, 0, 255, 255]),
];
pub const TERRAIN: [(f64, Color); 8] = [
    (0.0, [102, 205, 170, 255]),
    (1.0, [255, 255, 0, 255]),
    (2.0, [0, 128, 0, 255]),
    (3.0, [255, 165, 0, 255]),
    (4.0, [139, 0, 0, 255]),
    (5.0, [165, 42, 42, 255]),
    (6.0, [128, 128, 128, 255]),
    (7.0, [255, 250, 250, 255]),
];

/// What a layer's colours mean.
#[derive(Clone)]
pub enum Legend {
    Ramp(Colors),
    Classes(Vec<(Color32, String)>),
}

/// The colours of one of a plan's maps. Every plan and run is drawn with the same ones, so that
/// two can be compared.
pub struct Ramp {
    colors: Colors,
    /// The range of the first results that were shown, for colours that go over the data.
    data: Option<(f64, f64)>,
    pub stretched: bool,
    /// The range the user has chosen.
    pub chosen: Option<(f64, f64)>,
}

impl Ramp {
    /// Those of [`ras_gui_core::layers::MAPS`] in a project that has none of its own.
    pub fn defaults(metric: bool) -> [Self; 3] {
        let ramp = |colors: &[(f64, Color)], factor: f64, stretched| Self {
            colors: colors.iter().map(|(v, c)| (v * factor, *c)).collect(),
            data: None,
            stretched,
            chosen: None,
        };
        // 15 ft is about 5 m.
        let factor = if metric { 1.0 / 3.0 } else { 1.0 };
        [
            ramp(&DEPTH, factor, false),
            ramp(&VELOCITY, factor, false),
            ramp(&WSE, 1.0, true),
        ]
    }

    /// Takes RAS Mapper's colours for this project.
    pub fn set(&mut self, colors: Colors, stretched: bool) {
        if colors
            .first()
            .zip(colors.last())
            .is_some_and(|(a, b)| a.0 < b.0)
        {
            (self.colors, self.stretched) = (colors, stretched);
        }
    }

    /// Takes the range of the data on the map, unless it has one from earlier results.
    pub fn fit(&mut self, (low, high): (f64, f64)) {
        if self.stretched && self.data.is_none() {
            self.data = Some((low.floor(), high.ceil().max(low.floor() + 1.0)));
        }
    }

    pub fn range(&self) -> (f64, f64) {
        let own = (self.colors[0].0, self.colors[self.colors.len() - 1].0);
        self.chosen.or(self.data).unwrap_or(own)
    }

    pub fn stops(&self) -> Colors {
        over(&self.colors, self.range())
    }
}

/// The same colours over another range.
pub fn over(colors: &[(f64, Color)], (low, high): (f64, f64)) -> Colors {
    let (first, last) = (colors[0].0, colors[colors.len() - 1].0);
    let place = |v: f64| low + (v - first) / (last - first) * (high - low);
    colors.iter().map(|(v, c)| (place(*v), *c)).collect()
}

fn between(a: Color, b: Color, t: f64) -> Color {
    let mix = |i: usize| (f64::from(a[i]) + (f64::from(b[i]) - f64::from(a[i])) * t).round() as u8;
    [mix(0), mix(1), mix(2), mix(3)]
}

/// `n` steps between each two colours: the value where each step ends, and the colour it has at
/// `t` of its way.
fn steps(stops: &[(f64, Color)], n: usize, t: f64) -> Colors {
    let pairs = stops
        .windows(2)
        .flat_map(|p| (0..n).map(move |i| (p[0], p[1], i)));
    let step = |(a, b, i): ((f64, Color), (f64, Color), usize)| {
        let part = |x: f64| x / n as f64;
        let value = a.0 + (b.0 - a.0) * part(i as f64 + 1.0);
        (value, between(a.1, b.1, part(i as f64 + t)))
    };
    pairs.map(step).collect()
}

/// RustGIS colours a layer of shapes in classes. With this many they look like one ramp.
const CLASSES: usize = 60;
/// Pixels. A cell's edge covers only parts of pixels, and lets what is below it through. Without an
/// outline of its own colour, a mesh of small cells looks paler than the legend.
const OUTLINE: f32 = 1.0;

pub fn classes_for(stops: &Colors) -> Colors {
    steps(stops, CLASSES.div_ceil(stops.len() - 1), 0.5)
}

/// Draws a layer's `field` in these colours. Values above the last have its colour too.
pub fn renderer(field: &str, stops: &Colors) -> Renderer {
    classified(field, stops[0].0, &classes_for(stops), OUTLINE)
}

pub fn classified(field: &str, min: f64, classes: &Colors, stroke_width: f32) -> Renderer {
    let symbol = |(_, c): &(f64, Color)| Symbol {
        fill: Rgba(*c),
        stroke: Rgba(*c),
        stroke_width,
        size: 0.0,
        marker: Marker::Circle,
    };
    Renderer::Graduated {
        field: field.into(),
        symbols: classes.iter().map(symbol).collect(),
        breaks: classes.iter().map(|c| c.0).collect(),
        ramp: Default::default(),
        method: Default::default(),
        min,
        classes: classes.len(),
        class_labels: BTreeMap::new(),
        class_strokes: BTreeMap::new(),
        class_fills: BTreeMap::new(),
        off: BTreeSet::new(),
    }
}

/// The colours a legend has a value beside: at least six.
pub fn labelled(stops: &Colors) -> Colors {
    let mut out = vec![stops[0]];
    out.extend(steps(stops, 5_usize.div_ceil(stops.len() - 1), 1.0));
    out
}

/// A value with as many digits as the legend's range needs.
pub fn number(v: f64, stops: &Colors) -> String {
    let range = stops[stops.len() - 1].0 - stops[0].0;
    let digits = match range {
        r if r >= 100.0 => 0,
        r if r >= 10.0 => 1,
        _ => 2,
    };
    // Without a minus sign on a zero.
    let text = format!("{v:.digits$}");
    if text.trim_start_matches(['-', '0', '.']).is_empty() {
        text.trim_start_matches('-').into()
    } else {
        text
    }
}

/// Points.
const STEP: f32 = 18.0;
const BAR: f32 = 18.0;

/// The ramp from its highest value down, as RAS Mapper shows it: the values one below the other
/// at the same distance, however far apart they are. The colours are as opaque as on the map.
pub fn ramp(ui: &mut Ui, stops: &Colors, opacity: f32) {
    let mut rows = labelled(stops);
    rows.reverse();
    let font = egui::TextStyle::Small.resolve(ui.style());
    let color = ui.visuals().text_color();
    let texts: Vec<_> = rows
        .iter()
        .map(|(v, _)| {
            let text = number(*v, stops);
            ui.painter().layout_no_wrap(text, font.clone(), color)
        })
        .collect();
    let wide = texts.iter().map(|t| t.size().x).fold(0.0, f32::max);
    let size = egui::vec2(BAR + 8.0 + wide, STEP * rows.len() as f32);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let mut mesh = egui::Mesh::default();
    for (i, ((_, [r, g, b, a]), text)) in rows.iter().zip(texts).enumerate() {
        let y = rect.top() + STEP * (i as f32 + 0.5);
        for x in [rect.left(), rect.left() + BAR] {
            let color = Color32::from_rgba_unmultiplied(*r, *g, *b, *a);
            mesh.colored_vertex(egui::pos2(x, y), color.gamma_multiply(opacity));
        }
        if i > 0 {
            let at = 2 * i as u32;
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at, at + 1);
        }
        let beside = egui::pos2(rect.left() + BAR + 8.0, y - text.size().y / 2.0);
        ui.painter().galley(beside, text, color);
    }
    ui.painter().add(mesh);
    let ends = format!(
        "from {} to {}",
        number(stops[0].0, stops),
        number(stops[stops.len() - 1].0, stops)
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Colours {ends}"))
    });
}

/// Lets the user choose the range of a ramp. `Some(None)` takes the choice back.
pub fn range(ui: &mut Ui, ramp: &Ramp) -> Option<Option<(f64, f64)>> {
    let button = ui.small_button("Range…").on_hover_text(
        "The values that the colours go over. Every plan and run is drawn with the same ones, so \
         that you can compare them.",
    );
    let mut out = None;
    let popup = Popup::menu(&button).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    popup.show(|ui| {
        let (mut low, mut high) = ramp.range();
        let speed = (high - low) / 200.0;
        let mut changed = false;
        for (name, value) in [("Highest", &mut high), ("Lowest", &mut low)] {
            ui.horizontal(|ui| {
                let label = ui.label(name);
                let value = egui::DragValue::new(value).speed(speed).max_decimals(2);
                changed |= ui.add(value).labelled_by(label.id).changed();
            });
        }
        if changed && low < high {
            out = Some(Some((low, high)));
        }
        if ui
            .add_enabled(ramp.chosen.is_some(), egui::Button::new("Reset"))
            .clicked()
        {
            out = Some(None);
        }
    });
    out
}

pub fn classes(ui: &mut Ui, classes: &[(Color32, String)], opacity: f32) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        for (color, text) in classes {
            ui.horizontal(|ui| {
                color_box(ui, color.gamma_multiply(opacity));
                ui.label(RichText::new(text).small());
            });
        }
    });
}

fn color_box(ui: &mut Ui, color: Color32) {
    let size = egui::vec2(14.0, 14.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter()
        .rect_stroke(rect, 2.0, line, egui::StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_ramp_serves_every_plan() {
        let [mut depth, _, mut wse] = Ramp::defaults(false);
        // Depths have fixed values. What the data holds does not change them.
        depth.fit((0.0, 40.0));
        assert_eq!(depth.range(), (0.0, 15.0));
        assert_eq!(depth.stops(), DEPTH);
        // A water surface takes the range of the first results, and keeps it for the next.
        wse.fit((931.4, 948.2));
        wse.fit((900.0, 1000.0));
        assert_eq!(wse.range(), (931.0, 949.0));
        assert_eq!(wse.stops()[3], (940.0, WSE[3].1));
        wse.chosen = Some((930.0, 960.0));
        assert_eq!(wse.stops()[3].0, 945.0);
        wse.chosen = None;
        assert_eq!(wse.range(), (931.0, 949.0));
    }

    #[test]
    fn classes_follow_the_ramp() {
        let Renderer::Graduated {
            breaks, symbols, ..
        } = renderer("max_depth", &DEPTH.into())
        else {
            panic!("not in classes");
        };
        assert_eq!((breaks.len(), symbols.len()), (CLASSES, CLASSES));
        assert_eq!((breaks[0], breaks[CLASSES - 1]), (0.25, 15.0));
        assert_eq!(symbols[0].fill.0, [0, 253, 254, 255]);
        assert_eq!(symbols[CLASSES - 1].fill.0, [0, 2, 140, 255]);
        // Colours that are not evenly spaced keep their own values.
        let Renderer::Graduated { breaks, .. } = renderer("max_velocity", &VELOCITY.into()) else {
            panic!("not in classes");
        };
        for (value, _) in &VELOCITY[1..] {
            assert!(breaks.contains(value), "{value}");
        }
    }

    #[test]
    fn a_legend_has_round_values_between_two_colours() {
        let values = |stops: &Colors| -> Vec<String> {
            let rows = labelled(stops);
            rows.iter().map(|(v, _)| number(*v, stops)).collect()
        };
        assert_eq!(
            values(&DEPTH.into()),
            ["0.0", "3.0", "6.0", "9.0", "12.0", "15.0"]
        );
        assert_eq!(values(&VELOCITY.into()).len(), 7, "one for each colour");
        assert_eq!(number(-0.001, &DEPTH.into()), "0.0");
        assert_eq!(number(-2.0, &DEPTH.into()), "-2.0");
    }
}

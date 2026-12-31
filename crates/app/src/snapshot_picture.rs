//! CPU drawing in model coordinates. No renderer, tile source, camera or font cache of the window.
use crate::legend::{self, Ramp};
use ab_glyph::{Font, FontRef, ScaleFont, point};
use ras_gui_core::{
    layers::LayerKind,
    snapshots::{Facts, Map},
};
use tiny_skia::{Color, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

type Ink = [u8; 4];
const NAVY: Ink = [14, 45, 66, 255];
const DIM: Ink = [54, 80, 98, 255];
const PAPER: Ink = [255, 255, 255, 255];
const GREY: Ink = [226, 232, 236, 255];
const TEAL: Ink = [0, 111, 114, 255];
const RED: Ink = [166, 45, 24, 255];
const GOLD: Ink = [255, 221, 145, 255];

struct Page {
    pic: Pixmap,
    font: FontRef<'static>,
}
fn paint([r, g, b, a]: Ink) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(r, g, b, a);
    p
}
impl Page {
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Ink) {
        if let Some(rect) = Rect::from_xywh(x, y, w, h) {
            self.pic
                .fill_rect(rect, &paint(c), Transform::identity(), None);
        }
    }
    fn width(&self, s: &str, size: f32) -> f32 {
        let font = self.font.as_scaled(size);
        s.chars().map(|c| font.h_advance(font.glyph_id(c))).sum()
    }
    fn line(&mut self, x: i32, y: i32, s: &str, size: f32, c: Ink) {
        let mut text = s.to_owned();
        if self.width(s, size) > 770.0 - x as f32 {
            while !text.is_empty() && self.width(&text, size) > 730.0 - x as f32 {
                text.pop();
            }
            text.push('…');
        }
        let font = self.font.as_scaled(size);
        let mut pen = x as f32;
        let height = self.pic.height() as i32;
        for ch in text.chars() {
            let id = font.glyph_id(ch);
            let glyph = id.with_scale_and_position(size, point(pen, y as f32));
            pen += font.h_advance(id);
            if let Some(outline) = font.outline_glyph(glyph) {
                let start = outline.px_bounds().min;
                outline.draw(|dx, dy, a| {
                    let (col, row) = (start.x as i32 + dx as i32, start.y as i32 + dy as i32);
                    if !(0..800).contains(&col) || !(0..height).contains(&row) {
                        return;
                    }
                    let i = ((row * 800 + col) * 4) as usize;
                    for (dest, src) in self.pic.data_mut()[i..i + 3].iter_mut().zip(c) {
                        *dest = (*dest as f32 * (1. - a) + src as f32 * a).round() as u8;
                    }
                });
            }
        }
    }
    fn paragraph(&mut self, mut y: i32, s: &str, c: Ink, lines: usize) -> i32 {
        let mut rest = s.trim();
        for i in 0..lines {
            if rest.is_empty() {
                break;
            }
            let mut n = 0;
            for (at, ch) in rest.char_indices() {
                if self.width(&rest[..at], 35.) > 707. {
                    break;
                }
                n = at + ch.len_utf8();
            }
            if n < rest.len() && i + 1 < lines {
                n = rest[..n].rfind(' ').unwrap_or(n);
            }
            if i + 1 == lines {
                n = rest.len();
            }
            self.line(36, y, &rest[..n], 35., c);
            rest = rest[n..].trim_start();
            y += 42;
        }
        y
    }
    fn model(&mut self, map: &Map) -> Result<(), String> {
        let f = &map.facts;
        let classes = legend::classes_for(&f.legend);
        let color = |v: f64| {
            let i = classes.partition_point(|(stop, _)| *stop < v);
            classes[i.min(classes.len() - 1)].1
        };
        let mut panel = Pixmap::new(720, 600).ok_or("The map could not be drawn.")?;
        panel.fill(Color::WHITE);
        let xy = |[x, y]: [f64; 2]| {
            (
                (360. + (x - f.centre[0]) * f.scale) as f32,
                (300. - (y - f.centre[1]) * f.scale) as f32,
            )
        };
        // Sample the polygon at pixel centres. Stroking every cell both hides small
        // cells under their neighbours and costs millions of path allocations.
        let mut crossings = Vec::new();
        let mut draw = |points: &[[f64; 2]], ink: Ink, width: f32, fill: bool| {
            let Some((&p, rest)) = points.split_first() else {
                return;
            };
            if fill {
                let mut low = 600.;
                let mut high = 0.;
                for &pt in points {
                    let y = xy(pt).1;
                    low = y.min(low);
                    high = y.max(high);
                }
                let row = |y: f32| (y - 0.5).ceil().clamp(0., 600.) as usize;
                for j in row(low)..row(high) {
                    crossings.clear();
                    let y = j as f32 + 0.5;
                    let (mut a, mut b) = xy(*points.last().unwrap());
                    for &pt in points {
                        let (c, d) = xy(pt);
                        if (b > y) != (d > y) {
                            crossings.push(a + (c - a) * (y - b) / (d - b));
                        }
                        (a, b) = (c, d);
                    }
                    crossings.sort_unstable_by(f32::total_cmp);
                    for pair in crossings.chunks_exact(2) {
                        let col = |x: f32| (x - 0.5).ceil().clamp(0., 720.) as usize;
                        let first = 4 * (j * 720 + col(pair[0]));
                        let end = 4 * (j * 720 + col(pair[1]));
                        for pixel in panel.data_mut()[first..end].chunks_exact_mut(4) {
                            pixel.copy_from_slice(&ink);
                        }
                    }
                }
                return;
            }
            let (x, y) = xy(p);
            let mut builder = PathBuilder::new();
            if rest.is_empty() {
                builder.push_circle(x, y, 11.);
            } else {
                builder.move_to(x, y);
                for &p in rest {
                    let (x, y) = xy(p);
                    builder.line_to(x, y);
                }
            }
            if let Some(path) = builder.finish() {
                let paint = paint(ink);
                panel.stroke_path(
                    &path,
                    &paint,
                    &Stroke {
                        width,
                        ..Default::default()
                    },
                    Transform::identity(),
                    None,
                );
            }
        };
        let cells = map.layer.kind == LayerKind::Cells;
        for (parts, &value) in map.layer.shapes.iter().zip(map.values()) {
            for part in parts {
                draw(
                    part,
                    value.map_or(GREY, color),
                    if cells { 1. } else { 8. },
                    cells,
                );
            }
        }
        if map.marker.is_empty() && cells {
            if let Some(i) = map.values().iter().position(|v| *v == Some(f.peak)) {
                for part in map.layer.shapes.iter().nth(i).unwrap() {
                    draw(part, NAVY, 8., false);
                    draw(part, [255, 195, 43, 255], 4., false);
                }
            }
        } else if !map.marker.is_empty() {
            draw(&map.marker, NAVY, 10., false);
            draw(&map.marker, [255, 195, 43, 255], 5., false);
        }
        if panel
            .data()
            .chunks_exact(4)
            .all(|p| p == PAPER || p == GREY)
        {
            return Err("No result can be seen at this scale.".into());
        }
        self.pic.draw_pixmap(
            40,
            320,
            panel.as_ref(),
            &Default::default(),
            Transform::identity(),
            None,
        );
        // Label only clear space, without hiding a cell or another name.
        for area in &f.areas {
            let (x, y) = xy(area.top);
            let w = self.width(&area.name, 34.).ceil() as i32;
            let x = 40 + x as i32 - w / 2;
            let y = 320 + y as i32 - 14;
            if x >= 45
                && x + w <= 755
                && (354..915).contains(&y)
                && (y - 32..y + 9).all(|row| {
                    (x - 5..x + w + 5).all(|col| {
                        let at = ((row * 800 + col) * 4) as usize;
                        self.pic.data()[at..at + 4] == PAPER
                    })
                })
            {
                self.line(x, y, &area.name, 34., NAVY);
            }
        }
        let length = 10f64.powf((165. / f.scale).log10().floor());
        let length = [5., 2., 1.]
            .into_iter()
            .map(|k| k * length)
            .find(|v| v * f.scale <= 166.)
            .unwrap_or(length);
        let width = (length * f.scale) as f32;
        self.rect(40., 967., width, 5., NAVY);
        for x in [40., 36. + width] {
            self.rect(x, 955., 4., 17., NAVY);
        }
        self.line(
            54 + width as i32,
            974,
            &format!("{length} {}", f.unit.trim_end_matches("/s")),
            30.,
            NAVY,
        );
        self.line(543, 974, "Grid N", 31., NAVY);
        self.rect(708., 940., 5., 35., NAVY);
        for i in 0..16 {
            self.rect(
                708. - i as f32,
                939. + i as f32,
                5. + 2. * i as f32,
                1.,
                NAVY,
            );
        }
        let (lo, hi) = (f.legend[0].0, f.legend.last().unwrap().0);
        for x in 0..720 {
            self.rect(
                40. + x as f32,
                1000.,
                1.,
                34.,
                color(lo + (hi - lo) * x as f64 / 719.),
            );
        }
        for i in 0..=5 {
            let value = lo + (hi - lo) * i as f64 / 5.;
            let text = legend::number(value, &f.legend);
            let x = 40. + 144. * i as f32 - self.width(&text, 31.) * i as f32 / 5.;
            self.line(x as i32, 1071, &text, 31., NAVY);
        }
        self.line(
            36,
            1124,
            &format!("{} values  ·  {} dry or missing (grey)", f.count, f.gaps),
            33.,
            DIM,
        );
        Ok(())
    }
}
pub fn draw(f: &mut Facts, map: Option<&mut Map>) -> Result<Vec<u8>, String> {
    let mut page = Page {
        pic: Pixmap::new(800, if map.is_some() { 1530 } else { 1180 })
            .ok_or("The picture would need too much memory.")?,
        font: FontRef::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT)
            .map_err(|_| "The typeface cannot be read.")?,
    };
    page.pic.fill(Color::WHITE);
    page.rect(0., 0., 800., 156., NAVY);
    page.rect(0., 0., 10., 156., TEAL);
    page.line(
        36,
        45,
        &format!("Plan {}   /   “{}”", f.plan, f.project),
        35.,
        PAPER,
    );
    page.line(36, 94, &format!("“{}”", f.title), 47., PAPER);
    page.line(
        36,
        137,
        &format!("{}   ·   version {}", f.solver, f.version),
        33.,
        GOLD,
    );
    let map_page = map.is_some();
    let mut y = if let Some(map) = map {
        let m = &mut map.facts;
        let mut ramps = Ramp::defaults(m.unit.starts_with('m'));
        let ramp = &mut ramps[map.ramp];
        ramp.fit((m.low, m.peak));
        m.legend = ramp.stops();
        page.line(
            36,
            211,
            &format!("Highest {} ({})", m.quantity, m.unit),
            43.,
            NAVY,
        );
        let place = if map.marker.is_empty() {
            format!("Peak at {}", m.at)
        } else {
            m.place.clone()
        };
        page.line(36, 257, &place, 36., TEAL);
        let value = m.value.map_or_else(
            || format!("Peak in view   {:.3} {}", m.peak, m.unit),
            |v| {
                format!(
                    "{v:.3} {}   ·   peak in view {:.3} {}",
                    m.unit, m.peak, m.unit
                )
            },
        );
        page.line(36, 298, &value, 34., NAVY);
        f.map = Some(m.clone());
        page.model(map)?;
        1178
    } else {
        page.line(36, 227, &f.outcome, 48., RED);
        let mut y = page.paragraph(295, &format!("“{}”", f.reason), NAVY, 5);
        if !f.lines.is_empty() {
            y += 35;
            page.line(36, y, "Last messages", 36., TEAL);
            y += 55;
            for line in &f.lines[f.lines.len().saturating_sub(5)..] {
                page.line(36, y, &format!("“{line}”"), 32., DIM);
                y += 42;
            }
        }
        y + 38
    };
    let bottom = page.pic.height() as i32;
    for note in &f.notes {
        if y > bottom - 208 {
            page.line(36, y, "More notes in the text", 31., DIM);
            break;
        }
        y = page.paragraph(y, note, RED, 2);
    }
    let top = if map_page {
        bottom - 151
    } else {
        (y + 18).min(bottom - 151)
    };
    page.rect(0., top as f32, 800., 151., GREY);
    for (i, line) in [
        format!("Run {}", f.run),
        format!("Started {}", f.started),
        format!("Snapshot {}   ·   {}", f.number, f.made),
    ]
    .iter()
    .enumerate()
    {
        page.line(36, top + 43 + i as i32 * 43, line, 31., NAVY);
    }
    if !map_page {
        let crop = tiny_skia::IntRect::from_xywh(0, 0, 800, (top + 151) as u32).unwrap();
        page.pic = page
            .pic
            .clone_rect(crop)
            .ok_or("The run card could not be drawn.")?;
    }
    page.pic
        .encode_png()
        .map_err(|_| "The picture could not be saved as a PNG.".into())
}

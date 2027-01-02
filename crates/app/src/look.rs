//! The window's own look: every colour, size of type and distance, for light and for dark. The
//! colours of the map are another matter and are not here.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Response, RichText, Shadow,
    Stroke, TextStyle, TextureHandle, Theme, Ui, Vec2, vec2,
};
use ras_gui_core::progress::Standing;

/// A tolerance, keeping unfinished edits separate from the number in use.
#[derive(Default, Clone)]
pub(super) struct LimitField {
    text: Option<String>,
    pub invalid: bool,
}

impl LimitField {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        i: usize,
        name: String,
        x: &mut f64,
        percent: bool,
    ) -> bool {
        use ras_gui_core::validate::words::{decimal, size};
        let scale = if percent { 100. } else { 1. };
        let text = self.text.get_or_insert_with(|| {
            if percent {
                size(*x * scale)
            } else {
                decimal(*x)
            }
        });

        let field = ui
            .add(
                egui::TextEdit::singleline(text)
                    .id_salt(("limit", i))
                    .desired_width(72.),
            )
            .accessible_name(name);
        if field.changed() || field.lost_focus() {
            if let Ok(n) = text.trim().parse::<f64>()
                && n >= 0.
                && n.is_finite()
                && (n == 0. || n / scale > 0.)
            {
                *x = n / scale;
                self.invalid = false;
            } else {
                self.invalid = true;
            }
        }
        field.lost_focus()
    }
}

/// The colour of words, and of the ground they can stand on.
#[derive(Clone, Copy)]
pub(super) struct Pair {
    pub text: Color32,
    pub fill: Color32,
}

pub(super) struct Colors {
    /// The panels.
    pub canvas: Color32,
    /// What lies on them: the bars, windows, fields and buttons.
    pub surface: Color32,
    /// Every other row of a table, and what the pointer is over.
    subtle: Color32,
    selected: Color32,
    line: Color32,
    /// The outline of what can be pressed.
    edge: Color32,
    text: Color32,
    second: Color32,
    pub primary: Color32,
    on_primary: Color32,
    good: Pair,
    pub warn: Pair,
    bad: Pair,
    going: Pair,
    agent: Pair,
    idle: Pair,
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

const fn pair(text: u32, fill: u32) -> Pair {
    Pair {
        text: hex(text),
        fill: hex(fill),
    }
}

pub(super) const LIGHT: Colors = Colors {
    canvas: hex(0xF3F5F8),
    surface: hex(0xFFFFFF),
    subtle: hex(0xEBF0F5),
    selected: hex(0xDCEBFA),
    line: hex(0xD5DCE4),
    edge: hex(0x7B8B9D),
    text: hex(0x0F1E2E),
    second: hex(0x47586B),
    primary: hex(0x1B5E96),
    on_primary: hex(0xFFFFFF),
    good: pair(0x0F6E56, 0xE6F5F0),
    warn: pair(0x9A4D00, 0xFEF3E2),
    bad: pair(0xB8252A, 0xFDECEC),
    going: pair(0x1B5E96, 0xE3EFFA),
    agent: pair(0x5B3FA6, 0xF1ECFA),
    idle: pair(0x47586B, 0xEBF0F5),
};

const DARK: Colors = Colors {
    canvas: hex(0x11161D),
    surface: hex(0x18202A),
    subtle: hex(0x1E2936),
    selected: hex(0x1B3A57),
    line: hex(0x2B3847),
    edge: hex(0x5F768F),
    text: hex(0xEDF2F7),
    second: hex(0xA6B5C6),
    primary: hex(0x6BB4EE),
    on_primary: hex(0x11161D),
    good: pair(0x4ED9B0, 0x16352E),
    warn: pair(0xF5B749, 0x382B14),
    bad: pair(0xFF8484, 0x3B1C20),
    going: pair(0x6BB4EE, 0x16304A),
    agent: pair(0xBCA6FF, 0x282140),
    idle: pair(0xA6B5C6, 0x222D3A),
};

/// Behind words that lie over the whole window.
pub(super) const VEIL: Color32 = Color32::from_black_alpha(170);
pub(super) const ON_VEIL: Color32 = Color32::WHITE;

/// The sizes of type, in points.
const TITLE: f32 = 16.0;
const HEADER: f32 = 13.0;
const BODY: f32 = 12.5;
pub(super) const DENSE: f32 = 11.5;
/// What stands alone in the middle of the window.
pub(super) const ALONE: f32 = 24.0;

/// Distances and heights, in points.
const ITEMS: Vec2 = vec2(8.0, 5.0);
const PADDING: Vec2 = vec2(9.0, 3.0);
const MARGIN: i8 = 8;
/// The same in the windows and questions over the main window.
const WINDOW_MARGIN: i8 = 12;
/// A button, and so every row with one.
const CONTROL: f32 = 24.0;
/// The bar at the top, with the line under it.
pub(super) const BAR: f32 = CONTROL + 2.0 * 4.0 + 1.0;
/// A plan in the list.
pub(super) const ROW: f32 = 27.0;
/// A layer in the tree.
pub(super) const TREE: f32 = 20.0;
const RADIUS: CornerRadius = CornerRadius::same(4);
const PILL: CornerRadius = CornerRadius::same(10);
const FLOATING: CornerRadius = CornerRadius::same(8);

pub(super) fn of(ui: &Ui) -> &'static Colors {
    colors(ui.visuals().dark_mode)
}

fn colors(dark: bool) -> &'static Colors {
    if dark { &DARK } else { &LIGHT }
}

/// How something stands. Each has a sign that goes before its word, for whom the colours look alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Good,
    Warn,
    Bad,
    Going,
    Agent,
    Idle,
}

impl Tone {
    pub(super) fn sign(self) -> &'static str {
        match self {
            Self::Good => "✔",
            Self::Warn => "▲",
            Self::Bad => "✖",
            Self::Going => "●",
            Self::Agent => "◆",
            Self::Idle => "○",
        }
    }

    pub(super) fn colors(self, ui: &Ui) -> Pair {
        let c = of(ui);
        match self {
            Self::Good => c.good,
            Self::Warn => c.warn,
            Self::Bad => c.bad,
            Self::Going => c.going,
            Self::Agent => c.agent,
            Self::Idle => c.idle,
        }
    }

    /// Words with the sign before them, in the colour.
    pub(super) fn text(self, ui: &Ui, words: &str) -> RichText {
        RichText::new(format!("{} {words}", self.sign())).color(self.colors(ui).text)
    }
}

/// Has a screen reader say a text without the sign before it.
pub(super) fn read_as(label: &Response, words: &str) {
    label.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, words));
}

/// A state in a sentence.
pub(super) fn says(ui: &mut Ui, tone: Tone, words: impl AsRef<str>) -> Response {
    let words = words.as_ref();
    let label = ui.label(tone.text(ui, words));
    read_as(&label, words);
    label
}

/// A state in a word or two.
pub(super) fn state(ui: &mut Ui, tone: Tone, word: &str) -> Response {
    let text = tone.text(ui, word).size(DENSE);
    let ground = Frame::new()
        .fill(tone.colors(ui).fill)
        .corner_radius(PILL)
        .inner_margin(Margin::symmetric(7, 1));
    let label = ground.show(ui, |ui| ui.add(egui::Label::new(text).truncate()));
    read_as(&label.inner, word);
    label.inner
}

/// The font of the headings comes with RustGIS. Should it be missing, they have that of the rest.
fn heading(ctx: &egui::Context) -> FontId {
    let own = FontFamily::Name("semibold".into());
    let there = ctx.fonts(|f| f.definitions().families.contains_key(&own));
    let family = if there { own } else { FontFamily::Proportional };
    FontId::new(TITLE, family)
}

/// The heading of a part of the window.
pub(super) fn header(ui: &Ui, text: &str) -> RichText {
    let family = TextStyle::Heading.resolve(ui.style()).family;
    RichText::new(text).font(FontId::new(HEADER, family))
}

/// The button that leads on. While it cannot be pressed it looks like the others: faded words could
/// not be read on its colour.
pub(super) fn primary(ui: &mut Ui, enabled: bool, label: &str) -> Response {
    let c = of(ui);
    let text = RichText::new(label);
    let button = match enabled {
        true => egui::Button::new(text.color(c.on_primary)).fill(c.primary),
        false => egui::Button::new(text),
    };
    ui.add_enabled(enabled, button.min_size(vec2(96.0, CONTROL)))
}

pub(super) const STEP_WIDTH: f32 = 68.;

pub(super) fn step_button(ui: &mut Ui, enabled: bool, label: &str, leads: bool) -> Response {
    let c = of(ui);
    let button = if enabled && leads {
        egui::Button::new(RichText::new(label).color(c.on_primary)).fill(c.primary)
    } else {
        egui::Button::new(label)
    };
    ui.spacing_mut().button_padding.x = 2.;
    ui.add_enabled(enabled, button.min_size(vec2(STEP_WIDTH, 22.)))
}

/// A button that stands out if it is the one that leads on.
pub(super) fn button(ui: &mut Ui, enabled: bool, label: &str, leads: bool) -> Response {
    match leads {
        true => primary(ui, enabled, label),
        false => ui.add_enabled(enabled, egui::Button::new(label)),
    }
}

/// What the window is used for. It is underlined when it is on, and so looks like no switch.
pub(super) fn mode(ui: &mut Ui, on: bool, name: &str) -> Response {
    let button = ui.add(egui::Button::new(name).frame_when_inactive(false));
    button.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    if on {
        let line = Stroke::new(2.0, of(ui).primary);
        let rect = button.rect;
        ui.painter()
            .hline(rect.x_range(), rect.bottom() - 1.0, line);
    }
    button
}

const PROGRESS: f32 = 6.0;

/// How far something is, from 0 to 1, or only the room for that. What it means stands beside it in
/// words, also for a screen reader.
pub(super) fn progress(ui: &mut Ui, part: Option<f64>) {
    let size = vec2(ui.available_width(), PROGRESS);
    let (_, bar) = ui.allocate_space(size);
    paint_progress(ui, bar, part);
}

fn paint_progress(ui: &Ui, bar: egui::Rect, part: Option<f64>) {
    let Some(part) = part else { return };
    let c = of(ui);
    let mut done = bar;
    done.set_width(bar.width() * part.clamp(0.0, 1.0) as f32);
    let round = PROGRESS / 2.0;
    ui.painter().rect_filled(bar, round, c.line);
    ui.painter().rect_filled(done, round, c.primary);
}

/// What a run is doing: a line with its stage, a bar while it says how far it is, and a small line. Each
/// has its room from the start, so nothing moves.
pub(super) fn standing(ui: &mut Ui, now: &Standing, indent: f32) {
    let (body, small) = (TextStyle::Body, TextStyle::Small);
    let gap = 3.0;
    let stage = ui.text_style_height(&body) + gap;
    let (bar, rest) = match now.reports {
        // There is nothing that it could say there.
        Some(false) => (0.0, 0.0),
        _ => (PROGRESS + gap, ui.text_style_height(&small)),
    };
    let narrow = indent > 0. && ui.available_width() - indent < 190.;
    let extra = if narrow {
        ui.text_style_height(&small)
    } else {
        0.
    };
    let size = vec2(ui.available_width(), stage + bar + rest + extra * 2.);
    let (mut all, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    all.min.x += indent;
    let at = |down: f32| all.left_top() + vec2(0.0, down);
    // Takes the second text on the left where the first has no room.
    let line = |down: f32, style: &TextStyle, left: [RichText; 2], right: String| {
        let laid = |text: RichText, wrap, room: f32| {
            let text = egui::WidgetText::from(text.text_style(style.clone()));
            text.into_galley(ui, Some(wrap), room, style.clone())
        };
        let color = ui.visuals().text_color();
        // The plan's page can be narrower than the longest of these.
        let brief = right
            .replace("Last change in its window ", "No news for ")
            .trim_end_matches(" ago")
            .to_owned();
        let whole = egui::TextWrapMode::Extend;
        let right = [right, brief].map(|r| laid(r.into(), whole, f32::INFINITY));
        let mut fits = right.iter().filter(|r| r.size().x <= all.width());
        let right = fits.next().unwrap_or(&right[1]);
        let room = (all.width() - right.size().x).max(0.);
        let width = if narrow { all.width() } else { room - 8. };
        let left = left.map(|l| laid(l, egui::TextWrapMode::Truncate, width));
        let left = left.iter().find(|l| !l.elided).unwrap_or(&left[1]);
        ui.painter().galley(at(down), left.clone(), color);
        if narrow {
            let below = laid(right.text().into(), egui::TextWrapMode::Truncate, width);
            ui.painter()
                .galley(at(down + ui.text_style_height(style)), below, color);
        } else {
            ui.painter()
                .galley(at(down) + vec2(room, 0.0), right.clone(), color);
        }
    };
    let words = Tone::Going.text(ui, &now.headline()).strong();
    line(0.0, &body, [words.clone(), words], now.time());
    let groove = egui::Rect::from_min_size(at(stage + extra), vec2(all.width(), PROGRESS));
    paint_progress(ui, groove, now.bar());
    let short = now.simulated.clone().unwrap_or_else(|| now.moment());
    let moment = match now.silent {
        // That is worth more than the moment where both have no room.
        Some(_) => [short, String::new()],
        None => [now.moment(), short],
    };
    line(
        stage + bar + extra,
        &small,
        moment.map(RichText::new),
        now.outlook(),
    );
    read_as(&response, &now.read());
    response.on_hover_text(now.text());
}

/// Gives sliders a groove that can be seen on a window.
pub(super) fn slider(ui: &mut Ui) {
    let c = of(ui);
    ui.visuals_mut().widgets.inactive.bg_fill = c.edge;
    ui.visuals_mut().selection.bg_fill = c.primary;
}

/// Makes a line as low as it can be with a button in it.
pub(super) fn dense(ui: &mut Ui) {
    let style = ui.style_mut();
    for text in [TextStyle::Body, TextStyle::Button] {
        style.text_styles.insert(text, FontId::proportional(DENSE));
    }
    style.spacing.interact_size.y = 20.0;
    style.spacing.button_padding = vec2(7.0, 2.0);
}

/// A white ground, for a picture that is made for one.
pub(super) fn white(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let ground = Frame::new().fill(Color32::WHITE).corner_radius(RADIUS);
    ground.inner_margin(MARGIN).show(ui, add);
}

/// The ground of a panel.
pub(super) fn panel(ui: &Ui) -> Frame {
    Frame::new()
        .fill(of(ui).canvas)
        .inner_margin(Margin::symmetric(MARGIN, 6))
}

/// The ground of the lines at the top and at the bottom of the window, with this much above and
/// below what is in them.
pub(super) fn line(ui: &Ui, above: i8) -> Frame {
    Frame::new()
        .fill(of(ui).surface)
        .inner_margin(Margin::symmetric(MARGIN, above))
}

/// What belongs together in a panel, as wide as the panel.
pub(super) fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let ground = Frame::group(ui.style()).fill(of(ui).surface);
    ground.show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// One of the choices in a list, which closes once it is made. By itself a list closes only for the
/// mouse, and not for the keyboard or for what a screen reader does.
pub(super) fn choice<'a>(ui: &mut Ui, on: bool, text: impl egui::IntoAtoms<'a>) -> Response {
    let item = ui.selectable_label(on, text);
    if item.clicked() {
        ui.close();
    }
    item
}

/// The same for a choice that is a value.
pub(super) fn choose<'a, T: PartialEq>(
    ui: &mut Ui,
    now: &mut T,
    value: T,
    text: impl egui::IntoAtoms<'a>,
) -> Response {
    let item = choice(ui, *now == value, text);
    if item.clicked() {
        *now = value;
    }
    item
}

/// A question over the window, which waits until it is answered.
pub(super) fn question(ctx: &egui::Context, name: &str) -> egui::Modal {
    let ground = Frame::popup(&ctx.global_style()).inner_margin(WINDOW_MARGIN);
    egui::Modal::new(egui::Id::unique(name)).frame(ground)
}

/// A picture that belongs to the program. Its file is twice as large as it is shown, for screens
/// that are scaled.
pub(super) fn picture(ctx: &egui::Context, png: &'static [u8]) -> egui::Image<'static> {
    let id = egui::Id::unique(("picture", png.as_ptr() as usize));
    let kept = ctx.data(|d| d.get_temp::<TextureHandle>(id));
    let texture = kept.unwrap_or_else(|| {
        let read = eframe::icon_data::from_png_bytes(png).unwrap_or_default();
        let size = [read.width as usize, read.height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &read.rgba);
        let texture = ctx.load_texture("picture", image, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    });
    egui::Image::new((texture.id(), texture.resolution_vec2() / 2.0))
}

/// A picture beside words that say the same. A screen reader leaves it out.
pub(super) fn decoration(ui: &mut Ui, png: &'static [u8]) {
    let image = picture(ui.ctx(), png);
    let size = image.size().unwrap_or_default();
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    image.paint_at(ui, rect);
}

/// Gives the window this look. The map library gives it another one when it starts.
pub(super) fn apply(ctx: &egui::Context, dark: bool) {
    let c = colors(dark);
    let now = ctx.global_style();
    let heading = heading(ctx);
    if now.visuals.dark_mode == dark
        && now.visuals.panel_fill == c.canvas
        && now.text_styles.get(&TextStyle::Heading) == Some(&heading)
    {
        return;
    }
    ctx.set_theme(if dark { Theme::Dark } else { Theme::Light });
    ctx.set_visuals(visuals(c, dark));
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = ITEMS;
        s.spacing.button_padding = PADDING;
        s.spacing.interact_size.y = CONTROL;
        // Or it would lie on the edge of what is scrolled.
        s.spacing.scroll.floating_allocated_width = 6.0;
        s.spacing.window_margin = Margin::symmetric(WINDOW_MARGIN, 8);
        for (style, font) in [
            (TextStyle::Body, FontId::proportional(BODY)),
            (TextStyle::Button, FontId::proportional(BODY)),
            (TextStyle::Small, FontId::proportional(DENSE)),
            (TextStyle::Heading, heading),
            (TextStyle::Monospace, FontId::monospace(DENSE)),
        ] {
            s.text_styles.insert(style, font);
        }
    });
}

fn visuals(c: &Colors, dark: bool) -> egui::Visuals {
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let thin = |color| Stroke::new(1.0, color);
    v.panel_fill = c.canvas;
    v.window_fill = c.surface;
    v.extreme_bg_color = c.surface;
    v.faint_bg_color = c.subtle;
    v.window_stroke = thin(c.line);
    v.window_corner_radius = FLOATING;
    v.menu_corner_radius = FLOATING;
    v.weak_text_color = Some(c.second);
    v.hyperlink_color = c.primary;
    v.warn_fg_color = c.warn.text;
    v.error_fg_color = c.bad.text;
    v.selection.bg_fill = c.selected;
    v.selection.stroke = thin(c.primary);
    v.text_cursor.stroke = Stroke::new(2.0, c.primary);
    v.slider_trailing_fill = true;
    let shadow = |offset, blur| Shadow {
        offset: [0, offset],
        blur,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 110 } else { 40 }),
    };
    v.popup_shadow = shadow(4, 14);
    v.window_shadow = shadow(8, 26);
    let w = &mut v.widgets;
    for (widget, fill, outline) in [
        (&mut w.noninteractive, c.surface, thin(c.line)),
        (&mut w.inactive, c.surface, thin(c.edge)),
        (&mut w.hovered, c.subtle, thin(c.second)),
        // Pressed, or with the keyboard.
        (&mut w.active, c.selected, Stroke::new(1.5, c.primary)),
        (&mut w.open, c.subtle, thin(c.second)),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = outline;
        widget.fg_stroke = thin(c.text);
        widget.corner_radius = RADIUS;
        widget.expansion = 0.0;
    }
    v
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use egui::epaint::{ClippedShape, Shape, TextShape};

    /// The texts that were drawn, each with its colour.
    pub(crate) fn texts(shapes: &[ClippedShape]) -> Vec<(&TextShape, Color32)> {
        fn add<'a>(shape: &'a Shape, all: &mut Vec<(&'a TextShape, Color32)>) {
            match shape {
                Shape::Vec(shapes) => shapes.iter().for_each(|s| add(s, all)),
                Shape::Text(t) => {
                    let mut glyphs = t.galley.rows.iter().flat_map(|r| &r.visuals.mesh.vertices);
                    let own = t.override_text_color.or(glyphs.next().map(|v| v.color));
                    let own = own.filter(|c| *c != Color32::PLACEHOLDER);
                    all.push((t, own.unwrap_or(t.fallback_color)));
                }
                _ => {}
            }
        }
        let mut all = Vec::new();
        shapes.iter().for_each(|s| add(&s.shape, &mut all));
        all
    }

    /// The texts whose colour alone says how something stands.
    pub(crate) fn without_a_sign(dark: bool, shapes: &[ClippedShape]) -> Vec<&str> {
        let c = colors(dark);
        let tones = [
            (c.good, Tone::Good),
            (c.warn, Tone::Warn),
            (c.bad, Tone::Bad),
            (c.agent, Tone::Agent),
        ];
        let texts = texts(shapes).into_iter();
        let texts = texts.map(|(t, color)| (t.galley.text(), color));
        let alone = texts.filter(|(text, color)| {
            let mut tones = tones.iter();
            tones.any(|(pair, tone)| pair.text == *color && !text.starts_with(tone.sign()))
        });
        alone.map(|(text, _)| text).collect()
    }

    /// The contrast of two colours as WCAG 2 defines it.
    pub(crate) fn contrast(a: Color32, b: Color32) -> f32 {
        let light = |c: Color32| {
            let [r, g, b] = [c.r(), c.g(), c.b()].map(egui::ecolor::linear_f32_from_gamma_u8);
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        let (a, b) = (light(a), light(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn every_word_can_be_read_on_every_ground() {
        assert!((contrast(Color32::WHITE, Color32::BLACK) - 21.0).abs() < 0.01);
        for (theme, c) in [("light", &LIGHT), ("dark", &DARK)] {
            let states = [c.good, c.warn, c.bad, c.going, c.agent, c.idle];
            let words = states.map(|s| s.text);
            let words = words.into_iter().chain([c.text, c.second, c.primary]);
            let grounds = [c.canvas, c.surface, c.subtle, c.selected];
            let all = words.flat_map(|w| grounds.map(|g| (w, g)));
            let own = states.map(|s| (s.text, s.fill));
            for (word, ground) in all.chain(own).chain([(c.on_primary, c.primary)]) {
                let found = contrast(word, ground);
                assert!(
                    found >= 4.5,
                    "{theme}: {word:?} on {ground:?} has {found:.2}"
                );
            }
            // What shows that something can be pressed.
            for ground in [c.canvas, c.surface, c.subtle] {
                let found = contrast(c.edge, ground);
                assert!(
                    found >= 3.0,
                    "{theme}: an edge on {ground:?} has {found:.2}"
                );
            }
        }
    }
}

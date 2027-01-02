//! The frame of the window, which stays the same whatever is added to the program: the bar at the
//! top, the drawer below the map and the line at the bottom.

use super::*;
use egui::AtomExt as _;
use egui::containers::menu::MenuButton;

const MARK: &[u8] = include_bytes!("../assets/mark-small.png");
const CLB: &[u8] = include_bytes!("../assets/clb-small.png");

const EXPERIMENTAL: &str = "Experimental. The Fast Unsteady Engine is not HEC-RAS and its results \
                            are not for regulatory use. Validate each model against HEC-RAS.";
/// The same where there is no room for all of it.
const SHORTER: &str = "Experimental. Not for regulatory use.";

/// The narrowest window that has room for the program's name, in points without the margins.
const NAMED: f32 = 1060.0;
/// The narrowest window that has room for the whole name of the engine and its solver.
const ENGINE_NAMED: f32 = 1250.0;

/// The smallest heights of the map and of the drawer below it, in points.
const MAP: f32 = 160.0;
const DRAWER: f32 = 138.0;

/// What the window is used for: each has its own list on the left.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Plans,
    Validate,
}

const MODES: [(Mode, &str); 2] = [(Mode::Plans, "Plans"), (Mode::Validate, "Validate")];

/// What the drawer shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Runs,
    Results,
}

impl Tab {
    const ALL: [Self; 2] = [Self::Runs, Self::Results];

    /// Its name in the window, and in the settings.
    fn name(self) -> &'static str {
        match self {
            Self::Runs => "Runs",
            Self::Results => "Results",
        }
    }

    pub(super) fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }
}

/// Something that goes on: what is shown of it, what a screen reader says of it, and the name of the
/// button that stops it with what that does.
type Going = (String, String, &'static str, Act);

/// What the line at the bottom says in this frame.
#[derive(Clone, Default)]
pub(super) struct Line {
    going: Vec<Going>,
    waits: Vec<String>,
    /// The plans whose files HEC-RAS left in its copy.
    kept_back: Vec<String>,
}

/// Draws what stands at the right end of a line. How wide it is, is known once it was drawn, so
/// [`width_of`] tells it to the frame after.
fn measured(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    let id = egui::Id::unique(("width of", name));
    let now = ui.scope(add).response.rect.width();
    let before = ui.data_mut(|d| {
        let before = d.get_temp::<f32>(id);
        d.insert_temp(id, now);
        before
    });
    if before != Some(now) {
        // Drawn again before anybody sees it at the wrong place.
        ui.ctx()
            .request_discard("the width of the right end of a line");
        ui.ctx().request_repaint();
    }
}

fn width_of(ui: &Ui, name: &str) -> f32 {
    let id = egui::Id::unique(("width of", name));
    ui.data(|d| d.get_temp(id)).unwrap_or_default()
}

/// Leaves room free, so that what follows ends at the right end of the line.
fn push_right(ui: &mut Ui, name: &str) {
    let free = ui.available_width() - width_of(ui, name);
    ui.add_space(free.max(0.0));
}

/// Keeps what is drawn here the same when something before it comes or goes. Otherwise a button becomes
/// another one between press and release, and the click is lost.
pub(super) fn steady<R>(
    ui: &mut Ui,
    name: impl std::hash::Hash + std::fmt::Debug,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let same = egui::UiBuilder::new().scope_id(egui::Id::unique(name));
    ui.scope_builder(same, add).inner
}

/// Draws an approval button whose id comes from what the yes stands for (`None` while off).
pub(super) fn approve_button(
    ui: &mut Ui,
    label: &str,
    primary: bool,
    stands_for: Option<impl std::hash::Hash>,
) -> egui::Response {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};
    let on = stands_for.is_some();
    let mut h = DefaultHasher::new();
    stands_for.hash(&mut h);
    let id = egui::Id::unique(("approve", label, on)).with(h.finish());
    ui.push_id(id, |ui| match primary {
        true => look::primary(ui, on, label),
        false => ui.add_enabled(on, egui::Button::new(label)),
    })
    .inner
}

/// What was pressed on a notice.
enum Press {
    Dismiss(usize),
    Off(Consent),
    /// The comparison of this plan.
    Show(String),
}

fn within(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        ui.set_max_width(width.max(0.0));
        add(ui);
    });
}

/// Where the windows can be: not over the bar at the top, whose buttons open and close them.
pub(super) fn under_bar(ctx: &egui::Context) -> egui::Rect {
    let mut rect = ctx.content_rect();
    rect.min.y += look::BAR;
    rect
}

/// The height there is above the map, which keeps its least height, and so does the drawer.
pub(super) fn beside_map(ui: &Ui, drawer: bool) -> f32 {
    ui.available_height() - MAP - if drawer { DRAWER } else { 0.0 }
}

impl App {
    /// The program, the project, what the window is used for, the engine, the agent, and the
    /// switches of the panels.
    pub(super) fn top_bar(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            if ui.available_width() < 1240. {
                ui.spacing_mut().item_spacing.x = 4.;
                ui.spacing_mut().button_padding.x = 4.;
            }
            let named = ui.available_width() >= NAMED;
            if named {
                look::decoration(ui, MARK);
                ui.label(look::header(ui, "RAS Commander Desktop"));
                ui.separator();
            } else {
                ui.add(look::picture(ctx, MARK).alt_text("RAS Commander Desktop"));
            }
            let gaps = 2.0 * ui.spacing().item_spacing.x;
            let room = ui.available_width() - width_of(ui, "modes") - width_of(ui, "switches");
            within(ui, room - gaps, |ui| self.project_button(ui, ctx));
            if self.project.is_some() {
                measured(ui, "modes", |ui| {
                    for (mode, name) in MODES {
                        if look::mode(ui, self.mode == mode, name).clicked() {
                            self.mode = mode;
                        }
                    }
                });
            }
            push_right(ui, "switches");
            measured(ui, "switches", |ui| self.switches(ui, ctx));
        });
    }

    /// The open project, with what can be done with it in a menu.
    fn project_button(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        const OPEN: &str = "Open project…";
        let Some(project) = self.project.clone() else {
            let open = self.open_button(ui, egui::Button::new(OPEN));
            if open.on_hover_text("Ctrl+O").clicked() {
                self.start_pick(Pick::Project, ctx);
            }
            return;
        };
        ui.spacing_mut().button_padding.x = 9.;
        let title = look::header(ui, &project.title).atom_shrink(true);
        let button = egui::Button::new((title, "⏷")).truncate();
        let (button, _) = MenuButton::from_button(button).ui(ui, |ui| {
            let item = |ui: &mut Ui, name: &str, key: &str, enabled| {
                let button = egui::Button::new(name).shortcut_text(key);
                let item = self.why_not_open(ui.add_enabled(enabled, button));
                item.accessible_name(name).clicked()
            };
            let open = item(ui, OPEN, "Ctrl+O", self.can_open());
            let reload = item(ui, "Reload", "F5", self.can_reload());
            if open || reload {
                // A click does that by itself, a key does not.
                ui.close();
            }
            if open {
                self.start_pick(Pick::Project, ctx);
            } else if reload {
                self.open_project(&project.path, ctx);
            }
        });
        button
            .on_hover_text(format!("{}\n{}", project.title, project.path.display()))
            .accessible_name(format!("Project: {}", project.title));
    }

    /// What runs the plans and whether it can, in words for a window of this width, and what to know
    /// about it.
    pub(super) fn engine_state(&self, width: f32) -> (Tone, String, String) {
        if self.hec_ras {
            return self.hec_ras_state();
        }
        let Some(engine) = &self.engine else {
            let hint = "The Fast Unsteady Engine was not found.";
            return (Tone::Bad, "Engine not found".into(), hint.into());
        };
        let path = engine.exe.display().to_string();
        let [unknown, _] = self.settings.choices.unknown();
        let solver = unknown.unwrap_or(self.solver.label());
        let about = self.solver.about();
        let name = if width >= ENGINE_NAMED {
            format!("Fast Unsteady Engine, {solver} solver")
        } else {
            format!("Fast Unsteady, {solver}")
        };
        let gone = self.choose_again().or_else(|| self.unfit(self.solver, []));
        match self.about.as_ref().and_then(Job::ready) {
            Some(Err(e)) => (
                Tone::Bad,
                "Engine does not start".into(),
                format!("{e}\n{path}"),
            ),
            Some(Ok(_)) if let Some(why) = &gone => (Tone::Bad, name, format!("{why}\n{path}")),
            Some(Ok(d)) if !d.version.is_empty() => {
                let hint = format!("Version {}\n{about}\n{path}", d.version);
                (Tone::Good, name, hint)
            }
            // It has not been asked yet, or is too old to say.
            _ => (Tone::Idle, name, format!("{about}\n{path}")),
        }
    }

    fn switches(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let (tone, word, hint) = self.engine_state(ctx.content_rect().width());
        let engine = ui.button(tone.text(ui, &word));
        let engine = engine.on_hover_text(format!("{hint}\nOpens Engine files."));
        if engine.accessible_name(word).clicked() {
            self.engine_files = !self.engine_files;
        }
        let (tone, word) = match self.agent.server {
            Some(_) => (Tone::Agent, "Agent access: on"),
            #[cfg(windows)]
            None if self.agent_asked() => (Tone::Agent, "An agent asks for access"),
            None => (Tone::Idle, "Agent access: off"),
        };
        let agent = ui
            .button(tone.text(ui, word))
            .on_hover_text("Let an AI agent on this computer use this window.");
        if agent.accessible_name(word).clicked() {
            self.agent.shown = !self.agent.shown;
        }
        if self.project.is_some() && self.mode == Mode::Plans {
            ui.separator();
            self.panel_switches(ui, ctx);
        }
        ui.separator();
        let name = "Dark colours";
        let dark = ui.selectable_label(self.settings.dark, "🌙");
        if dark.on_hover_text(name).accessible_name(name).clicked() {
            self.settings.dark = !self.settings.dark;
            self.save_settings(ctx);
        }
    }

    /// Opens and closes the panels around the map.
    fn panel_switches(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let switch = |ui: &mut Ui, on: bool, name: &str, hint: &str| {
            let switch = ui.selectable_label(on, name);
            switch.on_hover_text(hint).clicked()
        };
        if switch(ui, self.plan_shown(), "Plan", "Ctrl+1") {
            self.toggle_plan(ctx);
        }
        let hint = "Ctrl+2 for the runs, Ctrl+3 for the results";
        if switch(ui, self.below.is_some(), "Runs and results", hint) {
            self.below = match self.below {
                Some(_) => None,
                None => Some(self.tab),
            };
        }
        if switch(ui, self.layer_panel, "Layers", "Ctrl+4") {
            self.choose(Chosen::LayerPanel(!self.layer_panel), ctx);
        }
        if switch(ui, self.tables.is_some(), "Tables", "Ctrl+5") {
            self.toggle_tables(ctx);
        }
    }

    /// Inner height of up to `max_rows` notice rows, or 0 when empty.
    fn notice_rows_height(&self, ui: &Ui, max_rows: usize) -> f32 {
        let n = self.notices.len().min(max_rows) as f32;
        if n == 0.0 {
            0.0
        } else {
            n * ui.spacing().interact_size.y + (n - 1.0) * ui.spacing().item_spacing.y
        }
    }

    /// Outer height of a notice bar capped at `max_rows` rows, or 0 when empty.
    pub(super) fn notices_height(&self, ui: &Ui, max_rows: usize) -> f32 {
        let h = self.notice_rows_height(ui, max_rows);
        if h > 0.0 { 9.0 + h } else { 0.0 }
    }

    /// Whether notices float over the map's top edge rather than taking room below.
    pub(super) fn notices_on_map(&self, ui: &Ui) -> bool {
        self.project.is_some()
            && self.mode == Mode::Plans
            && !self.nothing_drawn()
            && !(self.below.is_some() && self.enlarged)
            && self
                .map
                .drawn_at_rect()
                .is_none_or(|r| r.height() >= self.notices_height(ui, 3))
    }

    /// Shows notices above the bottom line when there is no tall-enough map to float them on.
    pub(super) fn notices_panel(&mut self, ui: &mut Ui) {
        let height = self.notices_height(ui, 4);
        if height > 0.0 {
            egui::Panel::bottom("notices")
                .exact_size(height - 1.0)
                .frame(look::line(ui, 4))
                .show(ui, |ui| self.notices(ui));
        }
    }

    /// Floats notices over the top edge of the map, full width, opaque, at most three rows high
    /// with further notices scrolling inside, absorbing click, drag and wheel over the whole bar.
    pub(super) fn map_notices(&mut self, ctx: &egui::Context, on: egui::Rect) {
        let mut press = None;
        let area = egui::Area::new(egui::Id::unique("map notices"))
            .order(egui::Order::Middle)
            .sense(egui::Sense::click_and_drag())
            .movable(false)
            .constrain(false)
            .fade_in(false)
            .fixed_pos(on.left_top())
            .show(ctx, |ui| {
                if ui.is_sizing_pass() {
                    ctx.request_discard("map notices ready on first frame");
                }
                let frame = look::line(ui, 4);
                let width = (on.width() - frame.total_margin().sum().x).max(0.0);
                let max_h = self.notice_rows_height(ui, 3);
                let shown = frame.show(ui, |ui| {
                    ui.set_min_width(width);
                    ui.set_max_width(width);
                    let n = self.notices.len();
                    if n <= 3 {
                        self.notice_rows(ui, 0..n, &mut press);
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("map notices scroll")
                            .min_scrolled_height(max_h)
                            .max_height(max_h)
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                            )
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                self.notice_rows(ui, 0..n, &mut press);
                            });
                    }
                });
                let rect = shown.response.rect;
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom(),
                    ui.visuals().widgets.noninteractive.bg_stroke,
                );
            });
        ctx.move_to_top(area.response.layer_id);
        self.notice_pressed(press, ctx);
    }

    fn notice_pressed(&mut self, press: Option<Press>, ctx: &egui::Context) {
        match press {
            Some(Press::Dismiss(i)) => drop(self.notices.remove(i)),
            Some(Press::Off(what)) => self.switch(what, false, ctx),
            Some(Press::Show(plan)) => self.show_comparison(&plan),
            None => {}
        }
    }

    fn notice_rows(&self, ui: &mut Ui, range: std::ops::Range<usize>, press: &mut Option<Press>) {
        for i in range {
            let (kind, text) = &self.notices[i];
            let tone = if matches!(kind, Notice::Comparison(_)) {
                Tone::Good
            } else if *kind == Notice::Settings {
                Tone::Warn
            } else {
                Tone::Bad
            };
            ui.push_id(text, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Dismiss").clicked() {
                        *press = Some(Press::Dismiss(i));
                    }
                    if let Notice::Comparison(n) = kind
                        && ui.button("Show comparison").clicked()
                    {
                        *press = Some(Press::Show(n.clone()));
                    }
                    if let Notice::Consent(of, details, again) = kind {
                        if *again && ui.button("Turn off again").clicked() {
                            *press = of.map(Press::Off);
                        }
                        if !details.is_empty() {
                            ui.menu_button("Details", |ui| {
                                ui.set_max_width(500.0);
                                ui.vertical(|ui| ui.label(details));
                                if ui.button("Copy").clicked() {
                                    ui.ctx().copy_text(details.clone());
                                    ui.close();
                                }
                            });
                        }
                    }
                    let label = ui.add(egui::Label::new(tone.text(ui, text)).truncate());
                    look::read_as(&label, text);
                });
            });
        }
    }

    /// Notices, newest first.
    pub(super) fn notices(&mut self, ui: &mut Ui) {
        let mut press = None;
        let n = self.notices.len();
        self.notice_rows(ui, 0..n.min(3), &mut press);
        if n > 3 {
            ui.menu_button(format!("{} more", n - 3), |ui| {
                ui.set_width(500.0);
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .show(ui, |ui| {
                        self.notice_rows(ui, 3..n, &mut press);
                    });
            });
        }
        self.notice_pressed(press, &ui.ctx().clone());
    }

    /// The drawer below the map, which leaves the map its height.
    pub(super) fn drawer(&mut self, ui: &mut Ui, tab: Tab, height: f32, ctx: &egui::Context) {
        let most = beside_map(ui, false).min(height * 0.7).floor().max(DRAWER);
        let id = ui.scope_id().with("below");
        let size = |state: Option<egui::PanelState>| state.map(|s| s.size().y);
        if egui::PanelState::load(ctx, id).is_none()
            && let Some(kept) = self.settings.drawer_height.filter(|h| h.is_finite())
        {
            let outer_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(0.0, kept));
            ctx.data_mut(|d| d.insert_persisted(id, egui::PanelState { outer_rect }));
        }
        let chosen = egui::PanelState::load(ctx, id);
        let panel = egui::Panel::bottom("below")
            .resizable(true)
            .default_size(height * 0.28)
            .min_size(DRAWER)
            .max_size(most)
            .frame(look::panel(ui))
            .show(ui, |ui| {
                steady(ui, "drawer bar", |ui| self.drawer_content(ui, tab, ctx));
                // Or the panel would shrink to what is in it, and forget the height the user chose.
                ui.take_available_height();
            });
        if let Some(chosen) = chosen
            && chosen.size().y > most
            && panel.response.rect.height() >= most - 1.0
        {
            // A height there is no room for now is kept until there is.
            ctx.data_mut(|d| d.insert_persisted(id, chosen));
        } else if let (Some(old), Some(new)) = (size(chosen), size(egui::PanelState::load(ctx, id)))
            && (old - new).abs() > 1.0
        {
            self.settings.drawer_height = Some(new);
            self.keep_layout(ctx);
        }
    }

    pub(super) fn drawer_content(&mut self, ui: &mut Ui, tab: Tab, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            for t in Tab::ALL {
                if ui.selectable_label(t == tab, t.name()).clicked() {
                    self.below = Some(t);
                }
            }
            push_right(ui, "drawer");
            measured(ui, "drawer", |ui| {
                let (sign, name) = match self.enlarged {
                    true => ("🗗", "Show the map again"),
                    false => ("🗖", "Enlarge over the map"),
                };
                let size = ui.button(sign).on_hover_text(name);
                if size.accessible_name(name).clicked() {
                    self.enlarged = !self.enlarged;
                }
                let name = "Close runs and results";
                let close = ui.button("🗙").on_hover_text(name);
                if close.accessible_name(name).clicked() {
                    self.below = None;
                }
            });
        });
        // With its own id a list stays where it was scrolled to when the drawer is enlarged.
        let own = egui::UiBuilder::new().scope_id(egui::Id::unique(("drawer", tab.name())));
        ui.scope_builder(own, |ui| match tab {
            Tab::Runs => self.run_list(ui, ctx),
            Tab::Results => self.results(ui, ctx),
        });
    }

    /// Keeps with the settings what the drawer shows.
    pub(super) fn keep_drawer(&mut self, ctx: &egui::Context) {
        match self.below {
            Some(tab) => self.tab = tab,
            None => self.enlarged = false,
        }
        // The name of a tab that only a later version has stays until the drawer is changed.
        let saved = self.settings.drawer.as_deref().and_then(Tab::named);
        if saved != self.below {
            self.settings.drawer = self.below.map(|t| t.name().to_owned());
            self.keep_layout(ctx);
        }
    }

    /// Saves without a word where nothing can be saved: nobody asked for it.
    pub(super) fn keep_layout(&mut self, ctx: &egui::Context) {
        if !self.settings.save_blocked {
            self.save_settings(ctx);
        }
    }

    /// What to know about the engine, what goes on, where the map is, and who made this.
    pub(super) fn bottom_line(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        look::dense(ui);
        ui.horizontal(|ui| {
            let width = ui.available_width();
            let room = width - width_of(ui, "line") - ui.spacing().item_spacing.x;
            within(ui, room, experimental);
            push_right(ui, "line");
            measured(ui, "line", |ui| self.right_of_line(ui, width, ctx));
        });
    }

    fn right_of_line(&mut self, ui: &mut Ui, width: f32, ctx: &egui::Context) {
        // A frame can be drawn twice, the second time with the widths of the first. So both say the same.
        if ctx.current_pass_index() == 0 {
            self.line = self.line_now(ui);
        }
        let Line {
            going,
            waits,
            kept_back,
        } = self.line.clone();
        let notes = [waits.is_empty(), kept_back.is_empty()];
        let notes = notes.iter().filter(|none| !**none).count();
        // Together they leave room for the rest of the line, however much goes on.
        let share = width * if self.map.streets { 0.26 } else { 0.42 };
        let going_on = going.len();
        let each = share / going_on.max(1) as f32;
        // What comes and goes by itself takes its room from the warning at the left, not from these.
        // So the buttons stay where they are, also those with something after them.
        let note = if going_on == 0 { share } else { 0.5 * share } / notes.max(1) as f32;
        if !kept_back.is_empty() {
            let text = format!("Not kept yet: {}", kept_back.join(", "));
            let hint =
                "HEC-RAS has finished, but something is in the way of its files. Runs says what.";
            within(ui, note, |ui| {
                let label = egui::Label::new(Tone::Warn.text(ui, &text)).truncate();
                let label = ui.add(label.show_tooltip_when_elided(false));
                look::read_as(&label, &text);
                label.on_hover_text(format!("{text}\n{hint}"));
            });
        }
        if !waits.is_empty() {
            within(ui, note, |ui| self.wait_label(ui, &waits));
        }
        for (i, (text, read, name, stop)) in going.into_iter().enumerate() {
            within(ui, each - 50.0, |ui| {
                // The line ends on the right. A change of stage must not move an earlier Stop.
                let label = egui::Label::new(Tone::Going.text(ui, &text)).truncate();
                let label = if i == 0 {
                    ui.add(label)
                } else {
                    // Leave spare room before the text so it stays next to its own Stop.
                    ui.set_min_width(ui.available_width());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(label)
                    })
                    .inner
                };
                look::read_as(&label, &read);
            });
            let button = steady(ui, name, |ui| ui.button("Stop"));
            if button.accessible_name(name).clicked() {
                stop(self);
            }
        }
        if notes + going_on > 0 {
            ui.separator();
        }
        if self.map.streets {
            steady(ui, "street sign", |ui| self.street_sign(ui));
            ui.separator();
        }
        if self.mode == Mode::Plans && !self.map.empty() {
            let place = self.map.place();
            let system = match place.placed {
                true => layer_properties::plain_system(&place.crs),
                false => "No coordinate system",
            };
            let comma = if place.unit.is_empty() { "" } else { ", " };
            let text = format!("{system}{comma}{}", place.unit);
            within(ui, 0.18 * width, |ui| {
                ui.add(egui::Label::new(text).truncate());
            });
            ui.separator();
        }
        let clb = look::picture(ctx, CLB).atom_size(egui::vec2(16.0, 16.0));
        let clb = egui::Button::new((clb, "CLB Engineering")).frame_when_inactive(false);
        let clb = steady(ui, "CLB Engineering", |ui| ui.add(clb));
        let clb = clb.on_hover_text("About this program");
        let name = "CLB Engineering, about this program";
        if clb.accessible_name(name).clicked() {
            self.about_window.shown = !self.about_window.shown;
        }
    }

    fn line_now(&mut self, ui: &Ui) -> Line {
        let waits = self.waits_now(ui);
        let mut kept_back: Vec<String> = self.kept_back().map(|r| r.plan.clone()).collect();
        kept_back.sort_unstable();
        kept_back.dedup();
        Line {
            going: self.going(),
            waits,
            kept_back,
        }
    }

    /// What goes on that can be stopped.
    fn going(&self) -> Vec<Going> {
        let mut going: Vec<Going> = Vec::new();
        if let Some((text, stop)) = self.batch_check() {
            going.push((text.clone(), text, stop, Self::stop_batch));
        }
        if let Some(text) = self.tables.as_ref().and_then(|t| t.progress()) {
            going.push((
                text.clone(),
                text,
                "Stop table comparison",
                Self::stop_tables,
            ));
        }
        if let Some(text) = self.validation.progress() {
            going.push((text.clone(), text, "Stop comparison", |a| {
                a.validation.stop()
            }));
        }
        if let Some(text) = self.validation.saving.progress() {
            going.push((text.clone(), text, "Stop saving", |a| {
                a.validation.saving.stop()
            }));
        }
        if self.busy() {
            let all = self.overall();
            let (text, read) = match &self.running[..] {
                [one] if all.total == 1 => {
                    let (plan, now) = (&one.run.plan, one.run.standing());
                    (
                        format!("{plan}: {}", now.word()),
                        format!("{plan}: {}", now.read()),
                    )
                }
                _ => (all.text(), all.read()),
            };
            going.push((text, read, "Stop the runs", Self::stop_all));
        }
        if let Some(now) = self.make.now() {
            let line = self.make.doing.line();
            let [text, read] = line.unwrap_or_else(|| [now.clone(), now]);
            going.push((text, read, "Stop the work of HEC-RAS", Self::stop_hec_ras));
        }
        if self.copying() && self.copy.as_ref().is_some_and(|d| d.hidden) {
            let stop: Act = |app| app.stop_copy();
            let text = String::from("A copy is being made");
            going.push((text.clone(), text, "Stop the copy", stop));
        }
        going
    }

    /// What the window waits for, once that takes longer than a moment.
    fn waits_now(&mut self, ui: &Ui) -> Vec<String> {
        let checking = self.key().is_some_and(|key| {
            matches!(self.about, Some(Job::Working(_)))
                || self
                    .checks
                    .get(&key)
                    .is_some_and(|look| look.job.ready().is_none())
        }) || self.plan().is_some_and(|p| self.early_waits(p));
        let opening = self.opening.as_ref().map(|(path, _)| {
            let name = path.file_name().unwrap_or(path.as_os_str());
            format!("Opening {}…", name.to_string_lossy())
        });
        let when = |is: bool, text: &str| is.then(|| text.to_owned());
        let plans = self.mode == Mode::Plans;
        let work = [
            opening,
            when(self.make.refresh.is_some(), "Reading the project again…"),
            when(
                matches!(self.offer, Some(Job::Working(_))),
                "Searching the folder…",
            ),
            when(plans && checking, "Checking the selected plan…"),
            when(
                plans && (self.map_job.is_some() || self.map.busy()),
                READING,
            ),
            // Behind the drawer nothing is drawn.
            when(
                plans && self.map.drawing() && !self.enlarged,
                "Drawing the map…",
            ),
        ];
        let now = ui.input(|i| i.time);
        let mut visible = Vec::new();
        for (start, text) in self.waits.iter_mut().zip(work) {
            let Some(text) = text else {
                *start = None;
                continue;
            };
            let left = 0.3 - (now - *start.get_or_insert(now));
            if left > 0.0 {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64(left));
            } else {
                visible.push(text);
            }
        }
        visible
    }

    /// The first of these. The hover says it whole, with everything else.
    fn wait_label(&self, ui: &mut Ui, waits: &[String]) {
        let spin = ui.add(egui::Spinner::new().size(14.0));
        let label = egui::Label::new(&waits[0]).truncate();
        let label = ui.add(label.show_tooltip_when_elided(false));
        spin.union(label).on_hover_ui(|ui| {
            for (i, text) in waits.iter().enumerate() {
                match &self.opening {
                    // It is the first when there is one.
                    Some((path, _)) if i == 0 && text.starts_with("Opening ") => {
                        ui.label(path.display().to_string())
                    }
                    _ => ui.label(text),
                };
            }
            if let Some(layer) = self
                .map
                .reading()
                .filter(|_| waits.iter().any(|w| w == READING))
            {
                ui.label(layer);
            }
        });
    }
}

const READING: &str = "Reading map data…";

fn experimental(ui: &mut Ui) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let long = Tone::Warn.text(ui, EXPERIMENTAL);
    let color = ui.visuals().text_color();
    let galley = ui
        .painter()
        .layout_no_wrap(long.text().to_owned(), font, color);
    let fits = galley.size().x <= ui.available_width();
    let text = if fits {
        long
    } else {
        Tone::Warn.text(ui, SHORTER)
    };
    let label = egui::Label::new(text).truncate();
    let label = ui.add(label.show_tooltip_when_elided(false));
    look::read_as(&label, EXPERIMENTAL);
    if !fits {
        label.on_hover_text(EXPERIMENTAL);
    }
}

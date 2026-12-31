//! What a person chose in the window, kept for the next start.

use super::App;
use super::plans;
use super::settings::{Choices, Settings};
use eframe::egui::{Context, Rect, Vec2, ViewportBuilder, ViewportCommand, vec2};
use ras_gui_core::engine::Description;

/// The window as it was left. Windows chooses where it is.
pub fn viewport(settings: &Settings) -> ViewportBuilder {
    let least = vec2(900.0, 560.0);
    let size = settings.window.map(Vec2::from).filter(|s| s.is_finite());
    ViewportBuilder::default()
        .with_title("RAS Commander Desktop")
        .with_icon(super::icon())
        .with_inner_size(size.unwrap_or(vec2(1360.0, 860.0)).max(least))
        .with_min_inner_size(least)
        .with_maximized(settings.fills_screen)
}

/// Plans that may run at the same time on this computer.
pub(super) fn at_once(choices: &Choices) -> usize {
    let chosen = choices.at_once.map(|n| n.clamp(1, plans::cores()));
    chosen.unwrap_or_else(plans::default_at_once)
}

impl App {
    /// Agent access as it was left, on before anything else goes on.
    pub fn start_agent_access(&mut self, ctx: &Context) {
        if self.settings.agent_access {
            self.set_agent_access(true, ctx);
        }
    }

    /// Takes the chosen solver and version to solve as, or the usual where those can't run the selected
    /// plan. A solver that isn't there any more stays: it is named, and nothing runs in its place.
    pub(super) fn fit_solver(&mut self) {
        if let Some(usual) = self.description().and_then(Description::default_solver) {
            let gone = |s| self.unfit(s, []).is_some();
            let fits = |s| self.unfit(s, self.plan()).is_none();
            let chosen = self.settings.choices.solver();
            self.solver = chosen.filter(|s| gone(*s) || fits(*s)).unwrap_or(usual);
        }
        let chosen = self.settings.choices.solve_as();
        self.version = chosen.filter(|v| self.not_as(*v, self.plan()).is_none());
        self.fitted = (self.solver, self.version);
    }

    /// Saves what was chosen in this frame. A solver that the program took for a plan is no choice.
    pub(super) fn keep_choices(&mut self, ctx: &Context) {
        let mut now = self.settings.choices.clone();
        if self.fitted.0 != self.solver {
            now.solver = Some(self.solver.flag().into());
        }
        if self.fitted.1 != self.version {
            now.solve_as = self.version.map(|v| v.flag().into());
        }
        self.fitted = (self.solver, self.version);
        if self.at_once != at_once(&now) {
            now.at_once = Some(self.at_once);
        }
        now.hec_ras = self.hec_ras;
        now.hec_ras_version = self.make.release.clone();
        now.follow_hec_ras = self.follow_ras;
        now.threads = self.threads;
        now.plan_panel = self.plan_panel;
        now.layer_panel = self.layer_panel;
        if now != self.settings.choices {
            self.settings.choices = now;
            self.keep_layout(ctx);
        }
    }

    /// Keeps the size of the window once it stands still after a change. One that opened larger than
    /// its screen is made to fit, and the size that is kept stays: it can be from another screen.
    pub(super) fn keep_window(&mut self, ctx: &Context) {
        let zoom = ctx.zoom_factor();
        let (inner, outer, screen, full) = ctx.input(|i| {
            let v = i.viewport();
            let size = |r: Option<Rect>| r.map(|r| r.size() * zoom);
            let screen = v.monitor_size.map(|s| s * zoom);
            (size(v.inner_rect), size(v.outer_rect), screen, v.maximized)
        });
        // One that is minimized has none.
        let Some(inner) = inner else { return };
        let full = full == Some(true);
        let now = Some(inner.round().into());
        let size = if full || now == self.fitted_window {
            self.settings.window
        } else {
            now
        };
        let before = self.window.replace((size, full));
        if before.is_none() && !full {
            let border = outer.map_or(Vec2::ZERO, |o| o - inner);
            let fits = screen.map_or(inner, |s| inner.min(s - border));
            if fits != inner {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(fits / zoom));
                self.fitted_window = Some(fits.round().into());
            }
        }
        if before.is_some_and(|b| b != (size, full)) {
            self.resized = true;
        } else if std::mem::take(&mut self.resized) {
            (self.settings.window, self.settings.fills_screen) = (size, full);
            self.keep_layout(ctx);
        }
    }
}

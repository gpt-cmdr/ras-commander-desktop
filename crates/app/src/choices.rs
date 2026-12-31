//! What a person chose in the window, kept for the next start.

use super::App;
use super::consent;
use super::plans;
use super::settings::{Choices, Settings};
use eframe::egui::{Context, Rect, Vec2, ViewportBuilder, ViewportCommand, vec2};
use ras_gui_core::commands::MAX_THREADS;
use ras_gui_core::engine::{Description, Solver};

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

/// Plans that may run at the same time on this computer, and the threads of each. What was saved can be
/// from one with more cores.
pub(super) fn cores(choices: &Choices) -> (usize, usize) {
    let most = plans::cores();
    let at_once = choices.at_once.map(|n| n.clamp(1, most));
    let threads = choices.threads.unwrap_or(1).clamp(1, most.min(MAX_THREADS));
    (at_once.unwrap_or_else(plans::default_at_once), threads)
}

/// The size of the window, as far as it was seen.
#[derive(Default)]
pub(super) struct Seen {
    /// In the last frame, and whether it filled the screen.
    last: Option<([f32; 2], bool)>,
    /// It changed since it was saved.
    changed: bool,
    /// It was seen without filling the screen, and made to fit then.
    fits: bool,
    /// The size it was given to fit, until a person gives it another one.
    given: Option<[f32; 2]>,
}

impl App {
    /// Agent access as it was left, on before anything else goes on.
    pub fn start_agent_access(&mut self, ctx: &Context) {
        if consent::AGENT_ACCESS.is_on(&self.settings) {
            self.set_agent_access(true, ctx);
        }
    }

    /// Takes the chosen solver and version to solve as, or the usual where those can't run the selected
    /// plan. A solver that isn't there any more stays, and nothing runs in its place.
    pub(super) fn fit_solver(&mut self) {
        if let Some(usual) = self.description().and_then(Description::default_solver) {
            let gone = |s| self.cannot(s, []).is_some();
            let fits = |s| self.cannot(s, self.plan()).is_none();
            let chosen = self.settings.choices.solver();
            self.solver = chosen.filter(|s| gone(*s) || fits(*s)).unwrap_or(usual);
        }
        let chosen = self.settings.choices.solve_as();
        self.version = chosen.filter(|v| self.not_as(*v, self.plan()).is_none());
        self.fitted = (Some(self.solver), Some(self.version));
    }

    /// A person chose it, also where the program had taken the same one.
    pub(super) fn choose_solver(&mut self, solver: Solver) {
        (self.solver, self.hec_ras) = (solver, false);
        self.fitted.0 = None;
    }

    /// What was chosen and is not used for the selected plan, and why. It stays chosen.
    pub(super) fn not_used(&self) -> Vec<String> {
        let chosen = &self.settings.choices;
        let mut all: Vec<_> = self.gone().into_iter().flatten().collect();
        if let Some(s) = chosen.solver()
            && let Some(why) = self.cannot(s, self.plan())
        {
            let mut said = format!("The chosen solver {} can't be used: {why}.", s.flag());
            if s != self.solver {
                said += &format!(" {} takes its place for this plan.", self.solver.flag());
            }
            all.push(said);
        }
        if let Some(v) = chosen.solve_as()
            && let Some(why) = self.not_as(v, self.plan())
        {
            let v = v.release();
            all.push(format!(
                "Not solved as HEC-RAS {v}, which was chosen: {why}."
            ));
        }
        all
    }

    /// Saves what was chosen in this frame. A solver that the program took for a plan is no choice.
    pub(super) fn keep_choices(&mut self, ctx: &Context) {
        let mut now = self.settings.choices.clone();
        if self.fitted.0 != Some(self.solver) {
            now.solver = Some(self.solver.flag().into());
        }
        if self.fitted.1 != Some(self.version) {
            now.solve_as = self.version.map(|v| v.flag().into());
        }
        self.fitted = (Some(self.solver), Some(self.version));
        let before = cores(&now);
        if self.at_once != before.0 {
            now.at_once = Some(self.at_once);
        }
        if self.threads != before.1 {
            now.threads = Some(self.threads);
        }
        now.hec_ras = self.hec_ras;
        now.hec_ras_version = self.make.release.clone();
        now.follow_hec_ras = self.follow_ras;
        (now.no_plan, now.no_layers) = (!self.plan_panel, !self.layer_panel);
        if now != self.settings.choices {
            self.settings.choices = now;
            self.keep_layout(ctx);
        }
    }

    /// Keeps the size of the window once it stands still after a change. One that is larger than its
    /// screen is made to fit, and the size that is kept stays: it can be from another screen.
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
        let size = inner.round().into();
        let seen = &mut self.seen;
        let before = seen.last.replace((size, full)).unwrap_or((size, full));
        if before != (size, full) {
            seen.changed = true;
            if !full && seen.given == Some(before.0) {
                seen.given = None;
            }
        } else if std::mem::take(&mut seen.changed) {
            if !full && seen.given != Some(size) {
                self.settings.window = Some(size);
            }
            self.settings.fills_screen = full;
            self.keep_layout(ctx);
        }
        let seen = &mut self.seen;
        if !full && !std::mem::replace(&mut seen.fits, true) {
            let border = outer.map_or(Vec2::ZERO, |o| o - inner);
            let fits = screen.map_or(inner, |s| inner.min(s - border));
            if fits != inner {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(fits / zoom));
                seen.given = Some(fits.round().into());
            }
        }
    }
}

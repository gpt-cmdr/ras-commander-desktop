//! What a person chose in the window, kept for the next start.

use super::App;
use super::plans;
use super::settings::{Choices, Settings};
use eframe::egui::{Context, Rect, Vec2, ViewportBuilder, ViewportCommand, vec2};
use ras_gui_core::engine::{Description, Solver, Version};

/// The least size of the window, on a screen that has the room.
const LEAST: Vec2 = vec2(900.0, 560.0);
/// The height that the taskbar of Windows takes. Only the size of the whole screen is known here.
const TASKBAR: f32 = 48.0;

/// The window as it was left. Windows chooses where it is. The least size is set once its screen is
/// known.
pub fn viewport(settings: &Settings) -> ViewportBuilder {
    let size = settings.window.map(Vec2::from).filter(|s| s.is_finite());
    ViewportBuilder::default()
        .with_title("RAS Commander Desktop")
        .with_icon(super::icon())
        .with_inner_size(size.unwrap_or(vec2(1360.0, 860.0)).max(LEAST / 2.0))
        .with_maximized(settings.fills_screen)
}

/// Plans that may run at the same time on this computer, and the threads of each. What was saved can be
/// from one with more cores.
pub(super) fn cores(choices: &Choices) -> (usize, usize) {
    let at_once = choices.at_once.map(|n| n.clamp(1, plans::cores()));
    let threads = choices.threads.unwrap_or(1).clamp(1, plans::most_threads());
    (at_once.unwrap_or_else(plans::default_at_once), threads)
}

/// Something that is chosen in the window.
pub(super) enum Chosen {
    Solver(Solver),
    HecRas,
    /// The version to solve as. `None` is the nearest to each plan's.
    SolveAs(Option<Version>),
    /// The HEC-RAS that runs plans. `None` is the one each was authored in.
    Release(Option<String>),
    Follow(bool),
    AtOnce(usize),
    Threads(usize),
    PlanPanel(bool),
    LayerPanel(bool),
}

/// The size of the window, as far as it was seen.
#[derive(Default)]
pub(super) struct Seen {
    /// In the last frame, and whether it filled the screen.
    last: Option<(Vec2, bool)>,
    /// It changed since it was saved.
    changed: bool,
    /// The size of the screen that it was made to fit.
    screen: Vec2,
    /// The size it was given to fit, until a person gives it another one.
    given: Option<Vec2>,
}

impl App {
    /// A person chose it. It counts at once and at the next start. Nothing else changes what is kept:
    /// a solver that the program takes for one plan, or a person for one run, is no choice.
    pub(super) fn choose(&mut self, what: Chosen, ctx: &Context) {
        // What runs the plans is one choice, in two fields.
        self.settings.picked = match what {
            Chosen::Solver(_) | Chosen::HecRas => &["solver", "hec_ras"],
            _ => &[],
        };
        let kept = &mut self.settings.choices;
        match what {
            Chosen::Solver(s) => {
                kept.solver = Some(s.flag().into());
                self.solver = s;
                (self.hec_ras, kept.hec_ras) = (false, false);
            }
            Chosen::HecRas => (self.hec_ras, kept.hec_ras) = (true, true),
            Chosen::SolveAs(v) => {
                kept.solve_as = v.map(|v| v.flag().into());
                self.version = v;
            }
            Chosen::Release(r) => {
                kept.hec_ras_version.clone_from(&r);
                self.make.release = r;
            }
            Chosen::Follow(on) => (self.follow_ras, kept.follow_hec_ras) = (on, on),
            Chosen::AtOnce(n) => (self.at_once, kept.at_once) = (n, Some(n)),
            Chosen::Threads(n) => (self.threads, kept.threads) = (n, Some(n)),
            Chosen::PlanPanel(on) => (self.plan_panel, kept.no_plan) = (on, !on),
            Chosen::LayerPanel(on) => (self.layer_panel, kept.no_layers) = (on, !on),
        }
        self.check_selected(ctx);
        self.keep_layout(ctx);
        self.settings.picked = &[];
    }

    /// Takes the chosen solver and version to solve as, or the usual where those can't run the selected
    /// plan. A solver that isn't there any more stays, and nothing runs in its place.
    pub(super) fn fit_solver(&mut self) {
        let chosen = self
            .settings
            .choices
            .solver()
            .filter(|s| self.unfit(*s, []).is_some() || self.unfit(*s, self.plan()).is_none());
        let usual = || self.description().and_then(Description::default_solver);
        self.solver = chosen.or_else(usual).unwrap_or(self.solver);
        let chosen = self.settings.choices.solve_as();
        self.version = chosen.filter(|v| self.not_as(*v, self.plan()).is_none());
    }

    /// Why the chosen solver and the chosen version to solve as are not there. Until another one is
    /// chosen, nothing runs in their place.
    pub(super) fn gone(&self) -> [Option<String>; 2] {
        let again = |what: String| format!("{what}. Choose another one");
        let unknown = |what, name| {
            again(format!(
                "The saved {what} {name} is not known to this program"
            ))
        };
        let [solver, version] = self.settings.choices.unknown();
        let known = self.description().map(|d| &d.versions);
        let gone = |v: &Version| known.is_some_and(|k| !k.contains(v));
        let gone = self.version.filter(gone).map(Version::release);
        let gone = gone.map(|v| again(format!("This engine does not offer HEC-RAS version {v}")));
        [
            solver.map(|name| unknown("solver", name)),
            version
                .map(|name| unknown("HEC-RAS version", name))
                .or(gone),
        ]
    }

    /// The first of these.
    pub(super) fn choose_again(&self) -> Option<String> {
        self.gone().into_iter().flatten().next()
    }

    /// What was chosen and is not used for the selected plan, and why. It stays chosen.
    pub(super) fn not_used(&self) -> Vec<String> {
        let chosen = &self.settings.choices;
        let gone = self.gone().into_iter().flatten();
        let mut all: Vec<_> = gone.map(|why| format!("{why}.")).collect();
        if let Some(s) = chosen.solver()
            && let Some(why) = self.unfit(s, self.plan())
        {
            let mut said = format!("The chosen solver {} can't be used: {why}.", s.label());
            if s != self.solver {
                said += &format!(" {} takes its place for this plan.", self.solver.label());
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

    /// Keeps the size of the window once it stands still after a change. On each screen it comes to, one
    /// that is larger is made to fit, and the size that is kept stays: it can be from another screen.
    pub(super) fn keep_window(&mut self, ctx: &Context) {
        let zoom = ctx.zoom_factor();
        let (inner, outer, screen, full) = ctx.input(|i| {
            let v = i.viewport();
            let size = |r: Option<Rect>| r.map(|r| r.size() * zoom);
            let screen = v.monitor_size.map_or(Vec2::INFINITY, |s| s * zoom);
            (size(v.inner_rect), size(v.outer_rect), screen, v.maximized)
        });
        // One that is minimized has none.
        let Some(inner) = inner else { return };
        let full = full == Some(true);
        let now = (inner.round(), full);
        let seen = &mut self.seen;
        let before = seen.last.replace(now).unwrap_or(now);
        // Whole dots on the screen are not whole points.
        let given = |size: Vec2| {
            seen.given
                .is_some_and(|g| (g - size).abs().max_elem() <= 1.0)
        };
        if before != now {
            seen.changed = true;
            if !full && given(before.0) {
                seen.given = None;
            }
        } else if std::mem::take(&mut seen.changed) {
            if !full && !given(now.0) {
                self.settings.window = Some(now.0.into());
            }
            self.settings.fills_screen = full;
            self.keep_layout(ctx);
        }
        let seen = &mut self.seen;
        if !full && std::mem::replace(&mut seen.screen, screen) != screen {
            let room = screen - outer.map_or(Vec2::ZERO, |o| o - inner) - vec2(0.0, TASKBAR);
            let least = LEAST.min(room);
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(least / zoom));
            let fits = inner.max(least).min(room);
            if fits != inner {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(fits / zoom));
                seen.given = Some(fits);
            }
        }
    }
}

//! The two switches that let something out of this computer: agent access and the street map. Each is
//! off until a click here turns it on, and at the next start as the last saved click left it.

use super::{App, Notice, look::Tone};
use eframe::egui::{Context, Ui, containers::menu::MenuButton};
use ras_gui_core::consents::{Consent, Consents};

impl App {
    /// A click on one of the two.
    pub(super) fn switch(&mut self, what: Consent, on: bool, ctx: &Context) {
        self.decide(what, on, |app| match what {
            Consent::AgentAccess => app.set_agent_access(on, ctx),
            Consent::StreetMap => app.map.set_streets(on),
        });
    }

    /// Has `act` do in this window what a click says, and then saves how that leaves it.
    pub(super) fn decide(
        &mut self,
        what: Consent,
        on: bool,
        act: impl FnOnce(&mut Self) -> Result<(), String>,
    ) {
        let old = |n: &Notice| matches!(n, Notice::Consent(of, ..) if of.is_none_or(|w| w == what));
        self.notices.retain(|(kind, _)| !old(kind));
        let done = act(self);
        let unsaved = match &self.settings.consents {
            // What doesn't work here may be on in another window, so that stays as it is.
            _ if on && done.is_err() => None,
            Some(kept) => kept.set(what, on).map_err(at(kept)).err(),
            None => on.then(String::new),
        };
        let name = match what {
            Consent::AgentAccess => "Agent access",
            Consent::StreetMap => "The street map",
        };
        let again = !on || done.is_err();
        let word = if on { "on" } else { "off" };
        let said = match done {
            Err(e) => format!("{name} could not be turned {word} here: {e}."),
            _ if unsaved.is_none() => return,
            _ if on => format!(
                "{name} is on, but that could not be saved. The next start may be different."
            ),
            _ => format!("{name} is off in this window. It may be on again at the next start."),
        };
        let details = unsaved.unwrap_or_default();
        self.report(Notice::Consent(Some(what), details, again), said);
    }

    /// At the start, each of the two is as it was left.
    pub fn as_left(&mut self, ctx: &Context) {
        self.start(|app, on| app.set_agent_access(on, ctx));
    }

    /// The same, with what turns agent access on.
    pub(super) fn start(&mut self, access: impl FnOnce(&mut Self, bool) -> Result<(), String>) {
        let kept = self.settings.consents.clone();
        let Some(kept) = kept else { return };
        let (of, details, said) = match kept.left().map_err(at(&kept)) {
            Ok(left) => {
                self.map.streets = left.street_map;
                let done = access(self, left.agent_access);
                let Err(e) = done else { return };
                let said = "Agent access could not be turned on";
                let said = format!("{said}: {e}. The next start tries again.");
                (Some(Consent::AgentAccess), String::new(), said)
            }
            Err(details) => {
                let said = "Agent access and the street map are off. How they were left could not \
                            be read.";
                (None, details, said.into())
            }
        };
        self.report(Notice::Consent(of, details, of.is_some()), said);
    }

    /// Says that the street map is on, wherever its own box is out of sight, and turns it off.
    pub(super) fn street_sign(&mut self, ui: &mut Ui) {
        let word = "Street map: on";
        let text = Tone::Going.text(ui, word);
        let (sign, _) = MenuButton::new(text).ui(ui, |ui| {
            ui.set_max_width(260.0);
            ui.vertical(|ui| ui.label(STREETS));
            if ui.button("Turn the street map off").clicked() {
                self.switch(Consent::StreetMap, false, &ui.ctx().clone());
                // A click does that by itself, a key does not.
                ui.close();
            }
        });
        sign.on_hover_text(STREETS).accessible_name(word);
    }
}

/// What **Details** says of a failure.
fn at(kept: &Consents) -> impl Fn(std::io::Error) -> String {
    move |e| format!("{}\n{e}", kept.file.display())
}

/// What the street map shows to whom.
const STREETS: &str = "Its tiles come from openstreetmap.org, which sees the area on your screen. It \
                       normally stays on at the next start, until you turn it off.";

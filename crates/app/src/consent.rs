//! The two switches that let something out of this computer: agent access and the street map. Each is
//! off until a click here turns it on, and at the next start as the last click in any window left it.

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

    /// Writes how a click leaves it, and then has `act` do it in this window.
    pub(super) fn decide(
        &mut self,
        what: Consent,
        on: bool,
        act: impl FnOnce(&mut Self) -> Result<(), String>,
    ) {
        let old = |n: &Notice| matches!(n, Notice::Consent(of, ..) if of.is_none_or(|w| w == what));
        self.notices.retain(|(kind, _)| !old(kind));
        let kept = self.settings.consents.clone();
        let write = |on| kept.as_ref().map(|k| k.set(what, on).map_err(at(k)));
        let mut written = write(on);
        let done = act(self);
        if on && done.is_err() && written == Some(Ok(())) {
            // What could not be turned on is not left on.
            written = write(false);
        }
        let name = match what {
            Consent::AgentAccess => "Agent access",
            Consent::StreetMap => "The street map",
        };
        let failed = matches!(written, Some(Err(_)));
        let next = [".", ". It may be on again at the next start."][usize::from(failed)];
        let again = failed && !(on && done.is_ok());
        let said = match done {
            Ok(()) if on && (failed || written.is_none()) => {
                format!("{name} is on for this session only, because that could not be saved.")
            }
            Ok(()) if failed => format!("{name} is off in this window{next}"),
            Ok(()) => return,
            Err(e) if on => format!("{name} could not be turned on: {e}{next}"),
            Err(e) => format!("{name} could not be turned off: {e}{next}"),
        };
        let details = written.and_then(Result::err).unwrap_or_default();
        self.report(Notice::Consent(Some(what), details, again), said);
    }

    /// At the start, each of the two is as it was left.
    pub fn as_left(&mut self, ctx: &Context) {
        let Some(kept) = self.settings.consents.clone() else {
            return;
        };
        let (kind, said) = match kept.left().map_err(at(&kept)) {
            Ok(left) => {
                self.map.streets = left.street_map;
                let done = self.set_agent_access(left.agent_access, ctx);
                let Err(e) = done else { return };
                let kind = Notice::Consent(Some(Consent::AgentAccess), String::new(), false);
                (kind, format!("Agent access could not be turned on: {e}."))
            }
            Err(details) => {
                let said = "Agent access and the street map are off. How they were left could not \
                            be read.";
                (Notice::Consent(None, details, false), said.into())
            }
        };
        self.report(kind, said);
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

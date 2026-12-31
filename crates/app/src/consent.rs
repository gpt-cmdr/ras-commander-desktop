//! The two switches that let something out of this computer: agent access and the street map. Each is
//! off until a click here turns it on. It is on at the next start too, until a click turns it off.

use super::look::Tone;
use super::{App, Notice};
use eframe::egui::{Context, Ui, containers::menu::MenuButton};
use ras_gui_core::consents::{Failed, take_back};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Consent {
    AgentAccess,
    StreetMap,
}

impl Consent {
    /// What it is called in its files, and in the window.
    fn names(self) -> [&'static str; 2] {
        match self {
            Self::AgentAccess => ["agent-access", "Agent access"],
            Self::StreetMap => ["street-map", "The street map"],
        }
    }

    /// Whether a person left it on.
    pub(super) fn is_on(self, settings: &super::settings::Settings) -> bool {
        let [file, _] = self.names();
        settings.consents.as_ref().is_some_and(|c| c.is_on(file))
    }
}

impl App {
    /// A click on one of the two. `act` does it in this window. What counts at the next start is
    /// settled before that: meanwhile another window can be told otherwise, and that is the later word.
    pub(super) fn decide(
        &mut self,
        what: Consent,
        on: bool,
        act: impl FnOnce(&mut Self) -> Result<(), String>,
    ) {
        self.notices
            .retain(|(kind, _)| !matches!(kind, Notice::Consent(of, _) if *of == what));
        let [file, name] = what.names();
        let kept = self.settings.consents.clone();
        let (said, failed) = if on {
            let yes = kept.map(|c| c.give(file));
            match (act(self), yes) {
                (Ok(()), Some(Ok(_))) => return,
                (Ok(()), yes) => {
                    let said = format!(
                        "{name} is on for this session only. It could not be kept for the next start."
                    );
                    (said, yes.and_then(Result::err))
                }
                (Err(e), yes) => {
                    let back = yes.and_then(Result::ok).map(|yes| take_back(&yes));
                    let failed = back.and_then(Result::err);
                    let next = failed.as_ref().map_or("", |_| STAYS);
                    (format!("{name} could not be turned on: {e}{next}"), failed)
                }
            }
        } else {
            let failed = kept.and_then(|c| c.withdraw(file).err());
            match (act(self), &failed) {
                (Ok(()), None) => return,
                (Ok(()), Some(_)) => (format!("{name} is off in this window.{STAYS}"), failed),
                (Err(e), _) => {
                    let next = failed.as_ref().map_or("", |_| STAYS);
                    (format!("{name} could not be turned off: {e}{next}"), failed)
                }
            }
        };
        self.say_of(what, said, failed);
    }

    /// Says something of one of the two, until the next click on it.
    pub(super) fn say_of(&mut self, what: Consent, said: String, failed: Option<Failed>) {
        let details = failed.map(|(path, e)| format!("{}\n{e}", path.display()));
        self.report(Notice::Consent(what, details.unwrap_or_default()), said);
    }

    /// Agent access is on again if it was left on.
    pub fn start_agent_access(&mut self, ctx: &Context) {
        if Consent::AgentAccess.is_on(&self.settings)
            && let Err(e) = self.set_agent_access(true, ctx)
        {
            let said = format!("Agent access could not be turned on: {e}");
            self.say_of(Consent::AgentAccess, said, None);
        }
    }

    /// Says that the street map is on, wherever its own box is out of sight, and turns it off.
    pub(super) fn street_sign(&mut self, ui: &mut Ui) {
        let word = "Street map: on";
        let text = Tone::Going.text(ui, word);
        let (sign, _) = MenuButton::new(text).ui(ui, |ui| {
            ui.set_max_width(260.0);
            ui.label(STREETS);
            if ui.button("Turn the street map off").clicked() {
                self.decide(Consent::StreetMap, false, |app| app.map.set_streets(false));
                // A click does that by itself, a key does not.
                ui.close();
            }
        });
        sign.on_hover_text(STREETS).accessible_name(word);
    }
}

/// What is said where a yes could not be taken back.
const STAYS: &str = " It will be on at the next start, because the file that says so could not be \
                     removed. Remove it yourself, or turn this on and off again.";
/// What the street map shows to whom.
const STREETS: &str = "Its tiles come from openstreetmap.org, which sees the area on your screen. It \
                       stays on at the next start until you turn it off.";

//! Looks at plans that are not prepared. HEC-RAS can take hours to prepare a large one, and a plan that
//! no solver of the engine runs is better known before.

use super::checks::{Look, STOPPED, details, old_files};
use super::look::{self, Tone, button};
use super::make::lacks_files;
use super::plans::Lead;
use super::{App, Job};
use eframe::egui::{self, Ui};
use ras_gui_core::engine::{Description, Early, Engine, Version};
use ras_gui_core::project::PlanRow;
use ras_gui_core::refusals;
use ras_gui_core::turns;
use std::collections::HashMap;
use std::path::PathBuf;

/// A plan's text file, and the HEC-RAS version it is to be run as.
type Asked = (PathBuf, Option<Version>);
/// An answer that could not be had says nothing against a plan.
type Found = Vec<(Asked, Result<Early, String>)>;

/// Whether HEC-RAS is still to write the files the engine reads for a plan, or to write them again.
fn unprepared(p: &PlanRow) -> bool {
    lacks_files(p) || old_files(p).is_some()
}

fn asked(p: &PlanRow, version: Option<Version>) -> Asked {
    (p.path.clone(), version)
}

#[derive(Default)]
pub(super) struct EarlyLooks {
    found: HashMap<Asked, Result<Early, String>>,
    pub(super) going: HashMap<Asked, Look<Found>>,
}

impl App {
    fn early_key(&self, p: &PlanRow) -> Asked {
        asked(p, self.version_for(p))
    }

    /// Takes in what the engine found, and has it look at the plans it has not seen yet, the selected
    /// one first.
    pub(super) fn poll_early(&mut self, ctx: &egui::Context) {
        for (key, look) in &mut self.early.going {
            look.job
                .poll_or(|| vec![(key.clone(), Err(STOPPED.into()))]);
        }
        let ended = |_: &Asked, look: &mut Look<Found>| look.job.ready().is_some();
        for (_, look) in self.early.going.extract_if(ended) {
            if let Job::Ready(found) = look.job {
                self.early.found.extend(found);
            }
        }
        let mut plans = self.project.iter().flat_map(|p| &p.plans);
        if !plans.any(unprepared) {
            return;
        }
        // No plan of the project may have files, and then nothing else has asked yet.
        self.ask_about(ctx);
        let can = self.description().is_some_and(|d| d.early_check);
        let (true, Some(engine)) = (can, self.engine.clone()) else {
            return;
        };
        let plans = self.project.iter().flat_map(|p| &p.plans);
        let plans = self.plan().into_iter().chain(plans);
        let plans = plans.filter(|p| unprepared(p));
        let mut new: Vec<Asked> = Vec::new();
        for key in plans.map(|p| self.early_key(p)) {
            if self.early.going.len() + new.len() == turns::LOOKS.at_once {
                break;
            }
            let known = self.early.found.contains_key(&key) || self.early.going.contains_key(&key);
            if !known && !new.contains(&key) {
                new.push(key);
            }
        }
        for key in new {
            let look = self.early_look(&engine, key.clone(), ctx);
            self.early.going.insert(key, look);
        }
    }

    /// Looks at one plan, and at what other versions would make of it when it is refused.
    fn early_look(&self, engine: &Engine, key: Asked, ctx: &egui::Context) -> Look<Found> {
        let versions = self.description().map(|d| d.versions.clone());
        let versions = versions.unwrap_or_default();
        let engine = engine.clone();
        Look::start(ctx, move |wanted| {
            let (plan, version) = key;
            let look = |v| {
                let _turn = turns::LOOKS
                    .turn(false, wanted)
                    .ok_or("nobody waits for this")?;
                let wanted = || wanted.strong_count() > 0;
                engine.early_check(&plan, v, &wanted)
            };
            let mut found = Found::new();
            let first = look(version);
            if first.as_ref().is_ok_and(|e| !e.refusals.is_empty()) {
                // Another version may run it.
                let others = versions.iter().map(|v| Some(*v)).filter(|v| *v != version);
                found.extend(others.map(|v| ((plan.clone(), v), look(v))));
            }
            found.push(((plan, version), first));
            found
        })
    }

    #[cfg(test)]
    pub(super) fn early_going(&self) -> usize {
        self.early.going.len()
    }

    /// Forgets what was found, and asks no more: the files or the engine are others now.
    pub(super) fn forget_early(&mut self) {
        self.early = EarlyLooks::default();
    }

    /// Whether the engine has yet to look at a plan that is not prepared, or to say that it cannot.
    pub(super) fn early_waits(&self, p: &PlanRow) -> bool {
        if self.engine.is_none() || !unprepared(p) {
            return false;
        }
        match self.about.as_ref().and_then(Job::ready) {
            None => true,
            Some(Err(_)) => false,
            Some(Ok(d)) => d.early_check && !self.early.found.contains_key(&self.early_key(p)),
        }
    }

    /// Why no solver runs a plan that is not prepared, when that is known.
    pub(super) fn early(&self, p: &PlanRow) -> Option<&Early> {
        // Once a plan is prepared, the full check has the say.
        if !unprepared(p) {
            return None;
        }
        let found = self.early.found.get(&self.early_key(p))?.as_ref().ok();
        found.filter(|e| !e.refusals.is_empty())
    }

    /// A HEC-RAS version as which nothing was found against a plan.
    pub(super) fn early_other(&self, p: &PlanRow) -> Option<Version> {
        let found = |v: &Version| self.early.found.get(&asked(p, Some(*v)));
        let known = self.description().map(|d: &Description| &d.versions)?;
        let mut free = known.iter().filter(|v| {
            let early = found(v).and_then(|e| e.as_ref().ok());
            early.is_some_and(|e| e.refusals.is_empty()) && self.not_as(**v, [p]).is_none()
        });
        free.next().copied()
    }

    /// Why it is of no use to have a plan prepared, and what to do instead. Whether that is so.
    pub(super) fn early_box(&mut self, ui: &mut Ui, p: &PlanRow, ctx: &egui::Context) -> bool {
        if unprepared(p)
            && let Some(Err(why)) = self.early.found.get(&self.early_key(p))
        {
            ui.weak(format!(
                "The engine could not say yet whether it can run this plan: {why}. Press F5 to ask it again."
            ));
        }
        let Some(early) = self.early(p).cloned() else {
            return false;
        };
        let run_as = self.version_for(p).map(Version::release);
        let other = self.early_other(p);
        let text = match (run_as, other) {
            (Some(v), Some(_)) => format!("No solver of the engine can run this plan as {v}:"),
            _ => "Preparing this plan would not help. No solver of the engine can run it:".into(),
        };
        look::says(ui, Tone::Bad, text);
        for reason in refusals::reasons(&early.refusals) {
            ui.label(format!("• {reason}"));
        }
        ui.push_id("early", |ui| {
            details(ui, &early.refusals.iter().collect::<Vec<_>>());
        });
        if early.geometry_edited_since {
            look::says(
                ui,
                Tone::Warn,
                "The geometry was edited after RAS Mapper last wrote its HDF file, which is what was \
                 looked at. Open the geometry in RAS Mapper and press F5 to have it looked at as \
                 it is now.",
            );
        }
        if let Some(other) = other {
            ui.horizontal_wrapped(|ui| {
                let name = other.release();
                ui.label(format!("Nothing was found against running it as {name}."));
                let leads = self.lead(p) == Lead::Another;
                let button = button(ui, true, &format!("Run as {name}"), leads);
                let hint = "The engine then solves every plan by the rules of that HEC-RAS version";
                if button.on_hover_text(hint).clicked() {
                    self.version = Some(other);
                    self.check_selected(ctx);
                }
            });
        } else {
            self.other_ways(ui, true, ctx);
        }
        true
    }
}

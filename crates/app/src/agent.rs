//! An agent on this computer using the open window, when the user has switched that on.
//!
//! Its calls end in the same functions as the buttons. A run it asks for starts only when the user
//! allows it in the window, and every call is shown and logged.

use super::checks::{Answers, Look, OFFERED, engine_file_hash, needs, refusal_list, runs};
use super::frame;
use super::look::{self, Tone};
use super::{App, Job, Key, Writes};
use eframe::egui::{self, RichText, Ui};
use ras_gui_core::commands::{Command, StartRun};
use ras_gui_core::consents::Consent;
use ras_gui_core::engine::{Assessment, Engine, Feature, OptIn, Record, Solver, Status, Version};
use ras_gui_core::mcp::{Message, Reply, Server};
use ras_gui_core::native::{NativeRun, Outcome, Task, Texts};
use ras_gui_core::project::{Input, PlanRow};
use ras_gui_core::refusals;
use ras_gui_core::stage::contents;
use serde_json::{Value, json};
use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher as _;
use std::io::Write as _;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{SystemTime, UNIX_EPOCH};

type Answer = Result<Reply, String>;
const LOG_ENTRIES: usize = 200;
const REPLACED: &str = "another map was asked for before this one was drawn; ask for it again";
const LOOKED_AT: &str = "not now: The solver is still being looked at. Ask again in a moment.";
/// Log lines a status answer carries.
const LOG_TAIL: usize = 15;
/// The permission name for a plan's HEC-RAS version, which has a switch of its own in the engine.
const RULESET: &str = "ruleset";

/// A run the agent asked for.
#[derive(Clone)]
pub(super) struct Ask {
    /// The plan's number: the list can be read again before the user answers.
    pub plan: String,
    pub solver: Solver,
    pub threads: usize,
    pub follow_ras: bool,
    pub key: Key,
}

struct Entry {
    unix: u64,
    what: String,
    outcome: String,
    ok: bool,
}

/// Private cached answers kept off `self.checks`/`self.looks` while files and engine are hashed.
pub(super) struct PendingVerify {
    pub key: Key,
    pub solver: Solver,
    pub threads: usize,
    pub engine: Engine,
    pub engine_version: String,
    pub checks: Option<Look<Answers>>,
    pub one: Option<Look<Result<Assessment, String>>>,
    pub job: Job<bool>,
}

/// Keeps an approval button bound to the exact ready answer that was already shown enabled when a
/// press began, across mouse, touch, Enter, Space and screen-reader actions.
#[derive(Default)]
pub(crate) struct AllowButton {
    /// Answer token shown enabled on the immediately preceding frame.
    shown_last_frame: Option<u64>,
    /// Cumulative frame number of `shown_this_frame`.
    frame: Option<u64>,
    /// Answer token drawn enabled during the current frame.
    shown_this_frame: Option<u64>,
    /// Answer token and widget ID whose enabled button held keyboard focus, restored if the same
    /// files verify unchanged.
    focused: Option<(u64, egui::Id)>,
}

impl AllowButton {
    pub(crate) fn fingerprint(value: impl std::hash::Hash) -> u64 {
        let mut h = DefaultHasher::new();
        value.hash(&mut h);
        h.finish()
    }

    pub(crate) fn show(&mut self, ui: &mut Ui, token: Option<u64>) -> bool {
        self.show_with(ui, "Allow this run", false, token).1
    }

    pub(crate) fn show_primary(&mut self, ui: &mut Ui, label: &str, token: Option<u64>) -> bool {
        self.show_with(ui, label, true, token).1
    }

    pub(crate) fn show_labeled(
        &mut self,
        ui: &mut Ui,
        label: &str,
        token: Option<u64>,
    ) -> (egui::Response, bool) {
        self.show_with(ui, label, false, token)
    }

    fn show_with(
        &mut self,
        ui: &mut Ui,
        label: &str,
        as_primary: bool,
        token: Option<u64>,
    ) -> (egui::Response, bool) {
        let ctx = ui.ctx().clone();
        let now = ctx.cumulative_frame_nr();
        if self.frame != Some(now) {
            self.shown_last_frame = if self.frame == Some(now.saturating_sub(1)) {
                self.shown_this_frame
            } else {
                None
            };
            self.frame = Some(now);
        }
        self.shown_this_frame = token;

        // Restore keyboard focus when the exact same answer returns after verification.
        if let Some(fp) = token
            && let Some((was_fp, saved_id)) = self.focused
            && was_fp == fp
            && ctx.memory(|m| m.focused()).is_none()
        {
            ctx.memory_mut(|m| m.request_focus(saved_id));
        }

        let id_salt = match token {
            Some(fp) => ("allow-button", label, true, fp),
            None => ("allow-button", label, false, 0u64),
        };
        let response = ui
            .push_id(id_salt, |ui| {
                if as_primary {
                    look::primary(ui, token.is_some(), label)
                } else {
                    ui.add_enabled(token.is_some(), egui::Button::new(label))
                }
            })
            .inner;

        // Track focus so verifying unchanged files keeps keyboard focus without stealing it if the
        // user moved focus elsewhere (such as Decline).
        match token {
            Some(fp) => {
                if response.has_focus() {
                    self.focused = Some((fp, response.id));
                } else if self.focused.is_some_and(|(was, _)| was == fp)
                    || ctx.memory(|m| m.focused()).is_some()
                {
                    self.focused = None;
                }
            }
            None => {
                let current = ctx.memory(|m| m.focused());
                if current.is_some() && current != self.focused.map(|(_, id)| id) {
                    self.focused = None;
                }
            }
        }

        if !response.clicked() {
            return (response, false);
        }
        // Reject presses or screen-reader actions from a frame when this answer was not shown on.
        if token.is_none() || self.shown_last_frame != token {
            return (response, false);
        }
        // Reject OS key-repeat events from Enter/Space held down before the button turned on.
        let key_repeat_only = ui.input(|i| {
            let has_repeat = i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key {
                        key: egui::Key::Enter | egui::Key::Space,
                        pressed: true,
                        repeat: true,
                        ..
                    }
                )
            });
            let has_fresh_key = i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Key {
                        key: egui::Key::Enter | egui::Key::Space,
                        pressed: true,
                        repeat: false,
                        ..
                    }
                )
            });
            let has_pointer = i.pointer.primary_released();
            let has_a11y =
                i.has_accesskit_action_request(response.id, egui::accesskit::Action::Click);
            has_repeat && !has_fresh_key && !has_pointer && !has_a11y
        });
        (response, !key_repeat_only)
    }
}

#[derive(Default)]
pub(super) struct Agent {
    pub snapshots: super::snapshots::Service,
    pub server: Option<Server>,
    #[cfg(windows)]
    channel: Option<ras_gui_core::mcp::channel::Channel>,
    pub ask: Option<Ask>,
    /// Verifies in the background whether an open request's files and engine are unchanged,
    /// keeping the unverified answers private until hashing succeeds.
    pub ask_verify: Option<PendingVerify>,
    /// Remembered across a recheck so the approval card keeps its height.
    ask_thread_limit: Option<u64>,
    keep_mesh: bool,
    pub step: Option<(String, super::steps::Step, Job<Texts>)>,
    allow_button: AllowButton,
    // Native steps from either the window or an agent, including those still queued.
    native: Vec<Approved>,
    // Engine records have only whole seconds. Keep the order of starts in this window as well.
    pub(super) engine_ms: u64,
    pub shown: bool,
    /// The last run asked for was declined.
    declined: bool,
    /// The file it asked to see on the map. Answered once its layers are all drawn.
    map: Option<(PathBuf, Sender<Answer>)>,
    /// How that file loaded.
    loaded: Option<Result<(), String>>,
    /// Whether a picture is being drawn for it. One at a time: each can fill much memory, and goes
    /// on when nobody waits for it any more.
    pub(super) drawing: Arc<AtomicBool>,
    log: Vec<Entry>,
    log_file: Option<PathBuf>,
    pub(super) writing: Option<Writes<Value>>,
}

struct Approved {
    by_agent: bool,
    plan: String,
    step: super::steps::Step,
    since: u64,
    finished: Option<Value>,
    /// Keep following this same run if its files could not yet be kept.
    waiting: Option<PathBuf>,
}

impl Agent {
    // Successful preparation and geometry steps leave files but are omitted from the Runs list.
    pub(super) fn remember_steps(&mut self, plans: &[&PlanRow], task: Task) {
        let step = super::steps::STEPS
            .into_iter()
            .find(|s| s.0 == task)
            .unwrap();
        let since = UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as u64;
        self.native
            .retain(|a| a.by_agent || a.finished.is_none() || a.waiting.is_some());
        self.native.extend(plans.iter().map(|p| Approved {
            by_agent: false,
            plan: p.number.clone(),
            step,
            since,
            finished: None,
            waiting: None,
        }));
    }

    pub(super) fn another_project(&mut self) {
        self.native.clear();
        self.engine_ms = 0;
        self.declined = false;
    }
    pub fn asking(&self) -> bool {
        self.ask.is_some() || self.step.is_some()
    }

    pub fn verifying(&self, key: &Key) -> bool {
        self.ask_verify.as_ref().is_some_and(|v| v.key == *key)
    }

    pub fn clear_ask(&mut self) {
        self.ask = None;
        self.ask_verify = None;
        self.ask_thread_limit = None;
        self.allow_button = AllowButton::default();
    }

    pub fn new(log_file: Option<PathBuf>) -> Self {
        Self {
            log_file,
            ..Self::default()
        }
    }

    fn record(&mut self, ctx: &egui::Context, what: String, outcome: &Result<(), String>) {
        let unix = SystemTime::now().duration_since(UNIX_EPOCH);
        let entry = Entry {
            unix: unix.map_or(0, |d| d.as_secs()),
            what,
            ok: outcome.is_ok(),
            outcome: outcome.clone().err().unwrap_or_else(|| "done".into()),
        };
        if let Some(path) = &self.log_file {
            let line = json!({"unix": entry.unix, "call": entry.what, "outcome": entry.outcome});
            let log = self.writing.get_or_insert_with(|| {
                let path = path.clone();
                Writes::new(ctx, move |line| {
                    path.parent()
                        .map_or(Ok(()), std::fs::create_dir_all)
                        .and_then(|()| {
                            let mut file = std::fs::OpenOptions::new();
                            writeln!(file.create(true).append(true).open(&path)?, "{line}")
                        })
                        .map_err(|e| format!("Could not save the agent log: {e}"))
                })
            });
            if log.queue.send(line).is_err() {
                ctx.request_repaint();
            }
        }
        self.log.push(entry);
        let extra = self.log.len().saturating_sub(LOG_ENTRIES);
        self.log.drain(..extra);
    }
}

/// Draws a picture, and says so when that breaks down.
pub(super) fn drawn(draw: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<Vec<u8>, String> {
    std::panic::catch_unwind(AssertUnwindSafe(draw))
        .unwrap_or_else(|_| Err("drawing the picture broke down; ask for it again".into()))
}

fn permission_names(o: &OptIn) -> Vec<String> {
    let ruleset = o.ruleset.then(|| RULESET.to_owned());
    o.keys.iter().cloned().chain(ruleset).collect()
}

fn permission(names: &[String]) -> OptIn {
    OptIn {
        keys: names.iter().filter(|n| *n != RULESET).cloned().collect(),
        ruleset: names.iter().any(|n| n == RULESET),
    }
}

fn refused(features: &[Feature]) -> Vec<String> {
    let text = |f: &Feature| format!("{}: {}", f.key, f.detail);
    features.iter().map(text).collect()
}

fn status(status: Status) -> &'static str {
    match status {
        Status::Starting => "starting",
        Status::Running => "running",
        Status::Unknown => "unknown",
        Status::Written => "completed",
        Status::Refused => "refused",
        Status::Failed => "failed",
        Status::Cancelled => "cancelled",
    }
}

fn run_json(r: &Record) -> Value {
    json!({
        "run": r.folder.file_name().unwrap_or_default().to_string_lossy(),
        "status": status(r.status),
        "has_results": r.output.is_some(),
        "plan": r.plan,
        "results": r.output,
        "message": r.message,
        "step": "compute",
        "solver_that_ran": r.solver(),
        "solver_asked_for": r.asked(),
        "solver_name": r.solver_text(), "execution": r.execution(),
        "solved_as_hec_ras": r.solved_as().map(Version::release),
        "followed_hec_ras_exactly": r.follows_ras(),
        "steps_taken_again": r.steps_redone(),
        "steps_kept_unconverged": r.steps_not_converged(),
        "compute_seconds": r.compute_seconds(),
        "parts_took": r.took(),
        "wall_seconds": r.wall_seconds,
        "accuracy_tier": r.accuracy_tier(),
        "unqualified": r.unqualified(),
        "omitted_outputs": r.omitted,
        "folder": r.folder,
    })
}

/// The name of a run of HEC-RAS for agents. No run of the engine has such a name.
fn hec_ras_name(r: &NativeRun) -> String {
    format!("hec-ras-{}", r.name())
}

/// HEC-RAS did not fail where only its files could not be kept.
fn hec_ras_status(r: &NativeRun) -> &'static str {
    match r.outcome() {
        Outcome::NotKeptYet => "not_kept_yet",
        Outcome::NotKept => "not_kept",
        Outcome::Ended(ended) => status(ended),
    }
}

fn hec_ras_json(r: &NativeRun) -> Value {
    json!({
        "keep_mesh": r.mesh_kept,
        "run": hec_ras_name(r),
        "status": hec_ras_status(r),
        "plan": r.plan,
        "task": r.task,
        "computed_by_hec_ras": r.hec_ras,
        "results": r.output,
        "message": r.why().or(r.not_kept.as_deref()),
        "hec_ras_messages": r.messages,
        "snapshot_error": r.snapshot_error,
        "hec_ras_wrote_but_not_kept": r.not_kept,
        "wall_seconds": r.seconds,
        "folder": r.folder,
    })
}

impl App {
    #[cfg(windows)]
    pub fn agent_channel(
        &mut self,
        channel: std::io::Result<ras_gui_core::mcp::channel::Channel>,
        ctx: &egui::Context,
    ) {
        match channel {
            Ok(channel) => {
                if let Some(server) = &self.agent.server {
                    channel.allow(server);
                }
                let ctx = ctx.clone();
                channel.ready(move || ctx.request_repaint());
                self.agent.channel = Some(channel);
            }
            Err(e) => self.report(
                super::Notice::General,
                format!("The local agent connection could not start. {e}"),
            ),
        }
    }

    pub(super) fn set_agent_access(&mut self, on: bool, ctx: &egui::Context) -> Result<(), String> {
        if on == self.agent.server.is_some() {
            return Ok(());
        }
        let mut done = Ok(());
        if on {
            let ctx = ctx.clone();
            match Server::routed(move || ctx.request_repaint(), self.agent.snapshots.route()) {
                Ok(server) => {
                    #[cfg(windows)]
                    if let Some(channel) = &self.agent.channel {
                        channel.allow(&server);
                    }
                    self.agent.server = Some(server);
                }
                Err(e) => done = Err(e),
            }
        } else if let Some(server) = self.agent.server.take() {
            self.stop_server(server);
            self.forget_calls();
        }
        let what = if on {
            "access switched on"
        } else {
            "access switched off"
        };
        self.agent.record(ctx, what.into(), &done);
        done
    }

    /// Lets go of the calls that still wait for an answer.
    pub(super) fn forget_calls(&mut self) {
        #[cfg(windows)]
        if let Some(channel) = &self.agent.channel {
            channel.deny();
        }
        self.agent.snapshots.disconnect();
        self.agent.clear_ask();
        self.agent.step = None;
        self.agent.native.clear();
        self.agent.map = None;
        self.agent.loaded = None;
    }

    pub(super) fn answer_agent(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        if let Some(channel) = &self.agent.channel
            && ctx.input(|i| i.focused)
        {
            channel.focused();
        }
        if self.agent.server.as_ref().is_some_and(Server::is_done) {
            // It ended without being switched off.
            self.agent.server = None;
            self.forget_calls();
            let said = "Agent access stopped unexpectedly. Switch it on again to retry.";
            let kind = super::Notice::Consent(Some(Consent::AgentAccess), String::new(), true);
            self.report(kind, said.into());
            return;
        }
        if let Some(e) = Writes::error(&mut self.agent.writing) {
            self.agent.log_file = None;
            self.agent.writing = None;
            self.report(super::Notice::General, e);
        }
        for (what, outcome) in self.agent.snapshots.reports() {
            if what == "automatic snapshot"
                && let Err(why) = &outcome
            {
                self.report(super::Notice::Project, why.clone());
            }
            self.agent.record(ctx, what, &outcome);
        }
        let messages = self.agent.server.as_ref().map(Server::messages);
        for message in messages.unwrap_or_default() {
            match message {
                Message::Rejected(why) => {
                    self.agent.record(ctx, "request".into(), &Err(why));
                }
                Message::Call {
                    command,
                    arguments,
                    name,
                    reply,
                } => {
                    let what = match arguments.as_object() {
                        Some(a) if !a.is_empty() => format!("{name} {arguments}"),
                        _ => name,
                    };
                    let answer = if let Command::ViewMap { run } = command {
                        match self.agent_map(run.as_deref(), ctx) {
                            Ok(file) => {
                                self.agent.record(ctx, what, &Ok(()));
                                // Answered when the layers are read. An earlier wait ends here.
                                let earlier = self.agent.map.replace((file, reply));
                                if let Some((_, reply)) = earlier {
                                    let _ = reply.send(Err(REPLACED.into()));
                                }
                                self.agent.loaded = None;
                                continue;
                            }
                            Err(e) => Err(e),
                        }
                    } else {
                        self.perform(command, ctx)
                    };
                    let outcome = answer.as_ref().map(|_| ()).map_err(Clone::clone);
                    self.agent.record(ctx, what, &outcome);
                    let _ = reply.send(answer);
                }
            }
        }
    }

    /// Why an agent can't be told anything about a project now.
    fn without_project(&self) -> Option<String> {
        let none = "no project is open in the window".to_owned();
        match &self.opening {
            Some(_) => self.being_read().map(|why| format!("not now: {why}")),
            None => self.project.is_none().then_some(none),
        }
    }

    pub(super) fn perform(&mut self, command: Command, ctx: &egui::Context) -> Answer {
        if let Some(why) = self.without_project() {
            return Err(why);
        }
        match command {
            Command::ProjectState => {
                self.tools(ctx);
                Ok(self.project_json().into())
            }
            Command::SelectPlan { plan } => {
                let i = self.plan_index(plan.as_deref())?;
                self.select(i, ctx);
                Ok(json!({"selected": self.plan().map(|p| p.number.clone())}).into())
            }
            Command::StartRun(run) => self.ask_to_run(&run, ctx),
            Command::RunStatus { run: Some(name) } => {
                let hec_ras = self.hec_ras_run_named(&name).map(hec_ras_json);
                let run = hec_ras.map_or_else(|| self.run_named(&name).map(run_json), Ok)?;
                Ok(run.into())
            }
            Command::RunStatus { run: None } => Ok(self.status_json().into()),
            Command::Snapshot(_) | Command::ViewMap { .. } => Err("not here".into()),
        }
    }

    fn run_named(&self, name: &str) -> Result<&Record, String> {
        let mut runs = self
            .running
            .iter()
            .filter_map(|a| a.run.resumed())
            .chain(&self.runs);
        runs.find(|r| r.folder.file_name().is_some_and(|f| f == name))
            .ok_or_else(|| format!("no run named {name}"))
    }

    fn hec_ras_run_named(&self, name: &str) -> Option<&NativeRun> {
        let mut runs = self.project.iter().flat_map(|p| &p.hec_ras_runs);
        runs.find(|r| hec_ras_name(r) == name)
    }

    pub(super) fn plan_index(&self, number: Option<&str>) -> Result<usize, String> {
        let Some(number) = number else {
            return Ok(self.selected);
        };
        let plans = self.project.iter().flat_map(|p| &p.plans);
        let mut numbers = plans.map(|p| p.number.as_str());
        numbers
            .position(|n| n.eq_ignore_ascii_case(number))
            .ok_or_else(|| format!("this project has no plan {number}"))
    }

    /// Forgets cached answers while keeping an already-assessed agent request's answer private
    /// until a background content check confirms its files and engine did not change.
    pub(super) fn forget_keeping_agent(&mut self, ctx: &egui::Context) {
        let kept = self.agent.ask.as_ref().and_then(|ask| {
            let i = self.plan_index(Some(&ask.plan)).ok()?;
            let plan = self.project.as_ref()?.plans.get(i)?;
            let Input::Ready {
                path, companions, ..
            } = &plan.input
            else {
                return None;
            };
            let engine = self.engine.clone()?;
            let engine_version = self.description()?.version.clone();
            if *path != ask.key.input || self.version_for(plan) != ask.key.version {
                return None;
            }
            let seen = self
                .answer(&ask.key, ask.solver)?
                .as_ref()
                .ok()?
                .looked_at?;
            Some((
                ask.key.clone(),
                ask.solver,
                ask.threads,
                engine,
                engine_version,
                path.clone(),
                companions.clone(),
                seen,
            ))
        });
        let moved = kept.and_then(
            |(old, solver, threads, engine, engine_version, input, companions, seen)| {
                let checks = self.checks.remove(&old).filter(|l| l.job.ready().is_some());
                let one = self
                    .looks
                    .remove(&(old, solver))
                    .filter(|l| l.job.ready().is_some());
                let was_exe_hash = one
                    .as_ref()
                    .and_then(|l| l.engine_hash.get().copied().flatten())
                    .or_else(|| {
                        checks
                            .as_ref()
                            .and_then(|l| l.engine_hash.get().copied().flatten())
                    })?;
                Some((
                    solver,
                    threads,
                    engine,
                    engine_version,
                    was_exe_hash,
                    input,
                    companions,
                    seen,
                    checks,
                    one,
                ))
            },
        );
        self.forget_answers();
        if let (
            Some((
                solver,
                threads,
                engine,
                engine_version,
                was_exe_hash,
                input,
                companions,
                seen,
                checks,
                one,
            )),
            Some(ask),
        ) = (moved, &mut self.agent.ask)
        {
            ask.key.read = self.read;
            let key = ask.key.clone();
            let exe = engine.exe.clone();
            self.agent.ask_verify = Some(PendingVerify {
                key,
                solver,
                threads,
                engine,
                engine_version,
                checks,
                one,
                job: Job::start(ctx, move || {
                    contents(&input, &companions) == seen
                        && engine_file_hash(&exe) == Some(was_exe_hash)
                }),
            });
        }
    }

    /// Restores a private cached answer only when background verification confirms the files,
    /// engine, version, solver, threads and release all still match; otherwise asks the engine.
    pub(super) fn poll_agent_verify(&mut self, ctx: &egui::Context) {
        let Some(pending) = &mut self.agent.ask_verify else {
            return;
        };
        pending.job.poll_or(|| false);
        let Some(same) = pending.job.ready().copied() else {
            return;
        };
        let pending = self.agent.ask_verify.take().unwrap();
        let still_matches = same
            && self.engine.as_ref() == Some(&pending.engine)
            && self
                .description()
                .is_some_and(|d| d.version == pending.engine_version)
            && self.agent.ask.as_ref().is_some_and(|ask| {
                let release_same = self
                    .plan_index(Some(&ask.plan))
                    .ok()
                    .and_then(|i| self.project.as_ref()?.plans.get(i))
                    .is_some_and(|p| self.version_for(p) == pending.key.version);
                ask.key == pending.key
                    && ask.solver == pending.solver
                    && ask.threads == pending.threads
                    && release_same
            });
        if still_matches {
            if let Some(checks) = pending.checks {
                self.checks.insert(pending.key.clone(), checks);
            }
            if let Some(one) = pending.one {
                self.looks.insert((pending.key, pending.solver), one);
            }
            return;
        }
        if let Some(ask) = self.agent.ask.as_ref() {
            self.check(ask.key.clone(), ctx);
        }
        self.check_selected(ctx);
    }

    /// Asks the engine again when the plan of an open request has other files by now.
    pub(super) fn look_again_for_agent(&mut self, ctx: &egui::Context) {
        let Some(ask) = &self.agent.ask else { return };
        let plan = self.plan_index(Some(&ask.plan)).ok();
        let plan = plan.and_then(|i| self.project.as_ref()?.plans.get(i));
        let Some(now) = plan.and_then(|p| self.key_of(p)) else {
            return;
        };
        if !now.same_files(&ask.key) {
            let key = Key {
                input: now.input,
                read: now.read,
                ..ask.key.clone()
            };
            if let Some(ask) = &mut self.agent.ask {
                ask.key = key.clone();
            }
            self.agent.ask_verify = None;
            self.check(key, ctx);
        }
    }

    fn ask_to_run(&mut self, run: &StartRun, ctx: &egui::Context) -> Answer {
        if self.agent.asking() {
            return Err("an earlier run is still waiting for approval".into());
        }
        let task = super::steps::STEPS
            .into_iter()
            .find(|(_, key, _)| Some(*key) == run.step.as_deref());
        let task = task.filter(|(t, _, _)| *t != Task::Compute || self.hec_ras);
        if let Some(step @ (task, ..)) = task {
            if run.solver.is_some()
                || run.threads.is_some()
                || run.follow_hec_ras_exactly.is_some()
                || !run.allow_unqualified.is_empty()
            {
                return Err("Only engine runs take solver options".into());
            }
            self.tools(ctx);
            let i = self.plan_index(run.plan.as_deref())?;
            let project = self.project.as_ref().unwrap();
            let p = project.plans.get(i).ok_or("No plan selected")?;
            if let Some(why) = self.step_block(p, task) {
                return Err(format!("not now: {why}"));
            }
            let (prj, path) = (project.path.clone(), p.path.clone());
            let applies = self.mesh_applies(p, task, None);
            if run.keep_mesh == Some(true) && !applies {
                return Err("Keeping a mesh needs a HEC-RAS step with a 2D area.".into());
            }
            let problem = self.mesh_problem().filter(|_| applies).map(str::to_owned);
            if run.keep_mesh == Some(true)
                && let Some(why) = &problem
            {
                return Err(why.clone());
            }
            self.agent.keep_mesh =
                applies && problem.is_none() && run.keep_mesh.unwrap_or_else(|| p.kept_mesh());
            self.agent.declined = false;
            self.agent.allow_button = AllowButton::default();
            let read = Job::start(ctx, move || Texts::of(&prj, &path));
            self.agent.step = Some((p.number.clone(), step, read));
            return Ok(json!({"state":"awaiting_approval","step":run.step,
                "keep_mesh":applies.then_some(self.agent.keep_mesh), "reason":problem})
            .into());
        }
        if run.keep_mesh.is_some() {
            return Err("keep_mesh is for HEC-RAS steps only.".into());
        }
        let looked = self.tools(ctx).is_some();
        let hec_ras = looked.then(|| self.native_problem());
        let known =
            |name: &str| Solver::from_flag(name).ok_or_else(|| format!("no solver named {name}"));
        let named = run.solver.as_deref().map(known).transpose()?;
        let plan = self.plan_index(run.plan.as_deref())?;
        // Before that, nobody can say which solver the plan gets, or whether it can follow HEC-RAS.
        self.ask_about(ctx);
        match self.about.as_ref().map(Job::ready) {
            None => return Err("the Fast Unsteady Engine was not found".into()),
            Some(None) => return Err(LOOKED_AT.into()),
            Some(Some(Err(e))) => {
                return Err(format!("the engine did not say what it can do: {e}"));
            }
            Some(Some(Ok(_))) => {}
        }
        self.select(plan, ctx);
        // The window can show another solver for this plan than for the one before.
        let solver = named.unwrap_or(self.solver);
        let [no_solver, no_version] = self.gone();
        if let Some(why) = no_solver.filter(|_| named.is_none()).or(no_version) {
            return Err(format!("{why} in the window"));
        }
        let plan = self.plan().ok_or("this project lists no plans")?;
        if let Some(why) = self.not_now(&[plan]) {
            return Err(format!("not now: {why}"));
        }
        if let Some(why) = self.unfit(solver, [plan]) {
            return Err(format!(
                "this plan cannot run with {}: {why}",
                solver.flag()
            ));
        }
        if run.follow_hec_ras_exactly == Some(true) && !self.can_follow(plan) {
            return Err(
                "follow_hec_ras_exactly is for plans with 2D areas, on an engine from 0.7".into(),
            );
        }
        let follow_ras = run.follow_hec_ras_exactly.unwrap_or(self.follow_ras);
        let follow_ras = follow_ras && self.can_follow(plan);
        let useless = self.early(plan).map(|e| {
            let why = refused(&e.refusals).join("; ");
            let run_as = self.version_for(plan).map(Version::release);
            let run_as = run_as.map(|v| format!(" as HEC-RAS {v}"));
            let hint = match self.early_other(plan) {
                Some(v) => format!(
                    "Nothing was found against running it as {}, which the person can choose in the \
                     window",
                    v.release()
                ),
                None => match &hec_ras {
                    Some(None) => "HEC-RAS can run it".into(),
                    Some(Some(why)) => format!("Only HEC-RAS can run it. {why}"),
                    None => "HEC-RAS can run it if it is installed, which is still being looked at".into(),
                },
            };
            format!(
                "this plan is not prepared, and no solver of the engine could run it{} if it were: \
                 {why}. {hint}.",
                run_as.unwrap_or_default()
            )
        });
        let plan = plan.number.clone();
        let key = Key {
            allowed: permission(&run.allow_unqualified),
            ..self
                .key()
                .ok_or_else(|| useless.unwrap_or_else(|| "this plan has no input file".into()))?
        };
        self.check(key.clone(), ctx);
        if let Some(answer) = self.answer(&key, solver) {
            let no_refusal =
                |e| format!("the engine could not check this plan, so it may run: {e}");
            let a = answer.as_ref().map_err(no_refusal)?;
            if !a.supported {
                let names = a.opt_in.as_ref().map(permission_names).unwrap_or_default();
                let hint = if names.is_empty() {
                    String::new()
                } else {
                    format!(" It would run with allow_unqualified {names:?}.")
                };
                let both = |s: Solver| format!("{} ({})", s.flag(), s.label());
                let others = OFFERED.into_iter().filter(|s| *s != solver);
                let others = others.filter_map(|s| {
                    let a = runs(self.answer(&key, s)?)?;
                    let names = permission_names(needs(a).unwrap_or(&key.allowed));
                    Some(match names.is_empty() {
                        true => both(s),
                        false => format!("{} with allow_unqualified {names:?}", both(s)),
                    })
                });
                let others = others.collect::<Vec<_>>().join(", ");
                let others = match others.is_empty() {
                    true => others,
                    false => format!(" Other solvers that would run it: {others}."),
                };
                let why = refused(&a.blocking).join("; ");
                return Err(format!(
                    "the engine refuses this plan with {}: {why}.{hint}{others}",
                    solver.flag()
                ));
            }
        }
        self.agent.declined = false;
        self.agent.clear_ask();
        self.agent.ask = Some(Ask {
            plan,
            solver,
            threads: run.threads.unwrap_or(self.threads),
            follow_ras,
            key,
        });
        let (word, name) = (solver.flag(), solver.label());
        Ok(json!({"state": "awaiting_approval", "solver": word, "solver_name": name}).into())
    }

    // Freeze a finished answer before a later run can replace this plan's files.
    pub(super) fn finish_steps(&mut self) {
        let Some(project) = &self.project else { return };
        for a in &mut self.agent.native {
            if a.finished.is_some() && a.waiting.is_none() || !self.make.over(&a.plan) {
                continue;
            }
            let p = project.plans.iter().find(|p| p.number == a.plan);
            let (task, key, _) = a.step;
            let job = self.make.jobs.get(&a.plan).map_or("", String::as_str);
            let latest = project.hec_ras_runs.iter().find(|r| {
                r.plan == a.plan
                    && r.task == task
                    && match &a.waiting {
                        Some(folder) => r.folder == *folder,
                        None => r.is_of(job),
                    }
            });
            if a.waiting.is_some() && latest.is_some_and(|r| r.waits) {
                continue;
            }
            let file = match (task, p) {
                // One without its DSS file still has its results.
                _ if latest.is_some_and(|r| r.waits || r.status() != Status::Written) => None,
                (Task::Compute, _) => latest.and_then(|r| r.output.as_ref()),
                (Task::Geometry, Some(p)) => p
                    .tables
                    .iter()
                    .flat_map(|v| v.iter())
                    .find(|f| f.started_ms >= Some(a.since) && f.attempt.is_some())
                    .map(|f| &f.path),
                (Task::Prepare, Some(p))
                    if p.prepared_by.is_some() && p.input_ms >= Some(a.since) =>
                {
                    match &p.input {
                        Input::Ready { path, .. } => Some(path),
                        _ => None,
                    }
                }
                _ => None,
            };
            let file = file.filter(|f| {
                a.waiting
                    .as_deref()
                    .is_none_or(|dir| f.parent() == Some(dir))
            });
            a.waiting = latest.filter(|r| r.waits).map(|r| r.folder.clone());
            let mut result = latest.map(hec_ras_json).unwrap_or_else(|| {
                let why = self.make.problem_for(&a.plan);
                let end = match (file, why) {
                    (Some(_), _) => "completed",
                    (_, Some(_)) => "failed",
                    _ => "cancelled",
                };
                json!({"plan":a.plan,"status":end,"message":why,"keep_mesh":null})
            });
            if let Some(p) = p.filter(|p| p.two_d == Some(true)) {
                result["keep_mesh"] = json!(match (latest, task) {
                    (Some(r), _) => r.mesh_kept,
                    (None, Task::Geometry) if file.is_some() =>
                        super::steps::tables(p).and_then(|f| f.mesh_kept),
                    (None, Task::Prepare) if file.is_some() => p.input_mesh,
                    _ => None,
                });
            }
            result["step"] = json!(key);
            result["made"] = json!(file);
            a.finished = Some(result);
        }
    }

    fn status_json(&self) -> Value {
        let mut result = self.engine_status();
        let agent = &self.agent;
        let asking = agent
            .step
            .as_ref()
            .map(|(p, s, _)| (p, s.1))
            .or_else(|| agent.ask.as_ref().map(|a| (&a.plan, "compute")));
        if let Some((plan, step)) = asking {
            result["plan"] = json!(plan);
            result["step"] = json!(step);
        }
        let mut steps = Vec::new();
        for a in &self.agent.native {
            let now = self.make.stage(&a.plan);
            steps.push(a.finished.clone().unwrap_or_else(|| {
                json!({
                    "plan":a.plan,"step":a.step.1,
                    "status":if now==Some(false){"waiting"}else{"running"},
                    "doing":self.make.now().filter(|_|now==Some(true))
                })
            }));
        }
        let pending = agent.native.iter().rposition(|a| a.finished.is_none());
        if !steps.is_empty() {
            result["steps"] = json!(steps);
        }
        if asking.is_some() || (pending.is_none() && (agent.declined || self.busy())) {
            return result;
        }
        let mut last = steps.last();
        let mut native;
        if let Some(i) = pending {
            last = Some(&steps[i]);
        } else {
            let engine = self
                .runs
                .first()
                .map(|r| agent.engine_ms.max(r.started_unix.saturating_mul(1000)));
            let approved = agent.native.last().map(|a| a.since);
            if let Some(r) = self.project.as_ref().and_then(|p| p.hec_ras_runs.first())
                && Some(r.started_ms) > engine.max(approved)
            {
                native = hec_ras_json(r);
                native["step"] = json!(
                    super::steps::STEPS
                        .iter()
                        .find(|s| s.0 == r.task)
                        .map(|s| s.1)
                );
                last = steps
                    .iter()
                    .find(|s| s["run"] == native["run"])
                    .or(Some(&native));
            } else if engine > approved {
                return result;
            }
        }
        if let Some(last) = last {
            result["plan"] = last["plan"].clone();
            result["step"] = last["step"].clone();
            if pending.is_some() {
                result["state"] = json!("running");
                result.as_object_mut().unwrap().remove("latest");
            } else {
                result["state"] = json!(if last["status"] == "unknown" {
                    "unknown"
                } else {
                    "finished"
                });
                result["latest"] = last.clone();
            }
        }
        result
    }

    fn engine_status(&self) -> Value {
        let comparing = self.all_comparing();
        if !self.running.is_empty() {
            let runs = self.running.iter().map(|a| {
                let tail = a.log.len().saturating_sub(LOG_TAIL);
                let now = a.run.standing();
                json!({
                    "plan": a.run.plan,
                    "solver": a.run.solver.flag(),
                    "solver_name": a.run.solver.label(),
                    "status": "running", "step":"compute", "has_results": false,
                    "seconds": a.run.started.elapsed().as_secs(),
                    "stage": now.stage.words(),
                    "progress": now.share,
                    "written": now.written,
                    "doing": now.text(),
                    "log": a.log.range(tail..).collect::<Vec<_>>(),
                })
            });
            // The person can start others while an agent waits for a yes.
            let asked = self.agent.asking();
            let all = self.overall();
            return json!({
                "state": if asked { "awaiting_approval" } else { "running" },
                "declined": self.agent.declined,
                "runs": runs.collect::<Vec<_>>(),
                "finished": all.done,
                "comparing": comparing,
                "waiting": self.queue.len(),
                "overall": all.text(),
            });
        }
        if self.agent.asking() {
            return json!({"state": "awaiting_approval", "comparing": comparing});
        }
        if self.agent.declined {
            return json!({"state": "declined", "comparing": comparing});
        }
        match self.runs.first() {
            Some(r) => {
                json!({"state": if r.status==Status::Unknown{"unknown"}else{"finished"},
                       "comparing": comparing, "latest": run_json(r)})
            }
            None => json!({"state": "idle", "comparing": comparing}),
        }
    }

    fn project_json(&self) -> Value {
        let Some(project) = &self.project else {
            return Value::Null;
        };
        let plans: Vec<Value> = project
            .plans
            .iter()
            .map(|p| {
                let (input, missing, passed_over, edited) = match &p.input {
                    Input::Ready {
                        path,
                        passed_over,
                        newer_sources,
                        ..
                    } => (Some(path), None, passed_over.as_ref(), &newer_sources[..]),
                    Input::Missing { reason, .. } => (None, Some(reason), None, &[][..]),
                };
                json!({"plan": p.number, "title": p.title, "flow": p.flow_kind,
                       "steps":self.steps_json(p),
                       "current": p.current, "window": p.window, "authored_in_hec_ras": p.authored_in, "input": input,
                       "no_input_because": missing, "newer_input_not_used_because": passed_over,
                       "edited_since_input": edited, "hec_ras_results": p.native_results,
                       "newer_hec_ras_results_not_used_because":
                           (!p.results_not_read.is_empty()).then(|| p.results_not_read.join("; ")),
                       "hec_ras_also_wrote": p.also_written,
                       "hec_ras_wrote_but_not_kept": p.not_kept, "hec_ras_messages": p.messages,
                       "hec_ras_messages_when_prepared": p.input_messages,
                       "hec_ras_failed_because": self.make.failed.get(&p.number),
                       "cannot_run_even_if_prepared": self.early(p).map(|e| json!({
                           "as_hec_ras": self.version_for(p).map(Version::release),
                           "because": refused(&e.refusals),
                           "nothing_found_as_hec_ras": self.early_other(p).map(Version::release),
                       }))})
            })
            .collect();
        let key = self.key();
        let answers = key.as_ref().and_then(|k| self.answers(k));
        let answer = |solver: Solver| {
            let (_, answer) = answers.as_ref()?.iter().find(|(s, _)| *s == solver)?;
            Some(match answer {
                Err(e) => json!({"can_run": null, "error": e}),
                Ok(a) => json!({
                    "can_run": a.supported,
                    "refuses": refused(&a.blocking),
                    "cleared_by_same_permission":
                        a.cleared_too.iter().map(|f| &f.key).collect::<Vec<_>>(),
                    "needs": a.opt_in.as_ref().map(permission_names),
                    "known_differences": a.differs.iter().map(|(key, what)| format!("{key}: {what}"))
                        .collect::<Vec<_>>(),
                    "omitted_outputs": a.omitted.iter().map(|o| &o.what).collect::<Vec<_>>(),
                }),
            })
        };
        // The engine was not asked about those that do not fit the plan.
        let unfit = |solver: Solver| {
            let why = self
                .unfit(solver, self.plan())
                .filter(|_| answers.is_some())?;
            Some(json!({"can_run": false, "refuses": [why]}))
        };
        let solvers = Solver::ALL.into_iter();
        let solvers: Vec<Value> = solvers
            .filter_map(|s| {
                let mut said = unfit(s).or_else(|| answer(s))?;
                (said["solver"], said["solver_name"]) = (s.flag().into(), s.label().into());
                Some(said)
            })
            .collect();
        let about = self.description();
        let tools = self.make.tools.as_ref().and_then(Job::ready);
        let hec_ras = tools.map(|_| self.native_problem());
        let [no_solver, no_version] = self.gone();
        let why = |why| format!("{}: {why}", self.solver.label());
        let no_solver = no_solver.or_else(|| self.unfit(self.solver, []).map(why));
        let solver = no_solver.is_none().then_some(self.solver);
        let version = key.as_ref().filter(|_| no_version.is_none());
        let version = version.and_then(|k| k.version);
        // Those that keep a plan from being started come first, and those that wait for a person.
        let mut hec_ras_runs: Vec<_> = project.hec_ras_runs.iter().collect();
        hec_ras_runs.sort_by_key(|r| !(r.unresolved() || r.waits));
        json!({
            "project": project.title,
            "snapshots":self.agent.snapshots.state(),
            "error": self.error(),
            "errors": self.notices.iter().map(|(_, text)| text).collect::<Vec<_>>(),
            "path": project.path,
            "units": project.units,
            "engine": {
                "path": self.engine.as_ref().map(|e| &e.exe),
                "version": about.map(|d| &d.version),
                "gpu_plugin_problem": about.and_then(|d| d.gpu_plugin_problem.as_ref()),
            },
            "selected": self.plan().map(|p| &p.number),
            "plans": plans,
            "checking": (self.engine.is_some() && key.is_some() && answers.is_none())
                || project.plans.iter().any(|p| self.early_waits(p)),
            "solvers": solvers,
            "selected_solver": solver.map(Solver::flag),
            "selected_solver_name": solver.map(Solver::label),
            "selected_solver_unavailable_because": no_solver,
            "follow_hec_ras_exactly": self.follow_ras,
            "solved_as_hec_ras": version.map(Version::release),
            "solve_as_unavailable_because": no_version,
            "hec_ras_now": self.make.now(),
            "hec_ras_ready": hec_ras.as_ref().map(Option::is_none),
            "hec_ras_not_ready_because": hec_ras.flatten(),
            "runs": self.running.iter().filter_map(|a|a.run.resumed()).chain(&self.runs).take(20).map(|r| json!({
                "run": r.folder.file_name().unwrap_or_default().to_string_lossy(),
                "status": status(r.status), "message": r.message, "plan": r.plan,
                "solver": r.solver(), "solver_name": r.solver_text(), "execution": r.execution(), "has_results": r.output.is_some(),
            })).collect::<Vec<_>>(),
            "hec_ras_runs": hec_ras_runs.iter().take(20).map(|r| json!({
                "run": hec_ras_name(r), "status": hec_ras_status(r), "plan": r.plan,
                "task": r.task, "hec_ras": r.hec_ras,
                "has_results": r.output.is_some(),
                "message": r.why().or(r.not_kept.as_deref()),
            })).collect::<Vec<_>>(),
        })
    }

    /// Puts what an agent wants to see on the map, and returns the file.
    fn agent_map(&mut self, run: Option<&str>, ctx: &egui::Context) -> Result<PathBuf, String> {
        if let Some(why) = self.without_project() {
            return Err(why);
        }
        let Some(name) = run else {
            let file = self.map_source().ok_or("this plan has no HDF to draw")?;
            self.enlarged = false;
            self.load_map(file.clone(), ctx);
            return Ok(file);
        };
        let (plan, output) = match self.hec_ras_run_named(name) {
            Some(run) => (run.plan.clone(), run.output.clone()),
            None => {
                let run = self.run_named(name)?;
                (run.plan.clone(), run.output.clone())
            }
        };
        let file = output.ok_or("that run has no results")?;
        self.show_run(&plan, file.clone(), ctx);
        Ok(file)
    }

    /// Called when the map has the layers of a file, or could not get them.
    pub(super) fn map_changed(&mut self, file: &Path, outcome: Result<(), String>) {
        if self.agent.map.as_ref().is_some_and(|(f, _)| f == file) {
            self.agent.loaded = Some(outcome);
        }
    }

    /// Sends an agent the map it asked for, once the layers that are on have been made.
    pub(super) fn answer_map(&mut self, ctx: &egui::Context) {
        if self.map.busy() || self.map_job.is_some() || self.agent.drawing.load(Ordering::Acquire) {
            return;
        }
        let Some((file, reply)) = self.agent.map.take() else {
            return;
        };
        let answer = match self.agent.loaded.take() {
            Some(Err(e)) => Err(e),
            // The user, or another call, has changed the plan or the map meanwhile.
            _ if self.map.shown.as_ref() != Some(&file) => {
                Err("the window went on to show something else; ask for the map again".into())
            }
            _ => self.map.picture(),
        };
        let picture = match answer {
            Ok(picture) => picture,
            Err(e) => {
                let _ = reply.send(Err(e));
                return;
            }
        };
        let value = json!({
            "shown": file,
            "plan": self.what_is(&file).map(|(plan, _)| plan),
            "is": self.what_is(&file).map(|(_, what)| what),
            "notes": self.map.notes,
            "layer_notes": picture.notes,
            "layers": picture.layers,
            "drawn_around_it": picture.around,
            "left_out": picture.left_out.iter().map(|(name, file)| {
                json!({"name": name, "file": file})
            }).collect::<Vec<_>>(),
            "has_real_position": self.map.placed,
            "max_depth_classes": picture.depths.iter().map(|(name, classes)| {
                let ranges: Vec<_> = classes.iter().map(|(_, a, b)| [a, b]).collect();
                json!({"layer": name, "ranges": ranges})
            }).collect::<Vec<_>>(),
        });
        let (drawing, ctx) = (self.agent.drawing.clone(), ctx.clone());
        drawing.store(true, Ordering::Release);
        std::thread::spawn(move || {
            let drawn = drawn(|| picture.draw()).map(|png| Reply {
                value,
                png: Some(png),
            });
            let _ = reply.send(drawn);
            drawing.store(false, Ordering::Release);
            // Another one may wait for this.
            ctx.request_repaint();
        });
    }

    /// Asks the user about a run the agent wants.
    pub(super) fn approval(&mut self, ctx: &egui::Context) {
        if let Some((number, step, mut read)) = self.agent.step.take() {
            let (task, _, title) = step;
            read.poll();
            let project = self.project.clone();
            let mut plans = project.iter().flat_map(|p| &p.plans);
            let Some(p) = plans.find(|p| p.number == number) else {
                return self.decline_run(ctx);
            };
            let why = self.step_block(p, task);
            let with_step = self.with_step(p, task);
            let warning = self.step_warning(p, task);
            let mesh_applies = self.mesh_applies(p, task, None);
            let mesh_problem = self.mesh_problem();
            let rust_first = self.rust_first(p, task, None);
            let step_token = why.is_none().then(|| read.ready()).flatten().map(|texts| {
                AllowButton::fingerprint((
                    1u8,
                    (&p.number, task, &with_step, &warning),
                    (
                        mesh_applies,
                        self.agent.keep_mesh,
                        &mesh_problem,
                        rust_first,
                    ),
                    texts,
                ))
            });
            let (mut allow, mut decline) = (false, false);
            look::question(ctx, "agent step").show(ctx, |ui| {
                ui.set_width(400.);
                ui.heading("An agent asks to run a step");
                ui.label(format!("{}  {}", p.number, p.title));
                ui.strong(format!("{title} · {with_step}"));
                ui.small("The run gets a new folder. HEC-RAS files are not changed.");
                if self.mesh_applies(p, task, None) {
                    ui.label(super::steps::mesh_line(self.agent.keep_mesh));
                    Self::mesh_edits(ui, &[p], self.agent.keep_mesh);
                    if let Some(why) = self.mesh_problem() {
                        ui.small(why);
                    }
                    if self.rust_first(p, task, None) {
                        ui.small("Only HEC-RAS locks the mesh. Rust Pre-compute does not.");
                    }
                }
                if let Some(why) = &why {
                    ui.label(why);
                }
                if let Some(why) = &warning {
                    ui.label(why);
                }
                ui.horizontal(|ui| {
                    allow = self.agent.allow_button.show(ui, step_token);
                    decline = ui.button("Decline").clicked();
                    if read.ready().is_none() {
                        ui.small("Reading the plan and its inputs…");
                    }
                });
            });
            if decline || read.poll_gone() {
                self.decline_run(ctx);
            } else if allow && let Some(texts) = read.ready() {
                self.agent.allow_button = AllowButton::default();
                self.agent
                    .record(ctx, "step approved in the window".into(), &Ok(()));
                self.agent.native.retain(|a| a.finished.is_none());
                let next = self.agent.native.len();
                self.start_step(&[p], task, texts, self.agent.keep_mesh, ctx);
                if let Some(order) = self.agent.native.get_mut(next) {
                    order.by_agent = true;
                }
            } else {
                self.agent.step = Some((number, step, read));
            }
            return;
        }
        self.look_again_for_agent(ctx);
        let Some(ask) = self.agent.ask.clone() else {
            return;
        };
        let mut plans = self.project.iter().flat_map(|p| &p.plans);
        let plan = plans.find(|p| p.number == ask.plan);
        // HEC-RAS may have got the plan since.
        let not_now = plan.and_then(|p| self.not_now(&[p]));
        let [_, no_version] = self.gone();
        let unfit = not_now.or(no_version);
        let unfit = unfit.or_else(|| self.unfit(ask.solver, plan)).map(Err);
        let answer = unfit.or_else(|| self.answer(&ask.key, ask.solver).cloned());
        let plan = plan.map(|p| format!("{}  {}", p.number, p.title));
        let plan = plan.unwrap_or_default();
        let ready = matches!(answer, Some(Ok(ref a)) if a.supported);
        let seen = answer.as_ref().and_then(|a| a.as_ref().ok()).cloned();
        let limit = seen
            .as_ref()
            .map_or(self.agent.ask_thread_limit, |a| a.thread_limit(ask.threads));
        let ask_token = ready.then(|| {
            AllowButton::fingerprint((
                0u8,
                (
                    &ask.plan,
                    ask.solver,
                    ask.threads,
                    ask.follow_ras,
                    &ask.key.input,
                    ask.key.version,
                    &ask.key.allowed.keys,
                    ask.key.allowed.ruleset,
                ),
                (
                    seen.as_ref().and_then(|a| a.looked_at),
                    self.engine
                        .as_ref()
                        .map(|e| (&e.exe, &e.mkl_dir, &e.gpu_plugin)),
                    self.description().map(|d| d.version.as_str()),
                    limit,
                ),
            ))
        });
        let (mut allow, mut decline) = (false, false);
        let mut allow_button = std::mem::take(&mut self.agent.allow_button);
        look::question(ctx, "approve run").show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 60.0).min(520.0));
            ui.heading("An agent asks to run a plan");
            ui.strong(plan);
            let solver = format!("Solver: {}, threads: {}", ask.solver.label(), ask.threads);
            ui.label(solver).on_hover_text(ask.solver.about());
            if let Some(limit) = limit {
                ui.label(super::plans::thread_note(limit));
            }
            if let Some(version) = ask.key.version {
                ui.label(format!("Solved as HEC-RAS {}", version.release()));
            }
            if ask.follow_ras {
                ui.label(super::plans::FOLLOW)
                    .on_hover_text(super::plans::FOLLOW_HINT);
            }
            if !ask.key.allowed.is_empty() {
                let what = refusals::in_words(&ask.key.allowed.keys);
                look::says(
                    ui,
                    Tone::Warn,
                    format!(
                        "It also asks to allow what is not shown to match HEC-RAS. {what} The \
                         results would be for testing only."
                    ),
                )
                .on_hover_text(ask.key.allowed.names().join("\n"));
            }
            // Same row height whether checking or ready, so Allow this run does not move.
            match &answer {
                None => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label("Checking whether the engine can run it…");
                    });
                }
                Some(Err(e)) => {
                    ui.horizontal(|ui| {
                        look::says(ui, Tone::Bad, e);
                    });
                }
                Some(Ok(a)) if a.supported => {
                    ui.horizontal(|ui| {
                        look::says(ui, Tone::Good, "The engine can run this plan.");
                    });
                }
                Some(Ok(a)) => {
                    look::says(ui, Tone::Bad, "The engine cannot run this plan:");
                    refusal_list(ui, a);
                }
            }
            ui.small("The run gets a new folder. HEC-RAS files are not changed.");
            ui.horizontal(|ui| {
                allow = allow_button.show(ui, ask_token);
                decline = ui.button("Decline").on_hover_text("Esc").clicked();
            });
        });
        self.agent.allow_button = allow_button;
        if seen.is_some() {
            self.agent.ask_thread_limit = limit;
        }
        if decline {
            self.decline_run(ctx);
        } else if allow
            && ready
            && let Some(ask) = self.agent.ask.take()
        {
            self.agent.ask_verify = None;
            self.agent.ask_thread_limit = None;
            self.agent.allow_button = AllowButton::default();
            let request = self.plan_index(Some(&ask.plan)).ok();
            let request = request.and_then(|i| {
                let (key, seen) = (&ask.key, seen.as_ref());
                self.request(i, ask.solver, ask.threads, ask.follow_ras, key, seen)
            });
            let started = match request {
                Some(request) => {
                    self.agent.native.retain(|a| a.finished.is_none());
                    self.enqueue([request], &[], &Texts::default(), false, ctx);
                    Ok(())
                }
                None => {
                    self.agent.declined = true;
                    Err("the plan's files changed meanwhile; ask for the run again".to_owned())
                }
            };
            if let Err(e) = &started {
                self.report(
                    super::Notice::Project,
                    format!("The run did not start: {e}"),
                );
            }
            self.agent
                .record(ctx, "run approved in the window".into(), &started);
        }
    }

    pub(super) fn decline_run(&mut self, ctx: &egui::Context) {
        self.agent.clear_ask();
        self.agent.step = None;
        self.agent.declined = true;
        let no = Err("declined in the window".into());
        self.agent.record(ctx, "run".into(), &no);
        self.check_selected(ctx);
    }

    #[cfg(windows)]
    pub(super) fn agent_asked(&self) -> bool {
        self.agent.channel.as_ref().is_some_and(|c| c.asked())
    }

    pub(super) fn agent_window(&mut self, ctx: &egui::Context) {
        let mut shown = self.agent.shown;
        let mut on = self.agent.server.is_some();
        egui::Window::new("Agent access")
            .id(egui::Id::unique("Agent access"))
            .constrain_to(frame::under_bar(ctx))
            .open(&mut shown)
            .default_width(560.0)
            .show(ctx, |ui| self.agent_panel(ui, &mut on));
        self.agent.shown = shown;
        if on != self.agent.server.is_some() {
            self.switch(Consent::AgentAccess, on, ctx);
        }
    }

    fn agent_panel(&self, ui: &mut Ui, on: &mut bool) {
        #[cfg(windows)]
        if self.agent_asked() {
            ui.strong("An agent asks for access to this window.");
        }
        ui.checkbox(on, "Allow an agent to use this window");
        #[cfg(windows)]
        ui.label("While this is on, any agent program you use on this computer can see the open project, select plans, ask for runs and look at the map in this window.");
        #[cfg(not(windows))]
        ui.label("While this is on, an agent with the token can see the open project, select plans, ask for runs and look at the map in this window.");
        ui.label("You approve each run here.");
        ui.small("Stays on until you turn it off, normally also after a restart.");
        ui.small("What an agent reads can go to the AI service it uses.");
        #[cfg(windows)]
        {
            ui.separator();
            ui.strong("Set up once");
            ui.label("Add ras-commander-desktop.exe with the argument mcp to your agent program.");
            if let Some(exe) = std::env::current_exe()
                .ok()
                .and_then(|p| p.into_os_string().into_string().ok())
            {
                if ui.button("Copy MCP entry").clicked() {
                    ui.ctx()
                        .copy_text(json!({"command":exe,"args":["mcp"]}).to_string());
                }
            } else {
                ui.label("Could not read the program path.");
            }
        }
        if let Some(server) = &self.agent.server {
            ui.collapsing("HTTP address and token", |ui| {
                ui.small("Anyone with the token can use this window until you switch access off.");
                ui.horizontal(|ui| {
                    ui.strong("Address");
                    ui.label(RichText::new(server.url()).monospace());
                });
                ui.horizontal(|ui| {
                    if ui.button("Copy Claude Code command").clicked() {
                        ui.ctx().copy_text(format!(
                            "claude mcp add --transport http ras-commander-desktop {} --header \
                         \"Authorization: Bearer {}\"",
                            server.url(),
                            server.token()
                        ));
                    }
                    if ui.button("Copy token").clicked() {
                        ui.ctx().copy_text(server.token().to_owned());
                    }
                });
                ui.small("The address and token change at each start and each time you switch access on.");
            });
        }
        ui.separator();
        ui.strong("Calls");
        if self.agent.log.is_empty() {
            ui.label("None yet.");
        }
        egui::ScrollArea::vertical()
            .max_height(240.0)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for e in &self.agent.log {
                    ui.horizontal_wrapped(|ui| {
                        let s = e.unix % 86_400;
                        let time = format!("{:02}:{:02}:{:02}Z", s / 3600, s % 3600 / 60, s % 60);
                        ui.label(RichText::new(time).monospace());
                        ui.label(&e.what);
                        look::says(ui, if e.ok { Tone::Good } else { Tone::Warn }, &e.outcome);
                    });
                }
            });
        if let Some(path) = &self.agent.log_file {
            ui.small(format!("Also kept in {}", path.display()));
        }
    }
}

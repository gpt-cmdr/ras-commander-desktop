//! One action per step. The window and project_state use the same reading of the records.
use super::*;
use native::{GeometryFile, Task};
use plans::Lead;
use ras_gui_core::{project::Age, solvers::local_date};
use serde_json::{Value, json};

pub(super) type Step = (Task, &'static str, &'static str);
pub(super) const STEPS: [Step; 3] = [
    (Task::Geometry, "geometry", "Geometry preprocessor"),
    (Task::Prepare, "pre-compute", "Pre-compute"),
    (Task::Compute, "compute", "Compute"),
];

/// Group the same reason once, even when both steps leave out the same plan.
#[derive(Default)]
pub(super) struct LeftOut<'a>(std::collections::BTreeMap<String, HashSet<&'a str>>);

impl<'a> LeftOut<'a> {
    pub(super) fn skips(&mut self, app: &App, p: &'a PlanRow, task: Task) -> bool {
        let why = match task {
            Task::Compute if !app.hec_ras && !super::make::lacks_files(p) => None,
            Task::Compute => app.step_warning(p, task),
            _ => app
                .step_block(p, task)
                .or_else(|| app.step_warning(p, task)),
        };
        if let Some(why) = why {
            self.0.entry(why).or_default().insert(&p.number);
            return true;
        }
        false
    }

    pub(super) fn reasons(&self) -> impl Iterator<Item = String> {
        self.0
            .iter()
            .map(|(why, left)| format!("{} left out: {why}", plans::count(left.len(), "plan")))
    }

    pub(super) fn show(self, ui: &mut Ui) {
        for reason in self.reasons() {
            ui.small(reason);
        }
    }
}

struct State {
    retry: bool,
    word: String,
    detail: String,
    tone: Tone,
    made: Option<u64>,
}

fn state(word: impl Into<String>, tone: Tone) -> State {
    detailed(word.into(), tone, String::new())
}

fn detailed(word: String, tone: Tone, detail: String) -> State {
    State {
        word,
        tone,
        detail,
        made: None,
        retry: false,
    }
}

pub(super) fn dated(who: &str, ms: Option<u64>, brief: bool) -> String {
    let Some(ms) = ms else { return who.to_owned() };
    let Some(time) = std::time::UNIX_EPOCH.checked_add(Duration::from_millis(ms)) else {
        return who.to_owned();
    };
    let date = local_date(time);
    if brief {
        let now = local_date(std::time::SystemTime::now());
        let when = if date[..10] == now[..10] {
            date[11..16].to_owned()
        } else {
            short(&date, &now[..4])
        };
        format!("{who} · {when}")
    } else {
        format!("{who} · {date}")
    }
}

// Only shorten times we converted ourselves. The date printed inside a project
// file may have neither an offset nor a known clock.
fn short(date: &str, year: &str) -> String {
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = date[5..7].parse::<usize>().unwrap();
    let day = date[8..10].trim_start_matches('0');
    let other = if &date[..4] == year {
        String::new()
    } else {
        format!(" {}", &date[..4])
    };
    format!("{day} {}{other} {}", months[month - 1], &date[11..16])
}

#[test]
fn step_dates_include_other_years() {
    let date = "2026-12-31 23:08:04 -05:00";
    assert_eq!(short(date, "2026"), "31 Dec 23:08");
    assert_eq!(short(date, "2027"), "31 Dec 2026 23:08");
}

pub(super) fn origin(f: &GeometryFile) -> String {
    let version = f.version.as_deref().unwrap_or("version not recorded");
    if f.started_ms.is_some() {
        return dated(&format!("HEC-RAS {version}"), f.started_ms, true);
    }
    let time = f.computed.as_deref().unwrap_or("date not recorded");
    format!("Project geometry · {version} · {time}")
}

pub(super) fn provenance(f: &GeometryFile) -> String {
    match f.started_ms {
        Some(ms) => {
            let (maker, check) = f
                .description
                .split_once(". ")
                .unwrap_or((&f.description, ""));
            format!("{}\n{check}", dated(maker, Some(ms), false))
        }
        None => format!("{}\n{}", origin(f), f.description),
    }
}

pub(super) fn tables(p: &PlanRow) -> Option<&GeometryFile> {
    p.tables
        .as_ref()
        .ok()?
        .iter()
        .max_by_key(|f| (!f.unreadable, f.modified_ms))
}

fn product(who: &str, ms: Option<u64>, change: Option<String>) -> State {
    if let Some(why) = change {
        let made = dated(who, ms, false);
        return detailed(
            "Inputs changed".into(),
            Tone::Warn,
            format!("{made}\n{why}"),
        );
    }
    State {
        made: ms,
        ..state(who, Tone::Good)
    }
}

fn newer(files: &[String]) -> Option<String> {
    (!files.is_empty()).then(|| format!("Newer inputs (by date only): {}.", files.join(", ")))
}

fn changed(p: &PlanRow, age: Age) -> Option<String> {
    match age {
        Age::Present => None,
        Age::MadeAgain => Some("The prepared files have been replaced (by date only).".into()),
        Age::Edited => {
            let file = p.latest_source.as_deref().unwrap_or("An input file");
            Some(format!("{file} is newer (by date only)."))
        }
    }
}

fn ended(status: Status, why: Option<&str>) -> State {
    let mut s = match status {
        Status::Cancelled => state("Stopped", Tone::Idle),
        Status::Failed => state("Failed", Tone::Bad),
        Status::Refused => state("Can't run", Tone::Warn),
        Status::Written => state("Results gone", Tone::Warn),
        _ => state("Unknown", Tone::Warn),
    };
    s.detail = why.unwrap_or_default().into();
    s
}

fn indent(ui: &Ui) -> f32 {
    look::STEP_WIDTH + ui.spacing().item_spacing.x
}

fn under_title(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_space(indent(ui));
        add(ui);
    });
}

pub(super) fn mesh_line(on: bool) -> &'static str {
    if on {
        "Keep the 2D mesh: on"
    } else {
        "Keep the 2D mesh: off"
    }
}

impl App {
    pub(super) fn native_step(&self, p: &PlanRow, task: Task) -> Option<(&str, bool)> {
        self.make
            .stage_of(Some(task), |n| self.same_step(p, task, n))
    }

    fn same_step(&self, p: &PlanRow, task: Task, n: &str) -> bool {
        p.number == n
            || task == Task::Geometry
                && !p.geometry.is_empty()
                && self
                    .project
                    .iter()
                    .flat_map(|p| &p.plans)
                    .any(|q| q.number == n && q.geometry.eq_ignore_ascii_case(&p.geometry))
    }

    fn step_state(&self, p: &PlanRow, task: Task) -> State {
        let mesh = |mut s: State, kept: Option<bool>| {
            if let Some(on) = kept.filter(|_| p.two_d == Some(true)) {
                s.detail.push_str(&format!("\n{}", mesh_line(on)));
            }
            s
        };
        use Tone::*;
        if p.flow_kind != "unsteady" || p.error.is_some() {
            return state("Unsteady plans only", Idle);
        }
        if let Some((n, now)) = self.native_step(p, task) {
            if !now {
                return state("Waiting", Idle);
            }
            let doing = &self.make.doing;
            let standing = self.make.standing(n);
            let word = match (&standing, standing.as_ref().and_then(|s| s.share)) {
                (Some(s), _) if task == Task::Compute => s.word(),
                (_, Some(share)) => format!("{} · {:.0}%", doing.step_word(), 100. * share),
                _ => doing.step_word(),
            };
            return detailed(word, Going, self.make.doing.text());
        }
        let n = &p.number;
        let engine = self.latest(n).filter(|_| task == Task::Compute);
        if task == Task::Compute {
            if let Some(a) = self.active(n) {
                let now = a.run.standing();
                return detailed(now.word(), Going, now.text());
            }
            if self.waiting(n) {
                return state("Waiting", Idle);
            }
        }
        let made = match task {
            Task::Geometry => tables(p).and_then(|f| f.started_ms),
            Task::Prepare => p.input_ms,
            Task::Compute => p.results_ms,
        };
        let ran = engine.map(|r| r.started_unix.saturating_mul(1000));
        let mut history = self.project.iter().flat_map(|a| &a.hec_ras_runs);
        let last = history.find(|r| r.task == task && self.same_step(p, task, &r.plan));
        let newest = if task == Task::Geometry {
            tables(p).and_then(|f| f.modified_ms)
        } else {
            made.max(ran)
        };
        if let Some(r) = last
            && !matches!(r.outcome(), native::Outcome::Ended(Status::Written))
            && (r.waits || r.unresolved() || Some(r.started_ms) > newest)
        {
            if let native::Outcome::Ended(status) = r.outcome() {
                let mut s = ended(status, r.why());
                s.retry = status == Status::Failed
                    && p.two_d == Some(true)
                    && r.mesh_kept == Some(false)
                    && s.detail.to_ascii_lowercase().contains("more than 8 sides");
                return mesh(s, r.mesh_kept);
            }
            let (tone, word) = results_panel::hec_ras_status(r);
            return detailed(word.into(), tone, r.why().unwrap_or_default().into());
        }
        if self.make.failed_step.get(n) == Some(&task)
            && (last.is_none() || task != Task::Geometry)
            && let Some(why) = self.make.problem_for(n)
        {
            return ended(Status::Failed, Some(why));
        }
        match task {
            Task::Geometry => {
                if let Err(why) = &p.tables {
                    return ended(Status::Failed, Some(why));
                }
                let Some(f) = tables(p) else {
                    return state("Not made", Idle);
                };
                let (word, tone) = match (f.started_ms, f.changed) {
                    (None, _) if f.unreadable => ("Unreadable".into(), Warn),
                    (_, true) => ("Inputs changed".into(), Warn),
                    (None, false) => ("In the project".into(), Idle),
                    (Some(_), false) => {
                        let version = f.version.as_deref().unwrap_or("version not recorded");
                        return mesh(
                            State {
                                made,
                                ..detailed(format!("HEC-RAS {version}"), Good, provenance(f))
                            },
                            f.mesh_kept,
                        );
                    }
                };
                mesh(detailed(word, tone, provenance(f)), f.mesh_kept)
            }
            Task::Prepare => {
                let Input::Ready { newer_sources, .. } = &p.input else {
                    return state("Not made", Idle);
                };
                let change = newer(newer_sources);
                if let Some(who) = &p.prepared_by {
                    let s = product(who, made, change);
                    return if who.starts_with("HEC-RAS") {
                        mesh(s, p.input_mesh)
                    } else {
                        s
                    };
                }
                let version = dated(&format!("Version {}", p.written_by), made, false);
                let mut detail = format!(
                    "{version}\nAs found, origin not proven. Inputs compared by date only."
                );
                if let Some(why) = change {
                    detail.push_str(&format!("\n{why}"));
                    return detailed("Inputs changed".into(), Warn, detail);
                }
                detailed("In the project".into(), Idle, detail)
            }
            Task::Compute => {
                if let Some(r) = engine.filter(|_| ran >= made) {
                    if r.status != Status::Written || r.output.is_none() {
                        return ended(r.status, r.message.as_deref());
                    }
                    let v = r.engine_version().unwrap_or("version not recorded");
                    return product(&format!("Engine {v}"), ran, changed(p, p.age_of(r)));
                }
                if p.native_results.is_some() {
                    let known = last.filter(|r| r.output == p.native_results);
                    let who = known.map_or_else(
                        || "In the project".to_owned(),
                        |r| format!("HEC-RAS {}", r.hec_ras),
                    );
                    let change = match &p.input {
                        Input::Ready {
                            path,
                            newer_sources,
                            ..
                        } if Some(path) == p.native_results.as_ref() => newer(newer_sources),
                        _ if p.age_of_results() == Age::Edited => changed(p, Age::Edited),
                        _ => None,
                    };
                    return mesh(product(&who, known.and(made), change), p.result_mesh);
                }
                state("Not run", Idle)
            }
        }
    }

    pub(super) fn steps_json(&self, p: &PlanRow) -> Value {
        let mut all = json!({});
        for (task, key, _) in STEPS {
            let s = self.step_state(p, task);
            all[key] = json!(dated(&s.word, s.made, false));
            if !s.detail.is_empty() {
                all[format!("{key}_details")] = json!(s.detail);
            }
        }
        if let Some(f) = tables(p) {
            all["tables"] = json!(f.path);
            all["messages"] = json!(f.messages);
        }
        all
    }

    /// The bundled fast-precompute writes 7.0.2 files.
    pub(super) fn rust_first(&self, p: &PlanRow, task: Task, version: Option<Version>) -> bool {
        if task != Task::Prepare
            || self
                .make
                .tools
                .as_ref()
                .and_then(Job::ready)
                .is_none_or(|t| t.precompute.is_none())
        {
            return false;
        }
        let (hec, named) = self.runner(p, task, version);
        let target = named.or_else(|| hec.ok().map(|h| h.release.name));
        target.as_deref() == Some(Version::V70.release())
    }

    pub(super) fn with_step(&self, p: &PlanRow, task: Task) -> String {
        self.with_version(p, task, None)
    }
    pub(super) fn with_version(&self, p: &PlanRow, task: Task, v: Option<Version>) -> String {
        match (self.runner(p, task, v).0, self.rust_first(p, task, v)) {
            (Ok(h), false) => format!("HEC-RAS {}", h.release.name),
            (Ok(h), true) => format!("Rust or HEC-RAS {}", h.release.name),
            (Err(_), true) => "Rust".into(),
            (Err(why), false) => why,
        }
    }

    pub(super) fn missing_files(p: &PlanRow) -> Option<String> {
        let missing = p.missing_files();
        (!missing.is_empty()).then(|| format!("Missing: {}", missing.join(", ")))
    }
    pub(super) fn step_warning(&self, p: &PlanRow, task: Task) -> Option<String> {
        if task == Task::Geometry {
            return None;
        }
        if let Some(why) = Self::missing_files(p) {
            return Some(why);
        }
        if task == Task::Compute && self.hec_ras {
            return None;
        }
        let reasons = |items: &[_]| ras_gui_core::refusals::reasons(items).join("\n");
        if let Some(early) = self.early(p) {
            return Some(reasons(&early.refusals));
        }
        if task == Task::Compute && self.lead(p) == Lead::Another {
            let key = self.key_of(p)?;
            return Some(reasons(
                &self.answer(&key, self.solver)?.as_ref().ok()?.blocking,
            ));
        }
        None
    }

    pub(super) fn step_menu(&mut self, ui: &mut Ui, plans: &[&PlanRow], ctx: &egui::Context) {
        ui.add_enabled_ui(!plans.is_empty(), |ui| {
            ui.menu_button("Steps", |ui| {
                let steady = self
                    .project
                    .iter()
                    .flat_map(|a| &a.plans)
                    .filter(|p| p.flow_kind == "steady" && self.ticked.contains(&p.number))
                    .count();
                let mut omissions = LeftOut::default();
                for (task, _, title) in STEPS[..2].iter().copied() {
                    let mut seen = HashSet::new();
                    let mut group = Vec::new();
                    let mut versions = std::collections::BTreeMap::new();
                    for &p in plans {
                        if omissions.skips(self, p, task) {
                            continue;
                        }
                        // Ask about every selected plan, even those sharing the same geometry.
                        group.push(p);
                        if task == Task::Geometry && !seen.insert(p.geometry.to_lowercase()) {
                            continue;
                        }
                        *versions.entry(self.with_step(p, task)).or_insert(0) += 1;
                    }
                    let several = versions.len() > 1;
                    let versions = versions
                        .into_iter()
                        .map(|(name, n)| {
                            if several {
                                format!("{n} in {name}")
                            } else {
                                name
                            }
                        })
                        .collect::<Vec<_>>();
                    let n = if task == Task::Geometry {
                        seen.len()
                    } else {
                        group.len()
                    };
                    let count = match task {
                        Task::Geometry if n != 1 => format!("{n} geometries"),
                        Task::Geometry => "1 geometry".into(),
                        _ => plans::count(n, "plan"),
                    };
                    let mut text = format!("{title}: {count}");
                    if n > 0 {
                        text.push_str(&format!(", {}", versions.join(", ")));
                    }
                    if ui.add_enabled(n > 0, egui::Button::new(text)).clicked() {
                        self.ask_step(&group, task, false, ctx);
                        ui.close();
                    }
                }
                if steady > 0 {
                    ui.small(format!("{} left out", plans::count(steady, "steady plan")));
                }
                omissions.show(ui);
            })
        });
    }

    pub(super) fn stop_solver(&mut self, n: &str) {
        if self.batch.as_ref().is_some_and(|b| b.plan == n) {
            self.stop_batch()
        }
        for r in self.queue.iter().filter(|r| r.plan == n) {
            self.agent.snapshots.stopped(super::snapshots::key(r));
        }
        self.queue.retain(|r| r.plan != n);
        if let Some(a) = self.active(n) {
            a.run.cancel();
        }
    }

    pub(super) fn step_block(&self, p: &PlanRow, task: Task) -> Option<String> {
        if !self.can_tick(p) {
            return Some("Unsteady plans only".into());
        }
        if task == Task::Geometry && self.native_step(p, task).is_some() {
            return Some("This geometry is already being processed".into());
        }
        self.not_now(&[p]).or_else(|| {
            self.runner(p, task, None)
                .0
                .err()
                .filter(|_| !self.rust_first(p, task, None))
        })
    }

    fn show_state(
        &self,
        ui: &mut Ui,
        p: &PlanRow,
        step: Step,
        state: State,
        warning: Option<&str>,
    ) {
        let (task, key, title) = step;
        if task == Task::Compute && state.tone == Tone::Going {
            if let Some(a) = self.active(&p.number) {
                return a.bar(ui, indent(ui));
            }
            if let Some(now) = self.make.standing(&p.number) {
                return look::standing(ui, &now, indent(ui));
            }
        }
        let word = dated(&state.word, state.made, true);
        let full = dated(&state.word, state.made, false);
        let details = if task == Task::Geometry && state.tone == Tone::Good {
            state.detail
        } else {
            format!("{full}\n{}", state.detail).trim_end().to_owned()
        };
        let line = |ui: &mut Ui, tone: Tone, word: &str, detail: &str| {
            under_title(ui, |ui| {
                if detail == word {
                    ui.add(egui::Label::new(tone.text(ui, word).small()).truncate());
                    return;
                }
                let text = tone.text(ui, &format!("{word} ›")).small();
                ui.spacing_mut().button_padding.x = 0.;
                let button = egui::Button::new(text).frame_when_inactive(false);
                let button = if tone == Tone::Good {
                    button.wrap()
                } else {
                    button.truncate()
                };
                let label = ui
                    .add(button)
                    .accessible_name(format!("{word}, details of {key}"));
                let detail = format!("{title} — {detail}");
                label
                    .ctx
                    .accesskit_node_builder(label.id, |n| n.set_description(&detail));
                egui::Popup::menu(&label).show(|ui| text_box(ui, &detail));
            });
        };
        line(ui, state.tone, &word, &details);
        if let Some(why) = warning {
            let first = why.lines().next().unwrap_or_default();
            line(ui, Tone::Warn, first, &format!("Run anyway?\n{why}"));
        }
    }

    pub(super) fn steps(&mut self, ui: &mut Ui, ctx: &egui::Context, p: &PlanRow) {
        self.tools(ctx);
        if p.flow_kind != "unsteady" {
            ui.weak("Unsteady plans only");
            return;
        }
        ui.scope(|ui| {
            look::dense(ui);
            ui.spacing_mut().item_spacing = egui::vec2(5., 1.);
            let label = match self.runner(p, Task::Geometry, None).0 {
                Err(why) => why,
                Ok(h) => {
                    let v = h.release.name;
                    if self.rust_first(p, Task::Prepare, None) {
                        format!("HEC-RAS {v} · Pre-compute tries Rust first")
                    } else if self.hec_ras {
                        format!("All three steps run in HEC-RAS {v}")
                    } else {
                        format!("Steps 1 and 2 run in HEC-RAS {v}")
                    }
                }
            };
            ui.add(egui::Label::new(RichText::new(label).small()).truncate());
            for step @ (task, key, title) in STEPS {
                if task != Task::Geometry {
                    ui.add_space(5.);
                }
                let state = self.step_state(p, task);
                let stopping = state.tone == Tone::Going;
                let active = self.active(&p.number).is_some();
                let engine = task == Task::Compute && if stopping { active } else { !self.hec_ras };
                let warning = (!stopping).then(|| self.step_warning(p, task)).flatten();
                let block = if engine {
                    self.why_not_now(&[p], ctx)
                } else {
                    self.step_block(p, task)
                };
                let again = match task {
                    Task::Geometry => tables(p).is_some(),
                    Task::Prepare => matches!(p.input, Input::Ready { .. }),
                    Task::Compute => p.native_results.is_some() || self.latest(&p.number).is_some(),
                };
                let what = match (stopping, again) {
                    (true, _) => "Stop",
                    _ if warning.is_some() => "Run anyway",
                    (_, true) => "Run again",
                    _ => "Run",
                };
                let leads = matches!(
                    (self.lead(p), task),
                    (Lead::Prepare, Task::Prepare) | (Lead::Run, Task::Compute)
                );
                let name = format!("{what}, {title}");
                frame::steady(ui, ("step", &p.number, key, stopping), |ui| {
                    let run = ui
                        .horizontal(|ui| {
                            let can = stopping || block.is_none();
                            let run = look::step_button(
                                ui,
                                can,
                                what,
                                leads && !stopping && warning.is_none(),
                            )
                            .accessible_name(name);
                            ui.add(egui::Label::new(RichText::new(title).strong()).wrap());
                            if stopping && !engine {
                                run.on_hover_text("Stop this job and the remaining HEC-RAS work")
                            } else {
                                run.on_disabled_hover_text(block.unwrap_or_default())
                            }
                        })
                        .inner;
                    let retry = state.retry;
                    if state.detail.starts_with("The mesh can't be kept:") {
                        ui.small(state.detail.lines().next().unwrap_or_default());
                    }
                    self.show_state(ui, p, step, state, warning.as_deref());
                    if retry {
                        ui.small("HEC-RAS stopped at the mesh (more than 8 sides).");
                    }
                    let retry_button = egui::Button::new("Try again, keeping the mesh");
                    if retry
                        && ui
                            .add_enabled(self.step_block(p, task).is_none(), retry_button)
                            .clicked()
                    {
                        self.ask_step(&[p], task, true, ctx);
                    }
                    if run.clicked() {
                        if stopping && engine {
                            self.stop_solver(&p.number);
                        } else if stopping {
                            self.stop_hec_ras();
                        } else if task == Task::Compute {
                            self.run_chosen(&[self.selected], ctx);
                        } else {
                            self.ask_step(&[p], task, false, ctx);
                        }
                    }
                });
                if task == Task::Geometry {
                    under_title(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let Some(f) = tables(p) else {
                                ui.add_enabled(false, egui::Button::new("Show tables"));
                                return;
                            };
                            if ui.button("Show tables").clicked() {
                                self.show_tables(&f.path, ctx);
                            }
                            if let Some(m) = &f.messages {
                                ui.menu_button("Messages", |ui| text_box(ui, m));
                            }
                        });
                    });
                }
            }
        });
        let able = self.able();
        if able.len() > 1 && !self.one_solver_only() && !self.hec_ras && self.input().is_some() {
            let can = self.why_not_now(&[p], ctx).is_none();
            let text = format!("Run with all {} solvers", able.len());
            if ui
                .add_enabled(can, egui::Button::new(text))
                .on_hover_text("One after the other, to compare them")
                .clicked()
            {
                self.ask_runs(&[self.selected], &able, ctx);
            }
        }
    }
}

fn text_box(ui: &mut Ui, text: &str) {
    ui.set_width(360.);
    egui::ScrollArea::vertical()
        .max_height(220.)
        .show(ui, |ui| {
            ui.label(text);
        });
}

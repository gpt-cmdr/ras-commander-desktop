//! One action per step. The window and project_state use the same reading of the records.
use super::*;
use native::{GeometryFile, Task, Texts};
use plans::Lead;
use serde_json::{Value, json};

const STEPS: [(Task, &str, &str); 3] = [
    (Task::Geometry, "geometry", "Geometry preprocessor"),
    (Task::Prepare, "pre-compute", "Pre-compute"),
    (Task::Compute, "compute", "Compute"),
];

struct State {
    word: String,
    detail: String,
    tone: Tone,
}

fn state(word: impl Into<String>, tone: Tone) -> State {
    State {
        word: word.into(),
        tone,
        detail: String::new(),
    }
}

fn dated(who: &str, ms: Option<u64>) -> String {
    let Some(ms) = ms else { return who.to_owned() };
    let Some(time) = std::time::UNIX_EPOCH.checked_add(Duration::from_millis(ms)) else {
        return who.to_owned();
    };
    format!("{who} · {}", layer_properties::date_text(time))
}

pub(super) fn origin(f: &GeometryFile) -> String {
    let version = f.version.as_deref().unwrap_or("version not recorded");
    if f.started_ms.is_some() {
        return dated(&format!("Made by HEC-RAS {version}"), f.started_ms);
    }
    let time = f.computed.as_deref().unwrap_or("date not recorded");
    format!("Project geometry · {version} · {time}")
}

fn tables(p: &PlanRow) -> Option<&GeometryFile> {
    p.tables.as_ref().ok()?.first()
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

impl App {
    fn native_step(&self, p: &PlanRow, task: Task) -> Option<(&str, bool)> {
        let plans = self.project.as_ref()?.plans.iter();
        let same = |n: &str| {
            n == p.number
                || task == Task::Geometry
                    && !p.geometry.is_empty()
                    && plans
                        .clone()
                        .any(|q| q.number == n && q.geometry.eq_ignore_ascii_case(&p.geometry))
        };
        if let Some(w) = self.make.work.as_ref().filter(|w| w.task == task)
            && let Some(n) = w.left.iter().find(|n| same(n))
        {
            return Some((n, self.make.stage(n) == Some(true)));
        }
        let mut plans = self
            .make
            .orders
            .iter()
            .filter(|o| o.task == task)
            .flat_map(|o| &o.plans)
            .filter_map(|p| p.extension()?.to_str());
        plans.find(|n| same(n)).map(|n| (n, false))
    }

    fn step_state(&self, p: &PlanRow, task: Task) -> State {
        use Tone::*;
        if p.flow_kind != "unsteady" || p.error.is_some() {
            return state("Unsteady plans only", Idle);
        }
        if let Some((n, now)) = self.native_step(p, task) {
            if !now {
                return state("Waiting", Idle);
            }
            let word = self
                .make
                .standing(n)
                .map(|s| s.word())
                .unwrap_or_else(|| self.make.doing.what());
            return State {
                word,
                tone: Going,
                detail: self.make.doing.text(),
            };
        }
        let n = &p.number;
        let engine = self.latest(n).filter(|_| task == Task::Compute);
        if task == Task::Compute {
            if let Some(a) = self.active(n) {
                let now = a.run.standing();
                return State {
                    word: now.word(),
                    detail: now.text(),
                    tone: Going,
                };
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
        let ran = engine.map(|r| r.started_unix * 1000);
        let mut history = self.project.iter().flat_map(|a| &a.hec_ras_runs);
        if let Some(r) = history.find(|r| r.task == task && r.plan == *n)
            && r.status() != Status::Written
            && (r.unresolved() || Some(r.started_ms) > made.max(ran))
        {
            let mut s = ended(r.status(), r.why());
            if r.waits {
                s.word = plans::NOT_KEPT.into();
            }
            return s;
        }
        if self.make.failed_step.get(n).copied().unwrap_or_default() == task
            && let Some(why) = self.make.failed.get(n).or(self.make.stopped.get(n))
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
                let who = origin(f);
                let word = match (f.started_ms, f.changed) {
                    (None, _) if f.description.ends_with("cannot be read.") => "Unreadable".into(),
                    (None, true) => "Geometry changed · By date only".into(),
                    (None, false) => "As found · By date only".into(),
                    (Some(_), true) => "Inputs changed".into(),
                    _ => who.clone(),
                };
                State {
                    word,
                    detail: format!("{who}\n{}", f.description),
                    tone: if f.changed || f.started_ms.is_none() {
                        Warn
                    } else {
                        Good
                    },
                }
            }
            Task::Prepare => {
                let Input::Ready { newer_sources, .. } = &p.input else {
                    return state("Not made", Idle);
                };
                let who = p
                    .prepared_by
                    .clone()
                    .unwrap_or_else(|| format!("As found · {}", p.written_by));
                let mut s = state(dated(&who, made), Good);
                if p.prepared_by.is_none() {
                    s.word += " · By date only";
                }
                if !newer_sources.is_empty() {
                    s.detail = s.word;
                    s.word = "Inputs changed · By date only".into();
                    s.tone = Warn;
                }
                s
            }
            Task::Compute => {
                if let Some(r) = engine.filter(|_| ran >= made) {
                    if r.status != Status::Written || r.output.is_none() {
                        return ended(r.status, r.message.as_deref());
                    }
                    let who = format!(
                        "Engine {}",
                        r.engine_version().unwrap_or("version not recorded")
                    );
                    let mut s = state(dated(&who, ran), Good);
                    if p.age_of(r) != ras_gui_core::project::Age::Present {
                        s.detail = s.word;
                        s.word = "Inputs changed".into();
                        s.tone = Warn;
                    }
                    return s;
                }
                if p.native_results.is_some() {
                    let who = format!("HEC-RAS {}", p.results_from);
                    let mut s = state(dated(&who, made), Good);
                    if p.age_of_results() == ras_gui_core::project::Age::Edited {
                        s.detail = s.word;
                        s.word = "Inputs changed · By date only".into();
                        s.tone = Warn;
                    }
                    return s;
                }
                state("Not run", Idle)
            }
        }
    }

    pub(super) fn steps_json(&self, p: &PlanRow) -> Value {
        let mut all = json!({});
        for (task, key, _) in STEPS {
            let s = self.step_state(p, task);
            all[key] = json!(s.word);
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

    pub(super) fn step_problem(&self, task: Task) -> Option<String> {
        let tools = self.make.tools.as_ref().and_then(Job::ready);
        if task == Task::Prepare && tools.is_some_and(|t| t.precompute.is_some()) {
            return None;
        }
        self.native_problem()
    }

    pub(super) fn with_step(&self, p: &PlanRow, task: Task) -> String {
        let Some(t) = self.make.tools.as_ref().and_then(Job::ready) else {
            return "Looking for HEC-RAS".into();
        };
        let name = self.make.release.as_ref().unwrap_or(&p.authored_in);
        let hec = t
            .nearest(name)
            .filter(|_| self.native_problem().is_none())
            .map(|r| format!("HEC-RAS {}", r.name));
        if task == Task::Prepare && t.precompute.is_some() {
            return hec.map_or("Rust".into(), |h| format!("Rust or {h}"));
        }
        hec.unwrap_or_else(|| "HEC-RAS unavailable".into())
    }

    pub(super) fn step_menu(&mut self, ui: &mut Ui, plans: &[&PlanRow], ctx: &egui::Context) {
        ui.add_enabled_ui(!plans.is_empty(), |ui| {
            ui.menu_button("Steps", |ui| {
                let mut seen = HashSet::new();
                // Choose one representative before grouping by installed version.
                let geometries: Vec<_> = plans
                    .iter()
                    .copied()
                    .filter(|p| seen.insert(p.geometry.to_lowercase()))
                    .collect();
                let g = match geometries.len() {
                    1 => "1 geometry".to_owned(),
                    n => format!("{n} geometries"),
                };
                ui.label(format!("{g} of {}", plans::count(plans.len(), "plan")));
                for (task, group, title) in [
                    (
                        Task::Geometry,
                        geometries.as_slice(),
                        "Geometry preprocessor only",
                    ),
                    (Task::Prepare, plans, "Pre-compute only"),
                ] {
                    let problem = plans.iter().find_map(|p| self.step_block(p, task));
                    if ui
                        .add_enabled(problem.is_none(), egui::Button::new(title))
                        .on_disabled_hover_text(problem.unwrap_or_default())
                        .clicked()
                    {
                        self.order(group, task, None, &Texts::default(), ctx);
                        ui.close();
                    }
                }
            })
        });
    }

    pub(super) fn step_block(&self, p: &PlanRow, task: Task) -> Option<String> {
        if p.error.is_some() || p.flow_kind != "unsteady" {
            return Some("Unsteady plans only".into());
        }
        if task == Task::Geometry && self.native_step(p, task).is_some() {
            return Some("This geometry is already being processed".into());
        }
        self.not_now(&[p]).or_else(|| self.step_problem(task))
    }

    pub(super) fn steps(&mut self, ui: &mut Ui, ctx: &egui::Context, p: &PlanRow) {
        self.tools(ctx);
        if p.flow_kind != "unsteady" {
            ui.weak("Geometry preprocessor · Unsteady plans only")
                .on_hover_text("HEC-RAS cannot run this step alone for steady flow.");
            return;
        }
        ui.scope(|ui| {
            look::dense(ui);
            ui.spacing_mut().item_spacing = egui::vec2(5., 2.);
            for (task, key, title) in STEPS {
                let state = self.step_state(p, task);
                let stopping = state.tone == Tone::Going;
                let engine = task == Task::Compute
                    && if stopping {
                        self.active(&p.number).is_some()
                    } else {
                        !self.hec_ras
                    };
                let prepare = engine && make::lacks_files(p);
                let block = if engine {
                    self.why_not_now(&[p], ctx)
                        .or_else(|| prepare.then(|| self.step_problem(Task::Prepare)).flatten())
                } else {
                    self.step_block(p, task)
                };
                let again = match task {
                    Task::Geometry => tables(p).is_some(),
                    Task::Prepare => matches!(p.input, Input::Ready { .. }),
                    Task::Compute => p.native_results.is_some() || self.latest(&p.number).is_some(),
                };
                let what = if stopping {
                    "Stop"
                } else if again {
                    "Run again"
                } else {
                    "Run"
                };
                let leads = match self.lead(p) {
                    Lead::Prepare => task == Task::Prepare,
                    Lead::Run => task == Task::Compute,
                    _ => false,
                };
                let lacks = !p.missing_files().is_empty();
                let name = match task {
                    Task::Compute if stopping && engine => "Stop this plan".into(),
                    _ if stopping => format!("Stop {title}"),
                    Task::Compute if self.hec_ras && lacks => "Run it anyway".into(),
                    Task::Compute => "Run plan".into(),
                    Task::Prepare if self.early(p).is_some() => "Run Pre-compute anyway".into(),
                    Task::Prepare if lacks => "Try Pre-compute anyway".into(),
                    _ => format!("Run {title}"),
                };
                let id = egui::Id::unique(("step", &p.number, key, stopping));
                ui.scope_builder(egui::UiBuilder::new().scope_id(id), |ui| {
                    let run = ui
                        .horizontal(|ui| {
                            let run = look::step_button(
                                ui,
                                stopping || block.is_none(),
                                what,
                                leads && !stopping,
                            )
                            .accessible_name(name);
                            ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
                            if task == Task::Compute
                                && let Some(v) = self.own_version(p)
                            {
                                ui.label(v);
                            }
                            run.on_disabled_hover_text(block.unwrap_or_default())
                        })
                        .inner;
                    let mut word = state.word.clone();
                    if task != Task::Compute && !stopping {
                        word = format!("{} · {word}", self.with_step(p, task));
                    }
                    let detail = format!("{title} — {word}\n{}", state.detail);
                    let text = if stopping {
                        RichText::new(&word).color(Tone::Going.colors(ui).text)
                    } else {
                        state.tone.text(ui, &word)
                    };
                    let label = egui::Button::new(text.small())
                        .frame_when_inactive(false)
                        .truncate();
                    let label = ui
                        .add_sized([ui.available_width(), 20.], label)
                        .accessible_name(format!("Details of {key}"));
                    label
                        .ctx
                        .accesskit_node_builder(label.id, |n| n.set_description(&detail));
                    egui::Popup::menu(&label).show(|ui| text_box(ui, &detail));
                    if prepare && !stopping {
                        egui::Popup::menu(&run).show(|ui| {
                            ui.label(format!("{} needs its input files first.", p.number));
                            ui.label(self.with_step(p, Task::Prepare));
                            if ui.button("Pre-compute and run").clicked() {
                                self.make.after = Some((p.number.clone(), self.solver));
                                self.order(&[p], Task::Prepare, None, &Texts::default(), ctx);
                                ui.close();
                            }
                            if ui.button("Cancel").clicked() {
                                ui.close();
                            }
                        });
                    } else if run.clicked() {
                        if stopping && engine {
                            for r in self.queue.iter().filter(|r| r.plan == p.number) {
                                self.agent.snapshots.stopped(super::snapshots::key(r));
                            }
                            self.queue.retain(|r| r.plan != p.number);
                            if let Some(a) = self.active(&p.number) {
                                a.run.cancel();
                            }
                        } else if stopping {
                            self.make.stop();
                            self.later.clear();
                        } else if task == Task::Compute {
                            self.run_chosen(&[self.selected], ctx);
                        } else {
                            self.order(&[p], task, None, &Texts::default(), ctx);
                        }
                    }
                });
                if task == Task::Geometry {
                    ui.horizontal(|ui| {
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
                }
            }
        });
        if self.hec_ras {
            ui.small("HEC-RAS handles all three when computing.");
        }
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

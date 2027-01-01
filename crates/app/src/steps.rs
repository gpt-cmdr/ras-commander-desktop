//! One action per step. The window and project_state use the same reading of the records.
use super::*;
use native::{GeometryFile, Task, Texts};
use plans::Lead;
use ras_gui_core::{project::Age, solvers::local_date};
use serde_json::{Value, json};

pub(super) type Step = (Task, &'static str, &'static str);
pub(super) const STEPS: [Step; 3] = [
    (Task::Geometry, "geometry", "Geometry preprocessor"),
    (Task::Prepare, "pre-compute", "Pre-compute"),
    (Task::Compute, "compute", "Compute"),
];

struct State {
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
    }
}

fn dated(who: &str, ms: Option<u64>, brief: bool) -> String {
    let Some(ms) = ms else { return who.to_owned() };
    let Some(time) = std::time::UNIX_EPOCH.checked_add(Duration::from_millis(ms)) else {
        return who.to_owned();
    };
    let date = local_date(time);
    if brief {
        let now = local_date(std::time::SystemTime::now());
        format!("{who} · {}", short(&date, &now[..4]))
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

fn tables(p: &PlanRow) -> Option<&GeometryFile> {
    p.tables.as_ref().ok()?.first()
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
            let doing = &self.make.doing;
            let now = self.make.standing(n);
            let word = now.map_or_else(
                || doing.step_word(),
                |s| {
                    let time = s.time();
                    if time.is_empty() {
                        s.headline()
                    } else {
                        format!("{} · {time}", s.headline())
                    }
                },
            );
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
                let (word, tone) = match (f.started_ms, f.changed) {
                    (None, _) if f.unreadable => ("Unreadable".into(), Warn),
                    (_, true) => ("Inputs changed".into(), Warn),
                    (None, false) => ("In the project".into(), Idle),
                    (Some(_), false) => {
                        let version = f.version.as_deref().unwrap_or("version not recorded");
                        return State {
                            made,
                            ..detailed(format!("HEC-RAS {version}"), Good, provenance(f))
                        };
                    }
                };
                detailed(word, tone, provenance(f))
            }
            Task::Prepare => {
                let Input::Ready { newer_sources, .. } = &p.input else {
                    return state("Not made", Idle);
                };
                let change = (!newer_sources.is_empty()).then(|| {
                    format!(
                        "Newer inputs (by date only): {}. HEC-RAS will prepare this again.",
                        newer_sources.join(", ")
                    )
                });
                if let Some(who) = &p.prepared_by {
                    return product(who, made, change);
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
                    let who = format!("HEC-RAS {}", p.results_from);
                    let change = match p.age_of_results() {
                        Age::Edited => changed(p, Age::Edited),
                        _ => None,
                    };
                    return product(&who, made, change);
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
                for ((task, _, title), group) in
                    STEPS.into_iter().zip([geometries.as_slice(), plans])
                {
                    let problem = plans.iter().find_map(|p| self.step_block(p, task));
                    let button = egui::Button::new(format!("{title} only"));
                    let action = ui.add_enabled(problem.is_none(), button);
                    let hint = problem.unwrap_or_default();
                    if action.on_disabled_hover_text(hint).clicked() {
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

    fn show_state(&self, ui: &mut Ui, p: &PlanRow, step: Step, state: State) {
        let (task, key, title) = step;
        if task == Task::Compute && state.tone == Tone::Going {
            if let Some(a) = self.active(&p.number) {
                return a.bar(ui, indent(ui));
            }
            if let Some(now) = self.make.standing(&p.number) {
                return look::standing(ui, &now, indent(ui));
            }
        }
        let mut word = dated(&state.word, state.made, true);
        let mut detail = if state.tone == Tone::Good && task == Task::Geometry {
            state.detail
        } else {
            format!(
                "{}\n{}",
                dated(&state.word, state.made, false),
                state.detail
            )
        };
        if task != Task::Compute && state.tone != Tone::Going {
            let by = self.with_step(p, task);
            if !word.starts_with(&by) {
                detail = format!("Run with {by}\n{detail}");
                if state.made.is_none() {
                    word = format!("{by} · {word}");
                }
            }
        }
        let detail = format!("{title} — {detail}");
        under_title(ui, |ui| {
            ui.spacing_mut().button_padding.x = 0.;
            // Keep the version and state together in the smallest window.
            if ui.available_width() < 180. {
                word = word.replace("HEC-RAS ", "");
            }
            let text = state.tone.text(ui, &word);
            let label = egui::Button::new(text.small())
                .frame_when_inactive(false)
                .truncate();
            let label = ui.add(label).accessible_name(format!("Details of {key}"));
            label
                .ctx
                .accesskit_node_builder(label.id, |n| n.set_description(&detail));
            egui::Popup::menu(&label).show(|ui| text_box(ui, &detail));
        });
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
            ui.spacing_mut().item_spacing = egui::vec2(5., 1.);
            for step @ (task, key, title) in STEPS {
                if task != Task::Geometry {
                    ui.add_space(5.);
                }
                let state = self.step_state(p, task);
                let stopping = state.tone == Tone::Going;
                let active = self.active(&p.number).is_some();
                let engine = task == Task::Compute && if stopping { active } else { !self.hec_ras };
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
                let what = match (stopping, again) {
                    (true, _) => "Stop",
                    (_, true) => "Run again",
                    _ => "Run",
                };
                let leads = matches!(
                    (self.lead(p), task),
                    (Lead::Prepare, Task::Prepare) | (Lead::Run, Task::Compute)
                );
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
                frame::steady(ui, ("step", &p.number, key, stopping), |ui| {
                    let run = ui
                        .horizontal(|ui| {
                            let can = stopping || block.is_none();
                            let button = look::step_button(ui, can, what, leads && !stopping);
                            let mut run = button.accessible_name(name);
                            ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
                            // A rerun can use a different version from the one that made the file.
                            if task != Task::Compute && state.made.is_some() {
                                let by = self.with_step(p, task);
                                if !state.word.starts_with(&by) {
                                    if ui.available_width() > 70. {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(by.replace("HEC-RAS ", "")).small(),
                                            )
                                            .truncate(),
                                        );
                                    }
                                    run = run.on_hover_text(format!("Run with {by}"));
                                }
                            }
                            if task == Task::Compute
                                && let Some(v) = self.own_version(p)
                            {
                                ui.label(v);
                            }
                            if stopping && !engine {
                                run.on_hover_text("Stop this job and the remaining HEC-RAS work")
                            } else {
                                run.on_disabled_hover_text(block.unwrap_or_default())
                            }
                        })
                        .inner;
                    self.show_state(ui, p, step, state);
                    if prepare && !stopping {
                        egui::Popup::menu(&run).show(|ui| {
                            ui.label(format!("{} needs its input files first.", p.number));
                            ui.label(self.with_step(p, Task::Prepare));
                            let yes = egui::Button::new("Pre-compute and run");
                            if ui.add_enabled(run.enabled(), yes).clicked() {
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
                    under_title(ui, |ui| {
                        if ui.available_width() < 150. {
                            ui.spacing_mut().button_padding.x = 3.;
                        }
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
            if self.hec_ras {
                under_title(ui, |ui| {
                    let text = RichText::new("HEC-RAS handles all three when computing.").small();
                    ui.add(egui::Label::new(text).wrap());
                });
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

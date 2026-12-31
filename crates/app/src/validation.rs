//! Existing results only. The list comes from the open project, never from opening a result here.
use super::*;
use ras_gui_core::validate::{self as v, Fact, Fact::Known, Numbers, Row, Settings as Limits};
use std::sync::atomic::AtomicBool;

mod table;
use table::*;

struct Entry {
    path: PathBuf,
    name: String,
    date: u64,
    hec: bool,
    old: bool,
    repeat: bool,
}

type Answer = Result<Option<(Arc<v::Comparison>, bool)>, v::Refused>;

#[derive(Default)]
pub(super) struct Page {
    plan: Option<usize>,
    entries: Vec<Entry>,
    pair: [usize; 2],
    inputs: Vec<(PathBuf, Option<u64>)>,
    pub(super) work: Option<Job<Answer>>,
    pub(super) cancel: Arc<AtomicBool>,
    percent: Arc<AtomicUsize>,
    pub(super) table: Option<Arc<v::Comparison>>,
    error: Option<v::Refused>,
    row: Option<usize>,
    old: bool,
    limits: Option<Limits>,
    next: Option<Instant>,
    checking: bool,
}

fn hec(file: &v::ResultFile) -> bool {
    file.origin.file.program == Known("HEC-RAS")
        && !file
            .origin
            .record
            .as_ref()
            .is_ok_and(|r| r.program == Known("Fast Unsteady Engine"))
}

impl Page {
    pub(super) fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub(super) fn clear(&mut self) {
        self.stop();
        *self = Self {
            work: self.work.take(),
            cancel: self.cancel.clone(),
            ..Default::default()
        };
    }

    pub(super) fn progress(&self) -> Option<String> {
        self.work.as_ref()?;
        Some(if self.checking {
            "Checking files…".into()
        } else {
            format!("Comparing  {}%", self.percent.load(Ordering::Relaxed))
        })
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.work else { return };
        ctx.request_repaint_after(Duration::from_millis(80));
        job.poll_or(|| {
            Err(v::Refused {
                reason: "Comparison stopped unexpectedly.".into(),
                detail: None,
            })
        });
        let Some(Job::Ready(answer)) = self.work.take_if(|j| j.ready().is_some()) else {
            return;
        };
        let check = std::mem::take(&mut self.checking);
        self.next = Some(Instant::now() + Duration::from_secs(60));
        if self.cancel.load(Ordering::Relaxed) {
            return;
        }
        self.error = None;
        match answer {
            Err(e) => {
                self.old = self.table.is_some();
                self.error = Some(e);
                self.next = None;
            }
            Ok(Some((_, old))) if check => self.old = old,
            Ok(Some((c, old))) => {
                self.old = old;
                for (i, f) in c.files.iter().take(2).enumerate() {
                    self.pair[i] = self.entries.iter().position(|r| r.path == f.path).unwrap();
                }
                self.table = Some(c);
                self.row = None;
                self.limits = None;
            }
            Ok(None) => (),
        }
    }

    fn start(&mut self, ctx: &egui::Context, limits: Option<Limits>, check: bool) {
        if self.work.is_some() {
            return;
        }
        self.cancel = Arc::default();
        self.percent = Arc::default();
        self.checking = check;
        let cancel = self.cancel.clone();
        let percent = self.percent.clone();
        let inputs = self.inputs.clone();
        let previous = self.table.clone();
        let mut pair = self.pair.map(|i| self.entries[i].path.clone());
        let repeats: Vec<_> = self
            .entries
            .iter()
            .filter(|e| e.repeat)
            .map(|e| e.path.clone())
            .collect();
        let old = self
            .entries
            .iter()
            .enumerate()
            .any(|(i, e)| (self.pair.contains(&i) || e.repeat) && e.old);
        self.error = None;
        self.work = Some(Job::start(ctx, move || {
            let changed = || {
                inputs
                    .iter()
                    .any(|(p, date)| engine::written_ms(p) != *date)
            };
            if check {
                let c = previous.unwrap();
                let mut stale = old || changed();
                for f in &c.files {
                    match f.matches_until(&f.path, v::Check::Contents, &cancel) {
                        Ok(true) => (),
                        Ok(false) => {
                            stale = true;
                            break;
                        }
                        Err(e) => {
                            return Err(v::Refused {
                                reason: "Could not check the results.".into(),
                                detail: Some(e.to_string()),
                            });
                        }
                    }
                }
                return Ok(Some((c, stale)));
            }
            let paths: Vec<_> = repeats.iter().map(PathBuf::as_path).collect();
            let compare = |pair: &[PathBuf; 2]| {
                v::compare_with_repeats(&pair[0], &pair[1], &paths, limits, &cancel, &|p| {
                    percent.store((100. * p) as usize, Ordering::Relaxed)
                })
            };
            let mut answer = compare(&pair)?;
            // A solver result may have been copied over the project's own result.
            if answer
                .as_ref()
                .is_some_and(|c| !hec(&c.files[0]) && hec(&c.files[1]))
            {
                pair.swap(0, 1);
                answer = compare(&pair)?;
            }
            if let (Some(c), Some(before)) = (&answer, previous)
                && limits.is_some()
                && (c.unit != before.unit
                    || c.files
                        .iter()
                        .map(|f| f.sha256)
                        .ne(before.files.iter().map(|f| f.sha256)))
            {
                return Err(v::Refused {
                    reason: "Out of date. The results changed before recounting.".into(),
                    detail: None,
                });
            }
            Ok(answer.map(|c| (Arc::new(c), old || changed())))
        }));
    }

    fn choose(&mut self, project: &Project, runs: &[Record], i: usize) {
        self.clear();
        self.plan = Some(i);
        let p = &project.plans[i];
        self.inputs = p.source_dates.clone();
        let old = |ms| p.edited_ms.is_some_and(|t| t > ms);
        let mut add = |path: &Path, mut name: String, date: u64, hec, old: bool| {
            if old {
                name.insert_str(0, "Out of date · ");
            }
            if let Ok(ms @ 1..) = i64::try_from(date) {
                name += &format!(" · {} UTC", v::Moment(ms));
            }
            self.entries.push(Entry {
                path: path.into(),
                name,
                date,
                hec,
                old,
                repeat: false,
            });
        };
        if let Some((path, date)) = &p.project_result {
            let version = if p.native_results.as_ref() == Some(path) {
                &p.results_from
            } else {
                ""
            };
            add(
                path,
                format!("Project result {version} · as found"),
                date.unwrap_or_default(),
                true,
                date.is_some_and(old),
            );
        }
        for r in project
            .hec_ras_runs
            .iter()
            .filter(|r| r.plan == p.number && r.status() == Status::Written)
        {
            if let Some(path) = &r.output {
                add(
                    path,
                    format!("HEC-RAS {} · finished", r.hec_ras),
                    r.started_ms,
                    true,
                    old(r.read_ms),
                );
            }
        }
        for r in runs
            .iter()
            .filter(|r| r.plan == p.number && r.status == Status::Written)
        {
            if let Some(path) = &r.output
                && r.report["placeholder"] != true
                && r.report["solution"] != "placeholder"
            {
                let solver = r
                    .solver()
                    .or_else(|| r.asked())
                    .and_then(Solver::from_flag)
                    .map_or("solver not recorded", Solver::label);
                let version = r.engine_version().unwrap_or("");
                let date = r.started_unix.saturating_mul(1000);
                add(
                    path,
                    format!("Fast Unsteady {version} · {solver} · finished"),
                    date,
                    false,
                    old(r.input_written_ms.unwrap_or(date)),
                );
            }
        }
        self.entries
            .sort_by_key(|r| (r.old, !r.hec, std::cmp::Reverse(r.date)));
        let solver = self.entries.iter().position(|e| !e.hec && !e.old);
        self.pair = [0, solver.unwrap_or(1).max(1)];
        self.order();
    }

    fn order(&mut self) {
        let [a, b] = self.pair;
        if self.entries.get(b).is_some_and(|e| e.hec) && !self.entries[a].hec {
            self.pair.swap(0, 1);
        }
    }

    fn pick(&mut self, ui: &mut Ui) {
        let sides = self.entries.len().min(2);
        let mut pair = self.pair;
        let mut changed = false;
        let can_repeat = self.entries.get(pair[0]).is_some_and(|e| e.hec && !e.old);
        let mut repeats = false;
        for (i, e) in self.entries.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                for (j, side) in ["First", "Second"].iter().enumerate().take(sides) {
                    if ui
                        .selectable_label(pair[j] == i, (j + 1).to_string())
                        .accessible_name(format!("{side} · {}", e.name))
                        .clicked()
                    {
                        if pair[1 - j] == i {
                            pair.swap(0, 1)
                        } else {
                            pair[j] = i
                        }
                    }
                }
                if can_repeat && e.hec && !e.old && !pair.contains(&i) {
                    repeats = true;
                    changed |= ui
                        .checkbox(&mut e.repeat, "")
                        .on_hover_text("Repeat with the same inputs")
                        .accessible_name(format!("Repeat {}", i + 1))
                        .changed();
                }
                ui.add(egui::Label::new(&e.name).truncate())
                    .on_hover_text(&e.name);
            });
        }
        if pair != self.pair {
            for e in &mut self.entries {
                e.repeat = false
            }
            self.pair = pair;
            self.order();
            changed = true;
        }
        if changed {
            self.old = false;
            self.table = None;
            self.error = None;
            self.row = None;
            self.limits = None;
        }
        if repeats {
            ui.small("Tick repeats with the same inputs.");
        }
    }
}

impl App {
    pub(super) fn validate_page(&mut self, ui: &mut Ui) {
        let project = self.project.as_ref().unwrap();
        if project.plans.is_empty() {
            ui.label("No plans");
            return;
        }
        let page = &mut self.validation;
        if page.plan.is_none() {
            page.choose(project, &self.runs, self.selected);
        }
        let width = ui.available_width();
        egui::Panel::left("validation")
            .default_size((width * 0.28).clamp(240., 380.))
            .max_size((width * 0.32).min((width - 680.).max(225.)))
            .frame(look::panel(ui))
            .show(ui, |ui| {
                ui.heading("Choose a plan");
                egui::ScrollArea::vertical()
                    .id_salt("plans")
                    .max_height(ui.available_height() * 0.4)
                    .show(ui, |ui| {
                        for (i, p) in project.plans.iter().enumerate() {
                            let name = format!("{}  {}", p.number, p.title);
                            if ui
                                .add(
                                    egui::Button::selectable(page.plan == Some(i), &name)
                                        .truncate(),
                                )
                                .on_hover_text(&name)
                                .clicked()
                            {
                                page.choose(project, &self.runs, i);
                            }
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.heading("Results");
                    if primary(
                        ui,
                        page.entries.len() >= 2 && page.work.is_none(),
                        "Compare",
                    )
                    .clicked()
                    {
                        page.start(ui.ctx(), None, false)
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt("files")
                    .show(ui, |ui| {
                        ui.add_enabled_ui(page.work.is_none(), |ui| page.pick(ui));
                        let plan = &project.plans[page.plan.unwrap()];
                        if page.entries.len() < 2 {
                            ui.label(if page.entries.is_empty() {
                                "No results for this plan"
                            } else {
                                "One more result needed"
                            });
                        }
                        for (i, r) in self.runs.iter().enumerate() {
                            if r.plan != plan.number || r.status == Status::Written {
                                continue;
                            }
                            ui.label(match r.status {
                                Status::Running | Status::Starting => "Running",
                                Status::Unknown => "Unknown",
                                Status::Cancelled => "Stopped",
                                Status::Refused => "Refused",
                                _ => "Failed",
                            });
                            if let Some(m) = &r.message {
                                ui.push_id(i, |ui| ui.collapsing("Details", |ui| ui.label(m)));
                            }
                        }
                        if self.running.iter().any(|a| a.run.plan == plan.number)
                            || self.make.stage(&plan.number) == Some(true)
                        {
                            ui.label("Running");
                        }
                    });
            });
        if let Some(c) = page.table.clone()
            && let Some(i) = page.row
        {
            egui::Panel::right("row")
                .default_size(238.)
                .max_size((width * 0.23).clamp(200., 300.))
                .frame(look::panel(ui))
                .show(ui, |ui| {
                    if ui.button("Close details").clicked() {
                        page.row = None
                    }
                    egui::ScrollArea::vertical().show(ui, |ui| details(ui, &c, &c.rows[i]));
                });
        }
        egui::CentralPanel::default()
            .frame(look::panel(ui))
            .show(ui, |ui| page.center(ui));
    }
}

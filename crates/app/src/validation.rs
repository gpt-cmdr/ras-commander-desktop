//! Existing results only. The list comes from the open project, never from opening a result here.
use super::*;
use ras_gui_core::validate::{self as v, Fact, Fact::Known, Numbers, Row, Settings as Limits};
use std::sync::atomic::AtomicBool;

mod copy;
mod table;
use table::*;

const CHOICES: [(&str, f32); 3] = [("First", 30.), ("Second", 42.), ("Repeat", 40.)];

struct Entry {
    path: PathBuf,
    name: String,
    when: String,
    date: u64,
    source_date: u64,
    hec: bool,
    old: bool,
    repeat: bool,
}

type Answer = Result<Option<(Arc<v::Comparison>, bool)>, v::Refused>;

#[derive(Default)]
pub(super) struct Page {
    plan: Option<usize>,
    number: String,
    project: String,
    title: String,
    project_file: Option<PathBuf>,
    automatic: Option<Job<Result<bool, v::Refused>>>,
    edit: table::Editor,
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

fn date_text(date: u64, old: bool) -> String {
    let mut when = i64::try_from(date)
        .ok()
        .filter(|&ms| ms > 0)
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map_or_else(
            || "Date not recorded".into(),
            |t| {
                t.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            },
        );
    if old {
        when += " · Out of date";
    }
    when
}

fn millis(time: std::time::SystemTime) -> u64 {
    time.duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn run_label(r: &Record) -> String {
    let version = r
        .engine_version()
        .map_or(String::new(), |v| format!(" {v}"));
    let mut name = results_panel::run_name(r);
    if r.solver().is_none()
        && let Some(key) = r.asked()
    {
        let requested = match Solver::from_flag(key) {
            Some(s) => s.label(),
            None => key,
        };
        name += &format!(" (requested {requested})");
    }
    format!("{name} · Fast Unsteady Engine{version}")
}

fn unavailable(e: std::io::Error) -> v::Refused {
    v::Refused {
        reason: "Could not check the results.".into(),
        detail: Some(e.to_string()),
    }
}

fn changed(inputs: &[(PathBuf, Option<u64>)]) -> Result<bool, v::Refused> {
    for (path, before) in inputs {
        let now = match path.metadata().and_then(|m| m.modified()) {
            Ok(t) => Some(millis(t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(unavailable(e)),
        };
        if now != *before {
            return Ok(true);
        }
    }
    Ok(false)
}

fn check_files(
    c: &v::Comparison,
    inputs: &[(PathBuf, Option<u64>)],
    contents: Option<(&AtomicBool, &AtomicUsize)>,
) -> Result<bool, v::Refused> {
    let mut stale = changed(inputs)?;
    let all: u64 = c.files.iter().map(|f| f.length).sum();
    let mut before = 0;
    for f in &c.files {
        let say = |p: f64| {
            let done = before as f64 + p * f.length as f64;
            if let Some((_, percent)) = contents {
                percent.store(
                    (100. * done / all.max(1) as f64) as usize,
                    Ordering::Relaxed,
                );
            }
        };
        let check = match contents {
            Some((cancel, _)) => v::Check::Contents { cancel, say: &say },
            None => v::Check::SizeAndDate,
        };
        stale |= !f.matches(&f.path, check).map_err(unavailable)?;
        before += f.length;
    }
    Ok(stale)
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
        let what = if self.checking {
            "Checking files"
        } else {
            "Comparing"
        };
        let percent = self.percent.load(Ordering::Relaxed);
        Some(format!("{what}  {percent}%"))
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        if let Some(job) = &mut self.automatic {
            job.poll_or(|| Err(unavailable(std::io::Error::other("Check interrupted"))));
            if let Some(Job::Ready(result)) = self.automatic.take_if(|j| j.ready().is_some()) {
                self.next = Some(Instant::now() + Duration::from_secs(60));
                match result {
                    Ok(old) => {
                        self.old |= old;
                        if self
                            .error
                            .as_ref()
                            .is_some_and(|e| e.reason == "Could not check the results.")
                        {
                            self.error = None;
                        }
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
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
                self.old |= self.table.is_some() && e.reason.starts_with("Out of date.");
                self.error = Some(e);
            }
            Ok(Some((_, old))) if check => self.old = old,
            Ok(Some((c, old))) => {
                self.old = old;
                for (i, f) in c.files.iter().enumerate() {
                    let Some(index) = self.entries.iter().position(|e| e.path == f.path) else {
                        return;
                    };
                    if i < 2 {
                        self.pair[i] = index;
                    }
                    let e = &mut self.entries[index];
                    e.date = millis(f.modified);
                    if Some(&e.path) == self.project_file.as_ref() || f.origin.record.is_err() {
                        e.old = self
                            .inputs
                            .iter()
                            .any(|(_, t)| t.is_some_and(|t| t > e.date));
                    }
                    e.when = date_text(e.date, e.old);
                    self.old |= e.old;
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
        self.automatic = None;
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
        let recount = limits.is_some();
        let custom = previous
            .as_ref()
            .filter(|c| c.settings != Limits::of(c.unit));
        let limits = limits.or_else(|| custom.map(|c| c.settings));
        let old = self
            .entries
            .iter()
            .enumerate()
            .any(|(i, e)| (self.pair.contains(&i) || e.repeat) && e.old);
        self.error = None;
        self.work = Some(Job::start(ctx, move || {
            if check {
                let c = previous.unwrap();
                let stale = check_files(&c, &inputs, Some((&cancel, &percent)))?;
                return Ok(Some((c, stale || old)));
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
                && recount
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
            let stale = changed(&inputs)?;
            Ok(answer.map(|c| (Arc::new(c), stale)))
        }));
    }

    // Resolve the plan by number and the choices by path, even when sorting changes.
    pub(super) fn refresh(&mut self, project: &Project, runs: &[Record]) {
        if self.plan.is_none() {
            return;
        }
        let Some(i) = project.plans.iter().position(|p| p.number == self.number) else {
            self.clear();
            return;
        };
        let mut fresh = Self::default();
        fresh.choose(project, runs, i);
        let mut unchanged = self.inputs == fresh.inputs;
        for (old, e) in self
            .entries
            .iter()
            .enumerate()
            .filter(|(i, e)| self.pair.contains(i) || e.repeat)
        {
            let Some(index) = fresh.entries.iter().position(|n| n.path == e.path) else {
                unchanged = false;
                break;
            };
            let n = &mut fresh.entries[index];
            let same_date = n.source_date == e.source_date || n.source_date == e.date;
            if !same_date || n.name != e.name {
                unchanged = false;
                break;
            }
            n.date = e.date;
            n.when.clone_from(&e.when);
            n.old = e.old;
            n.repeat = e.repeat;
            for side in 0..2 {
                if old == self.pair[side] {
                    fresh.pair[side] = index;
                }
            }
        }
        if unchanged && self.entries.len() >= 2 {
            self.plan = fresh.plan;
            self.pair = fresh.pair;
            self.entries = fresh.entries;
            self.title = fresh.title;
            self.project = fresh.project;
            self.next = Some(Instant::now());
        } else {
            let stopped = self.work.is_some();
            self.choose(project, runs, i);
            if stopped {
                self.error = Some(v::Refused {
                    reason: "Comparison stopped because the results or inputs changed.".into(),
                    detail: None,
                });
            }
        }
    }

    fn choose(&mut self, project: &Project, runs: &[Record], i: usize) {
        self.clear();
        self.plan = Some(i);
        let p = &project.plans[i];
        self.number.clone_from(&p.number);
        self.title.clone_from(&p.title);
        self.project.clone_from(&project.title);
        self.project_file = p.project_result.as_ref().map(|(p, _)| p.clone());
        self.inputs = p.source_dates.clone();
        let old = |ms| p.edited_ms.is_some_and(|t| t > ms);
        let mut add = |path: &Path, name: String, date: u64, hec, old: bool| {
            self.entries.push(Entry {
                path: path.into(),
                name,
                when: date_text(date, old),
                date,
                source_date: date,
                hec,
                old,
                repeat: false,
            });
        };
        if let Some((path, date)) = &p.project_result {
            add(
                path,
                "Project result".into(),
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
                    format!("HEC-RAS {}", r.hec_ras),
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
                let date = r.started_unix.saturating_mul(1000);
                add(
                    path,
                    run_label(r),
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
        let mut pair = self.pair;
        let mut changed = false;
        let can_repeat = self.entries.get(pair[0]).is_some_and(|e| e.hec && !e.old);
        let mut repeats = false;
        let count = self.entries.len();

        let selected = self.pair;
        for (i, e) in self
            .entries
            .iter_mut()
            .enumerate()
            .filter(|(i, e)| *i < 100 || selected.contains(i) || e.repeat)
        {
            ui.horizontal(|ui| {
                for (j, (side, width)) in CHOICES.into_iter().enumerate() {
                    ui.allocate_ui_with_layout(
                        egui::vec2(width, 31.),
                        egui::Layout::top_down(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(width);
                            ui.add_space(5.);
                            let label = format!("{side} · {} · {}", e.name, e.when);
                            if j < 2 && j < count {
                                if ui.radio(pair[j] == i, "").accessible_name(label).clicked() {
                                    if pair[1 - j] == i {
                                        pair.swap(0, 1);
                                    } else {
                                        pair[j] = i;
                                    }
                                }
                            } else if j == 2 && can_repeat && e.hec && !e.old && !pair.contains(&i)
                            {
                                repeats = true;
                                changed |= ui
                                    .checkbox(&mut e.repeat, "")
                                    .on_hover_text("Repeat with the same inputs")
                                    .accessible_name(label)
                                    .changed();
                            }
                        },
                    );
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.;
                    ui.add(egui::Label::new(&e.name).wrap())
                        .on_hover_text(&e.name);
                    ui.add(egui::Label::new(egui::RichText::new(&e.when).weak()).truncate())
                        .on_hover_text(&e.when);
                });
            });
        }
        let extra = self
            .entries
            .iter()
            .enumerate()
            .skip(100)
            .filter(|(i, e)| !selected.contains(i) && !e.repeat)
            .count();
        if extra > 0 {
            ui.weak(format!("{extra} more results"));
        }
        let before = self.pair;
        self.pair = pair;
        self.order();
        if self.pair != before {
            for e in &mut self.entries {
                e.repeat = false
            }

            changed = true;
        }
        if changed {
            self.automatic = None;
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
    pub(super) fn refresh_validation(&mut self) {
        if let Some(project) = &self.project {
            self.validation.refresh(project, &self.runs);
        }
    }

    pub(super) fn validate_page(&mut self, ui: &mut Ui) {
        let project = self.project.as_ref().unwrap();
        if project.plans.is_empty() {
            ui.label("No plans");
            return;
        }
        let version = self
            .description()
            .map(|d| d.version.clone())
            .unwrap_or_default();
        let page = &mut self.validation;
        if page.plan.is_none() {
            page.choose(project, &self.runs, self.selected);
        }
        let width = ui.available_width();
        egui::Panel::left("validation")
            .min_size(320.)
            .default_size(380.)
            .max_size((width * 0.32).max(344.))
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
                                && page.plan != Some(i)
                            {
                                page.choose(project, &self.runs, i);
                            }
                        }
                    });
                ui.separator();
                ui.heading("Results");
                look::dense(ui);
                ui.spacing_mut().item_spacing.x = 2.;
                if !page.entries.is_empty() {
                    ui.horizontal(|ui| {
                        for (side, width) in CHOICES {
                            ui.add_sized(
                                [width, 16.],
                                egui::Label::new(egui::RichText::new(side).strong()),
                            );
                        }
                    });
                }
                egui::ScrollArea::vertical()
                    .id_salt("files")
                    .max_height((ui.available_height() - 34.).max(40.))
                    .min_scrolled_height(40.)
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
                        for reason in plan
                            .results_not_read
                            .iter()
                            .chain(self.make.failed.get(&plan.number))
                        {
                            ui.label(reason);
                        }
                        for run in project
                            .hec_ras_runs
                            .iter()
                            .filter(|r| r.plan == plan.number)
                        {
                            if let Some(why) = run.why() {
                                ui.label(format!(
                                    "{} · {} · {why}",
                                    results_panel::hec_ras_run_name(run),
                                    date_text(run.started_ms, false)
                                ));
                            }
                        }
                        for r in self
                            .runs
                            .iter()
                            .filter(|r| r.plan == plan.number && r.status != Status::Written)
                        {
                            let status = match r.status {
                                Status::Running | Status::Starting => "Running",
                                s => results_panel::status(s).1,
                            };
                            ui.label(format!("{} · {status}", run_label(r)));
                            ui.weak(date_text(r.started_unix.saturating_mul(1000), false));
                            if let Some(m) = &r.message {
                                ui.label(m);
                            }
                        }
                        for a in self.running.iter().filter(|a| a.run.plan == plan.number) {
                            let name = a.run.resumed().map(run_label).unwrap_or_else(|| {
                                format!(
                                    "Fast Unsteady Engine {version} · requested {}",
                                    a.run.solver.label()
                                )
                            });
                            let elapsed = a.run.started.elapsed();
                            ui.label(format!("{name} · Running ({:.0} s)", elapsed.as_secs_f64()));
                            if let Some(start) = std::time::SystemTime::now().checked_sub(elapsed) {
                                ui.weak(date_text(millis(start), false));
                            }
                        }
                        if self.make.stage(&plan.number) == Some(true) {
                            ui.label(format!("HEC-RAS · {} · Running", plan.number));
                        }
                    });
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
        if let Some(c) = page.table.clone()
            && let Some(i) = page.row
        {
            egui::Panel::right("row")
                .default_size(238.)
                .max_size((width * 0.22).clamp(180., 300.))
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

#[cfg(test)]
mod repairs;

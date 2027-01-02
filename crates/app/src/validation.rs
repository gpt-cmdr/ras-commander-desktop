//! Choose existing results or ask for the missing runs before comparing.
use super::*;
use ras_gui_core::validate::{self as v, Fact::Known, Numbers, Row, Settings as Limits};
use std::sync::atomic::AtomicBool;

mod copy;
mod difference;
mod missing;
mod report;
mod table;
pub(super) use missing::Batch;
use table::*;

const CHOICES: [(&str, f32); 3] = [("First", 30.), ("Second", 42.), ("Repeat", 40.)];

#[cfg_attr(test, derive(Clone))]
struct Entry {
    path: PathBuf,
    name: String,
    when: String,
    date: u64,
    source_date: u64,
    hec: bool,
    old: bool,
    repeat: bool,
    note: Option<String>,
    /// Whether no record says which inputs it was made from.
    by_date: bool,
}

type Inputs = Vec<(PathBuf, Option<u64>)>;

#[derive(Debug)]
pub(super) enum Answer {
    Compared(Arc<v::Comparison>, Inputs, bool),
    Checked {
        stale: bool,
        different: bool,
        recount: bool,
    },
}

#[derive(Default)]
pub(super) struct Page {
    missing: missing::Panel,
    /// A plan stays here until another choice on its page. Its batch fills the slot when ready.
    pending: HashMap<String, Option<Box<Batch>>>,
    comparing: Option<Box<Batch>>,
    pub(super) plan: Option<usize>,
    number: String,
    project: String,
    title: String,
    project_file: Option<PathBuf>,
    automatic: Option<Job<Result<(bool, bool), v::Refused>>>,
    edit: table::Editor,
    entries: Vec<Entry>,
    pair: [usize; 2],
    show_first: bool,
    inputs: Inputs,
    compared_inputs: Inputs,
    runs_old: bool,
    edited_since_read: bool,
    hash_changed: bool,
    different: bool,
    compact: bool,
    header_height: f32,
    notice: Option<&'static str>,
    pub(super) work: Option<Job<Result<Option<Answer>, v::Refused>>>,
    pub(super) cancel: Arc<AtomicBool>,
    percent: Arc<AtomicUsize>,
    pub(super) table: Option<Arc<v::Comparison>>,
    error: Option<v::Refused>,
    row: Option<usize>,
    diff: difference::Difference,
    old: bool,
    limits: Option<Limits>,
    next: Option<Instant>,
    checking: bool,
    recounting: bool,
    recount_failed: bool,
    /// Whether the last comparison ended without an answer. The one before it is still shown.
    failed: bool,
    pub(super) saving: report::Saving,
}

fn hec(file: &v::ResultFile) -> bool {
    file.origin.file.program == Known("HEC-RAS")
        && !file
            .origin
            .record
            .as_ref()
            .is_ok_and(|r| r.program == Known("Fast Unsteady Engine"))
}

fn result_stride(ui: &Ui) -> f32 {
    (2. * ui.text_style_height(&egui::TextStyle::Body) + 1.).max(34.) + ui.spacing().item_spacing.y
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

// Windows can also report NotFound when the drive or share is offline.
fn check_folder(path: &Path) -> Result<(), v::Refused> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        parent.metadata().map_err(unavailable)?;
    }
    Ok(())
}

fn changed(inputs: &[(PathBuf, Option<u64>)]) -> Result<bool, v::Refused> {
    let mut stale = false;
    for (path, before) in inputs {
        let now = match path.metadata().and_then(|m| m.modified()) {
            Ok(t) => Some(millis(t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                check_folder(path)?;
                None
            }
            Err(e) => return Err(unavailable(e)),
        };
        stale |= now != *before;
    }
    Ok(stale)
}

fn check_files(
    c: &v::Comparison,
    inputs: &[(PathBuf, Option<u64>)],
    contents: Option<(&AtomicBool, &AtomicUsize)>,
) -> Result<(bool, bool), v::Refused> {
    let mut stale = changed(inputs)?;
    let mut different = false;
    let all: u64 = c.files.iter().map(|f| f.length).sum();
    // A report has done something else before.
    let done_before = contents.map_or(0, |(_, percent)| percent.load(Ordering::Relaxed));
    let mut before = 0;
    for f in &c.files {
        let say = |p: f64| {
            let done = before as f64 + p * f.length as f64;
            if let Some((_, percent)) = contents {
                let now = (100. * done / all.max(1) as f64) as usize;
                percent.store(done_before + now, Ordering::Relaxed);
            }
        };
        let check = match contents {
            Some((cancel, _)) => v::Check::Contents { cancel, say: &say },
            None => v::Check::SizeAndDate,
        };
        if !f.matches(&f.path, check).map_err(unavailable)? {
            check_folder(&f.path)?;
            stale = true;
            different = true;
        }
        before += f.length;
    }
    Ok((stale, different))
}

impl Page {
    fn warning(&self) -> Option<&'static str> {
        self.old.then_some(if self.edited_since_read {
            "The plan was edited since the project was read. Press F5, then Compare."
        } else {
            "Out of date"
        })
    }

    pub(super) fn stop(&self) {
        self.diff.cancel();
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn disarm(&mut self) {
        self.comparing = None;
        self.pending.remove(&self.number);
    }

    pub(super) fn clear(&mut self) {
        self.pending.clear();
        self.clear_plan();
    }

    fn clear_plan(&mut self) {
        self.stop();
        *self = Self {
            pending: std::mem::take(&mut self.pending),
            work: self.work.take(),
            cancel: self.cancel.clone(),
            // A report holds the comparison of the click, whatever is chosen after it.
            saving: std::mem::take(&mut self.saving),
            ..Default::default()
        };
    }

    pub(super) fn progress(&self) -> Option<String> {
        if self.work.is_none() || self.cancel.load(Ordering::Relaxed) {
            return self.diff.progress();
        }
        let what = if self.checking {
            "Checking files"
        } else {
            "Comparing"
        };
        let percent = self.percent.load(Ordering::Relaxed);
        Some(format!("{what}  {percent}%"))
    }

    fn can_map(&self) -> bool {
        !self.different
            && !self.recount_failed
            && self.limits.is_none()
            && (self.work.is_none() || self.checking)
    }

    fn checked(&mut self, stale: bool, different: bool, hashed: bool) {
        // A date check cannot undo a mismatch it could never have seen.
        if hashed {
            self.recount_failed = false;
            self.hash_changed = different;
        }
        self.different = different || self.hash_changed;
        self.old = stale || self.runs_old || self.different;
        if self.different {
            self.diff = Default::default();
        }
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        self.poll_saving(ctx);
        if self.diff.poll(ctx) {
            self.checked(true, true, false);
        }
        if let Some(job) = &mut self.automatic {
            job.poll_or(|| Err(unavailable(std::io::Error::other("Check interrupted"))));
            if let Some(Job::Ready(result)) = self.automatic.take_if(|j| j.ready().is_some()) {
                self.next = Some(Instant::now() + Duration::from_secs(60));
                match result {
                    Ok((old, different)) => {
                        self.checked(old, different, false);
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
        self.comparing = None;
        let compared = !std::mem::take(&mut self.checking);
        self.next = Some(Instant::now() + Duration::from_secs(60));
        if self.cancel.load(Ordering::Relaxed) {
            return;
        }
        self.error = None;
        match answer {
            Err(e) => {
                self.recount_failed |= self.recounting;
                self.failed |= compared;
                self.old |= self.table.is_some() && e.reason.starts_with("Out of date.");
                self.error = Some(e);
            }
            Ok(Some(Answer::Checked {
                stale,
                different,
                recount,
            })) => {
                self.checked(stale, different, true);
                self.failed |= recount;
                if recount {
                    self.error = Some(v::Refused {
                        reason: "Out of date. The results changed before recounting.".into(),
                        detail: None,
                    });
                }
            }
            Ok(Some(Answer::Compared(c, inputs, old))) => {
                self.failed = false;
                self.compared_inputs = inputs;
                self.edited_since_read = old;
                self.recount_failed = false;
                self.hash_changed = false;
                self.different = false;
                self.runs_old = false;
                for (i, f) in c.files.iter().enumerate() {
                    let Some(index) = self.entries.iter().position(|e| e.path == f.path) else {
                        return;
                    };
                    if i < 2 {
                        self.pair[i] = index;
                    }
                    let e = &mut self.entries[index];
                    // A recorded run depends on when it read the inputs, not when it finished.
                    if Some(&e.path) == self.project_file.as_ref() {
                        e.date = millis(f.modified);
                        e.old = self
                            .inputs
                            .iter()
                            .any(|(_, t)| t.is_some_and(|t| t > e.date));
                        e.when = date_text(e.date, e.old);
                    }
                    self.runs_old |= e.old;
                }
                self.old = old || self.runs_old;
                let row = self
                    .table
                    .as_ref()
                    .and_then(|before| before.rows.get(self.diff.index?));
                self.row = None;
                self.diff = Default::default();
                self.diff.index = row.and_then(|r| {
                    c.rows
                        .iter()
                        .position(|new| new.kind == r.kind && new.quantity == r.quantity)
                });
                self.missing.hint = None;
                self.table = Some(c);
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
        if !check {
            let index = self.diff.index;
            self.diff = Default::default();
            self.diff.index = index;
        }
        let cancel = self.cancel.clone();
        let percent = self.percent.clone();
        let recount = limits.is_some();
        self.recounting = recount;
        let inputs = if check || recount {
            &self.compared_inputs
        } else {
            &self.inputs
        }
        .clone();
        let previous = self.table.clone();
        let expected = self.comparing.as_ref().map(|b| b.expected.clone());
        let mut pair = self.pair.map(|i| self.entries[i].path.clone());
        let repeats: Vec<_> = self
            .entries
            .iter()
            .filter(|e| e.repeat)
            .map(|e| e.path.clone())
            .collect();
        let custom = previous
            .as_ref()
            .filter(|c| c.settings != Limits::of(c.unit));
        let limits = limits
            .or(self.limits)
            .or_else(|| custom.map(|c| c.settings));
        self.notice = None;
        self.error = None;
        self.work = Some(Job::start(ctx, move || {
            if check {
                let c = previous.unwrap();
                let (stale, different) = check_files(&c, &inputs, Some((&cancel, &percent)))?;
                return Ok(Some(Answer::Checked {
                    stale,
                    different,
                    recount: false,
                }));
            }
            let paths: Vec<_> = repeats.iter().map(PathBuf::as_path).collect();
            let compare = |pair: &[PathBuf; 2], limits| {
                v::compare_with_repeats(&pair[0], &pair[1], &paths, limits, &cancel, &|p| {
                    percent.store((100. * p) as usize, Ordering::Relaxed)
                })
            };
            let mut answer = compare(&pair, limits)?;
            // A solver result may have been copied over the project's own result.
            if answer
                .as_ref()
                .is_some_and(|c| !hec(&c.files[0]) && hec(&c.files[1]))
            {
                pair.swap(0, 1);
                answer = compare(&pair, limits)?;
            }
            if let (Some(c), Some(before)) = (&answer, previous) {
                if recount
                    && (c.unit != before.unit
                        || c.files
                            .iter()
                            .map(|f| f.sha256)
                            .ne(before.files.iter().map(|f| f.sha256)))
                {
                    return Ok(Some(Answer::Checked {
                        stale: true,
                        different: true,
                        recount: true,
                    }));
                }
                if c.unit != before.unit && limits.is_some() {
                    answer = compare(&pair, None)?;
                }
            }
            if let (Some(expected), Some(c)) = (expected, &answer) {
                expected.check(c)?;
            }
            let stale = changed(&inputs)?;
            Ok(answer.map(|c| Answer::Compared(Arc::new(c), inputs, stale)))
        }));
    }

    // Resolve the plan by number and the choices by path, even when sorting changes.
    pub(super) fn refresh(&mut self, project: &Project, runs: &[Record]) {
        self.pending
            .retain(|n, _| project.plans.iter().any(|p| p.number == *n));
        if self.plan.is_none() {
            return;
        }
        let Some(i) = project.plans.iter().position(|p| p.number == self.number) else {
            self.clear_plan();
            return;
        };
        let missing = std::mem::take(&mut self.missing);
        let mut fresh = Self::default();
        fresh.choose(project, runs, i);
        let mut unchanged = self.inputs == fresh.inputs;
        let mut pair_found = self.entries.len() >= 2;
        for (old, e) in self
            .entries
            .iter()
            .enumerate()
            .filter(|(i, e)| self.pair.contains(i) || e.repeat)
        {
            let Some(index) = fresh.entries.iter().position(|n| n.path == e.path) else {
                unchanged = false;
                pair_found &= !self.pair.contains(&old);
                continue;
            };
            let n = &mut fresh.entries[index];
            let same_date = n.source_date == e.source_date || n.source_date == e.date;
            unchanged &= same_date && n.name == e.name;
            if same_date
                && self.inputs == fresh.inputs
                && Some(&e.path) == self.project_file.as_ref()
            {
                n.date = e.date;
                n.when.clone_from(&e.when);
                n.old = e.old;
            }
            n.repeat = e.repeat;
            for side in 0..2 {
                if old == self.pair[side] {
                    fresh.pair[side] = index;
                }
            }
        }
        let stopped = self.work.is_some() && !unchanged;
        if pair_found {
            self.plan = fresh.plan;
            self.pair = fresh.pair;
            self.entries = fresh.entries;
            self.title = fresh.title;
            self.project = fresh.project;
            self.project_file = fresh.project_file;
            self.inputs = fresh.inputs;
            self.automatic = None;
            self.next = Some(Instant::now());
            if !unchanged {
                self.stop();
                self.old = self.table.is_some();
            }
        } else {
            let had_table = self.table.is_some();
            self.choose(project, runs, i);
            if had_table {
                self.notice =
                    Some("Comparison cleared because a selected result is no longer available.");
            }
        }
        self.missing = missing;
        self.missing.refresh();
        if stopped {
            self.error = Some(v::Refused {
                reason: "Comparison stopped because the results or inputs changed.".into(),
                detail: None,
            });
        }
    }

    fn choose(&mut self, project: &Project, runs: &[Record], i: usize) {
        // Leaving the page interrupts the work. Only an explicit Stop gives it up.
        if !self.cancel.load(Ordering::Relaxed)
            && let Some(b) = self.comparing.take()
        {
            self.pending.insert(b.plan.clone(), Some(b));
        }
        self.clear_plan();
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
                note: None,
                by_date: true,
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
                    r.input_written_ms.is_some_and(old),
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

    fn pick(&mut self, ui: &mut Ui, viewport: egui::Rect) {
        let mut pair = self.pair;
        let mut changed = false;
        let can_repeat = self.entries.get(pair[0]).is_some_and(|e| e.hec && !e.old);
        let count = self.entries.len();
        let repeats = can_repeat
            && self
                .entries
                .iter()
                .enumerate()
                .any(|(i, e)| e.hec && !e.old && !pair.contains(&i));
        // For long lists reserve exactly two lines per result and draw the visible slice.
        let long = count > 12;
        let stride = result_stride(ui);
        let height = stride - ui.spacing().item_spacing.y;
        let (first, last) = if long {
            (
                (viewport.top() / stride).floor() as usize,
                (viewport.bottom() / stride).ceil() as usize,
            )
        } else {
            (0, count)
        };
        // Keep a Tab target on either side and stable widget IDs as the list scrolls.
        let first = first.saturating_sub(1).min(count);
        let last = (last + 1).min(count);
        ui.skip_ahead_auto_ids(first);
        if first > 0 {
            ui.add_space(first as f32 * stride);
        }
        for i in first..last {
            let e = &mut self.entries[i];
            let mut focused = false;
            let row = ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    if long {
                        ui.set_min_height(height);
                    }
                    for (j, (side, width)) in CHOICES.into_iter().enumerate() {
                        ui.allocate_ui_with_layout(
                            egui::vec2(width, 31.),
                            egui::Layout::top_down(egui::Align::Center),
                            |ui| {
                                ui.set_min_width(width);
                                ui.add_space(5.);
                                let label = format!("{side} · {} · {}", e.name, e.when);
                                if j < 2 && j < count {
                                    let choice = ui.radio(pair[j] == i, "").accessible_name(label);
                                    focused |= choice.gained_focus();
                                    if choice.clicked() {
                                        if pair[1 - j] == i {
                                            pair.swap(0, 1);
                                        } else {
                                            pair[j] = i;
                                        }
                                    }
                                } else if j == 2
                                    && (e.repeat || (can_repeat && e.hec && !e.old))
                                    && !pair.contains(&i)
                                {
                                    let choice = ui
                                        .checkbox(&mut e.repeat, "")
                                        .on_hover_text("Repeat with the same inputs")
                                        .accessible_name(label);
                                    focused |= choice.gained_focus();
                                    changed |= choice.changed();
                                }
                            },
                        );
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.;
                        let name = egui::Label::new(&e.name);
                        ui.add(if long { name.truncate() } else { name.wrap() })
                            .on_hover_text(&e.name);
                        let when = e
                            .note
                            .as_ref()
                            .map_or_else(|| e.when.clone(), |note| format!("{} · {note}", e.when));
                        ui.add(egui::Label::new(egui::RichText::new(&when).weak()).truncate())
                            .on_hover_text(when);
                    });
                })
            });
            if focused {
                row.response.scroll_to_me(None);
            }
        }
        if last < count {
            ui.add_space((count - last) as f32 * stride);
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
            self.disarm();
            self.automatic = None;
            self.old = false;
            if self.table.take().is_some() {
                self.notice = Some("Comparison cleared because the selection changed.");
            }
            self.error = None;
            self.diff = Default::default();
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
        let project = self.project.clone().unwrap();
        if project.plans.is_empty() {
            ui.label("No plans");
            return;
        }
        let version = self
            .description()
            .map(|d| d.version.clone())
            .unwrap_or_default();
        if self.validation.plan.is_none() {
            self.validation.choose(&project, &self.runs, self.selected);
        }
        let width = ui.available_width();
        egui::Panel::left("validation")
            .min_size(320.)
            .default_size(380.)
            .max_size((width * 0.32).max(344.))
            .frame(look::panel(ui))
            .show(ui, |ui| self.validation_column(ui, project, version));
        self.notices_panel(ui);
        frame::steady(ui, "comparison", |ui| self.comparison_area(ui, width));
    }
    fn validation_column(&mut self, ui: &mut Ui, project: Arc<Project>, version: String) {
        let mut area = ui.available_rect_before_wrap();
        area.min.y = area.max.y - ui.spacing().interact_size.y - 4.;
        ui.painter().hline(
            area.x_range(),
            area.top() - 3.,
            ui.visuals().widgets.noninteractive.bg_stroke,
        );
        let mut footer = ui.new_child(egui::UiBuilder::new().id_salt("run").max_rect(area));
        egui::ScrollArea::vertical()
            .id_salt("column")
            .animated(false)
            .max_height(ui.available_height() - area.height() - 5.)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let page = &mut self.validation;
                let asking = self.batch.as_ref().is_some_and(|b| b.asks(&page.number));
                ui.heading("Choose a plan");
                look::dense(ui);
                egui::ScrollArea::vertical()
                    .id_salt("plans")
                    .min_scrolled_height(0.)
                    .max_height(
                        (if asking {
                            if ui.ctx().content_rect().height() < 600. {
                                2.
                            } else {
                                4.
                            }
                        } else {
                            (ui.available_height() / 120.).floor().clamp(4., 6.)
                        }) * (ui.spacing().interact_size.y + ui.spacing().item_spacing.y),
                    )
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
                                let had_table = page.table.is_some();
                                page.choose(&project, &self.runs, i);
                                if had_table {
                                    page.notice =
                                        Some("Comparison cleared because the plan changed.");
                                }
                            }
                        }
                    });
                ui.separator();
                ui.heading("Results");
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
                } else {
                    ui.horizontal(|ui| {
                        ui.add_sized([130., 16.], egui::Label::new("No results for this plan"))
                    });
                }
                // Leave room for the result so it cannot move the permission buttons under a click.
                egui::ScrollArea::vertical()
                    .id_salt("files")
                    .animated(false)
                    .auto_shrink([false, !asking])
                    .min_scrolled_height(0.)
                    .max_height(if asking {
                        1.5 * result_stride(ui)
                    } else {
                        6. * result_stride(ui)
                    })
                    .show_viewport(ui, |ui, viewport| {
                        if std::mem::take(&mut page.show_first) {
                            ui.scroll_to_cursor(Some(egui::Align::TOP));
                        }
                        ui.add_enabled_ui(page.work.is_none(), |ui| page.pick(ui, viewport));
                        let plan = &project.plans[page.plan.unwrap()];
                        if page.entries.len() == 1 {
                            ui.label("One more result needed");
                        }
                        for reason in &plan.results_not_read {
                            ui.label(reason);
                        }
                        let mut failure = self.make.failed.get(&plan.number).map(String::as_str);
                        let mut cancelled = Vec::new();
                        for run in project
                            .hec_ras_runs
                            .iter()
                            .filter(|r| r.plan == plan.number)
                        {
                            if let Some(why) = run.why() {
                                if failure == Some(why) {
                                    failure = None;
                                }
                                if run.status() == Status::Cancelled {
                                    cancelled.push((
                                        results_panel::hec_ras_run_name(run),
                                        run.started_ms,
                                        None,
                                    ));
                                    continue;
                                }
                                ui.label(format!(
                                    "{} · {} · {why}",
                                    results_panel::hec_ras_run_name(run),
                                    date_text(run.started_ms, false)
                                ));
                            }
                        }
                        if let Some(why) = failure {
                            ui.label(why);
                        }
                        for r in self
                            .runs
                            .iter()
                            .filter(|r| r.plan == plan.number && r.status != Status::Written)
                        {
                            if r.status == Status::Cancelled {
                                cancelled.push((
                                    run_label(r),
                                    r.started_unix.saturating_mul(1000),
                                    r.message.as_deref(),
                                ));
                                continue;
                            }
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
                        if !cancelled.is_empty() {
                            ui.collapsing(format!("Cancelled runs ({})", cancelled.len()), |ui| {
                                for (name, date, reason) in cancelled {
                                    ui.label(format!("{name} · {}", date_text(date, false)));
                                    if let Some(why) = reason.filter(|s| *s != "Cancelled") {
                                        ui.label(why);
                                    }
                                }
                            });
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
                self.missing(ui, &mut footer);
            });
    }
    fn comparison_area(&mut self, ui: &mut Ui, width: f32) {
        let page = &mut self.validation;
        if let Some(c) = page.table.clone()
            && let Some(i) = page.row
            && !(page.diff.expanded && page.compact && page.can_map())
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
        self.report_wishes(ui.ctx());
    }
}

#[cfg(test)]
mod repairs;

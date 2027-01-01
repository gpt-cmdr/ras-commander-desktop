//! Saves a comparison as a page and its numbers. Both hold what was on the page at the click.
use super::*;
use crate::{about, layer_properties::open_in_folder, map::Streets};
use ras_gui_core::validate::report::{self, About};

/// A report that was asked for. The file dialog is open, or it is being written.
pub(super) struct Order {
    comparison: Arc<v::Comparison>,
    inputs: Inputs,
    about: About,
    edited: bool,
    /// Whether a run is older than the plan, and what the page said at the click.
    runs_old: bool,
    old: bool,
    row: Option<usize>,
    streets: Option<Streets>,
    folder: PathBuf,
    name: String,
}

pub(super) struct Saved {
    html: PathBuf,
    comparison: Arc<v::Comparison>,
    /// Whether the files have changed, and the results among them. `None` if that isn't known.
    check: Option<(bool, bool)>,
}

/// What is asked of the program around the page.
enum Wish {
    Save,
    Show(PathBuf),
}

#[derive(Default)]
pub(crate) struct Saving {
    folders: bool,
    wish: Option<Wish>,
    pub(super) order: Option<Order>,
    job: Option<Job<Result<Option<Saved>, String>>>,
    result: Option<Result<PathBuf, String>>,
    stop: Arc<AtomicBool>,
    percent: Arc<AtomicUsize>,
}

impl Saving {
    /// The folder and the name that the file dialog begins with.
    pub(crate) fn name(&self) -> Option<(PathBuf, String)> {
        let order = self.order.as_ref()?;
        Some((order.folder.clone(), order.name.clone()))
    }

    pub(crate) fn progress(&self) -> Option<String> {
        self.job.as_ref()?;
        // First the files are checked, then the map is drawn.
        let percent = self.percent.load(Ordering::Relaxed) / 2;
        Some(format!("Saving report  {percent}%"))
    }

    pub(crate) fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Nothing half written stays behind when the program ends.
    pub(crate) fn end(&mut self, end: Instant) {
        self.stop();
        if let Some(Job::Working(answer)) = self.job.take() {
            let _ = answer.recv_timeout(end.saturating_duration_since(Instant::now()));
        }
    }
}

impl Order {
    pub(super) fn save(
        mut self,
        path: PathBuf,
        stop: &AtomicBool,
        percent: &AtomicUsize,
    ) -> Result<Option<Saved>, String> {
        // The dialog asked before it gave the name of a page that is there, but not about this one.
        let html = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("html"));
        let (path, asked) = match html {
            true => (path, true),
            false => {
                let mut name = path.into_os_string();
                name.push(".html");
                (name.into(), false)
            }
        };
        report::place(&path, asked)?;
        let c = self.comparison;
        let check = check_files(&c, &self.inputs, Some((stop, percent)));
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let old = match &check {
            Ok((stale, _)) => *stale || self.runs_old,
            Err(_) => self.old,
        };
        let status = &mut self.about.status;
        if old {
            status.push(OLD.into());
        }
        if self.edited {
            status.push(EDITED.into());
        }
        if let Err(e) = &check {
            status.push(e.reason.clone());
        }
        self.about.out_of_date = (old || check.is_ok()).then_some(old);
        if let Some(version) = about::package() {
            self.about.version = version;
        }
        let say = |p: f64| percent.store(100 + (100. * p) as usize, Ordering::Relaxed);
        let map = difference::drawn(&c, self.row, self.streets.as_ref(), stop, &say);
        let map = match &map {
            Ok(None) => return Ok(None),
            Ok(Some(map)) => Ok(map),
            Err(why) => Err(why.as_str()),
        };
        let report = report::make(&c, &self.about, map, [about::MARK, about::CLB]);
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        report::save(&report, &path, asked)?;
        Ok(Some(Saved {
            html: path,
            comparison: c,
            check: check.ok(),
        }))
    }
}

impl Page {
    pub(super) fn save_button(&mut self, ui: &mut Ui) {
        let why = if self.work.is_some() && !self.checking {
            Some("Comparison in progress.")
        } else if self.failed {
            Some("The comparison failed. Compare again.")
        } else if self.saving.job.is_some() {
            Some("A report is being saved.")
        } else {
            None
        };
        let button = egui::Button::new("Save report…");
        let button = ui.add_enabled(why.is_none(), button);
        if button
            .on_disabled_hover_text(why.unwrap_or_default())
            .clicked()
        {
            self.saving.wish = Some(Wish::Save);
        }
        ui.checkbox(&mut self.saving.folders, "Include folder names");
    }

    /// What became of the last report.
    pub(super) fn saved_line(&mut self, ui: &mut Ui) {
        match &self.saving.result {
            None => (),
            Some(Err(why)) => {
                look::says(ui, Tone::Warn, why);
            }
            Some(Ok(html)) => {
                let name = html.file_stem().unwrap_or_default().to_string_lossy();
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("Saved {name}.html and {name}.json"));
                    if ui.button("Open").clicked() {
                        let page = egui::OpenUrl::new_tab(html.display());
                        ui.ctx().open_url(page);
                    }
                    if ui.button("Show in Explorer").clicked() {
                        self.saving.wish = Some(Wish::Show(html.clone()));
                    }
                });
            }
        }
    }

    fn asked(&self, project: &Project, streets: Option<Streets>) -> Option<Order> {
        let file = &project.path;
        let now = std::time::SystemTime::now();
        let time = chrono::DateTime::<chrono::Local>::from(now).format("%Y-%m-%d %H%M");
        Some(Order {
            comparison: self.table.clone()?,
            inputs: self.compared_inputs.clone(),
            about: About {
                project: self.project.clone(),
                file: file.clone(),
                plan: self.number.clone(),
                title: self.title.clone(),
                saved: ras_gui_core::solvers::local_date(now),
                version: env!("CARGO_PKG_VERSION").into(),
                names: self.names(),
                folders: self.saving.folders,
                ..About::default()
            },
            edited: self.edited_since_read,
            runs_old: self.runs_old,
            old: self.old,
            row: self.diff.index.or(self.row),
            streets,
            folder: file.parent()?.to_owned(),
            name: format!(
                "{} {} comparison {time}.html",
                file.file_stem()?.to_string_lossy(),
                self.number
            ),
        })
    }

    /// Takes the answer of the file dialog.
    pub(crate) fn save(&mut self, path: Option<PathBuf>, ctx: &egui::Context) {
        let Some((order, path)) = self.saving.order.take().zip(path) else {
            return;
        };
        let (stop, percent) = (Arc::<AtomicBool>::default(), Arc::<AtomicUsize>::default());
        self.saving.stop = stop.clone();
        self.saving.percent = percent.clone();
        self.saving.result = None;
        self.saving.job = Some(Job::start(ctx, move || order.save(path, &stop, &percent)));
    }

    pub(super) fn poll_saving(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.saving.job else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(80));
        job.poll_doing("Saving the report");
        let Some(Job::Ready(answer)) = self.saving.job.take_if(|j| j.ready().is_some()) else {
            return;
        };
        self.saving.result = match answer {
            Ok(None) => None,
            Err(why) => Some(Err(why)),
            Ok(Some(saved)) => {
                // The page says what the check found, if it still shows this comparison.
                if let Some((stale, different)) = saved.check
                    && self
                        .table
                        .as_ref()
                        .is_some_and(|c| Arc::ptr_eq(c, &saved.comparison))
                {
                    self.checked(stale, different, true);
                }
                Some(Ok(saved.html))
            }
        };
    }
}

impl App {
    /// The page itself can't open a file dialog or a folder.
    pub(super) fn report_wishes(&mut self, ctx: &egui::Context) {
        match self.validation.saving.wish.take() {
            None => (),
            Some(Wish::Show(file)) => {
                self.folder_job = Some(Job::start(ctx, move || open_in_folder(&file)));
            }
            Some(Wish::Save) => {
                if self.pick.is_some() {
                    return;
                }
                let project = self.project.as_ref().unwrap();
                let order = self.validation.asked(project, self.map.streets_elsewhere());
                self.validation.saving.order = order;
                self.start_pick(Pick::Report, ctx);
            }
        }
    }
}

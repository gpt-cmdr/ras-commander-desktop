//! A layer's folder in the file window, and the small window that says what this program knows
//! about a layer. Reading a file's size and date, and starting the file window, both run away
//! from the window's own thread.

use super::*;
use crate::map::Place;
use crate::tree::{self, Row};
use rustgis_engine::geom::Extent;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

/// The order that would be given to the file window for `path`, without giving it. On Windows
/// Explorer shows the file in its folder, selected; elsewhere the folder itself is opened.
pub fn folder_command(path: &Path) -> Command {
    let mut command = folder_command_inner(path);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

#[cfg(windows)]
fn folder_command_inner(path: &Path) -> Command {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new("explorer");
    // Explorer wants /select, then the file in quotes as one word. The usual quoting would
    // escape those quotes, so the word is given as it is to be passed on.
    command.raw_arg(format!("/select,\"{}\"", path.to_string_lossy()));
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(not(windows))]
fn folder_command_inner(path: &Path) -> Command {
    let mut command = Command::new("xdg-open");
    if let Some(folder) = path.parent() {
        command.arg(folder);
    }
    command
}

/// Shows `path` in its folder. It is not waited for.
pub fn open_in_folder(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err(format!("{} is missing", tree::file_name(path)));
    }
    folder_command(path).spawn().map(|_| ()).map_err(|e| {
        format!(
            "Could not open the folder of {}: {e}",
            tree::file_name(path)
        )
    })
}

/// Why a row's folder cannot be opened, in words for the menu. What the row holds already says
/// whether its file is there, so nothing is read here.
pub fn folder_reason(row: &Row) -> Option<String> {
    match &row.path {
        None => Some("This layer has no file of its own.".into()),
        Some(path) if !row.there => Some(format!("{} is missing", tree::file_name(path))),
        Some(_) => None,
    }
}

/// The size and date of a file, read away from the window's thread. `None` when it is not there.
type FileInfo = Result<Option<(u64, Option<String>)>, String>;

fn file_info(path: &Path) -> FileInfo {
    match std::fs::metadata(path) {
        Ok(about) if about.is_file() => {
            let changed = about.modified().ok().map(date_text);
            Ok(Some((about.len(), changed)))
        }
        Ok(_) => Err("It is a folder, not a file.".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("The file could not be looked at: {e}")),
    }
}

pub(crate) fn size_text(bytes: u64) -> String {
    match bytes {
        1 => "1 byte".into(),
        0..1024 => format!("{bytes} bytes"),
        _ => {
            let (value, unit) = if bytes >= 1_073_741_824 {
                (bytes as f64 / 1_073_741_824.0, "GB")
            } else if bytes >= 1_048_576 {
                (bytes as f64 / 1_048_576.0, "MB")
            } else {
                (bytes as f64 / 1024.0, "KB")
            };
            format!("{value:.1} {unit}")
        }
    }
}

/// A moment as a date and time in UTC, the only zone this program can name without asking
/// Windows for more.
pub(crate) fn date_text(time: SystemTime) -> String {
    let secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let s = engine::stamp(secs);
    let (year, month, day) = (&s[..4], &s[4..6], &s[6..8]);
    format!("{year}-{month}-{day} {}:{} UTC", &s[9..11], &s[11..13])
}

/// The coordinate system in plain words if it is known. A projection text holds its name first.
fn plain_system(place: &Place) -> String {
    if !place.placed {
        return "Not known".into();
    }
    let text = place.crs.trim();
    for head in ["PROJCS[\"", "GEOGCS[\""] {
        if let Some(rest) = text.strip_prefix(head)
            && let Some(name) = rest.split('"').next().filter(|n| !n.is_empty())
        {
            return name.into();
        }
    }
    text.into()
}

fn extent_text(extent: Extent, unit: &str) -> String {
    if extent.is_empty() {
        return "Not read yet".into();
    }
    let unit = if unit.is_empty() { "model units" } else { unit };
    let number = |v: f64| {
        if v == v.trunc() {
            format!("{v:.0}")
        } else {
            format!("{v:.2}")
        }
    };
    format!(
        "West {} to east {}, south {} to north {} ({unit})",
        number(extent.min_x),
        number(extent.max_x),
        number(extent.min_y),
        number(extent.max_y)
    )
}

fn kind_of(row: &Row) -> String {
    if row.kind.is_empty() {
        "Layer".into()
    } else {
        row.kind.into()
    }
}

/// What the Properties window shows of one layer, taken when it is opened. The file's size and
/// date are read by `info`, away from the window's thread; all else was already known.
pub struct Properties {
    name: String,
    kind: String,
    file: Option<PathBuf>,
    system: String,
    extent: String,
    notes: Vec<String>,
    problem: Option<String>,
    info: Option<Job<FileInfo>>,
}

impl Properties {
    /// Whether the file's size and date have been read.
    #[cfg(test)]
    pub fn ready(&self) -> bool {
        self.info.as_ref().is_none_or(|job| job.ready().is_some())
    }

    fn show(&self, ui: &mut Ui) {
        ui.strong(&self.name);
        let info = self.info.as_ref().and_then(Job::ready);
        egui::Grid::new("layer-properties")
            .num_columns(2)
            .striped(true)
            .show(ui, |ui| {
                let mut row = |key: &str, value: &str| {
                    ui.strong(key);
                    ui.label(value);
                    ui.end_row();
                };
                row("Kind", &self.kind);
                match (&self.file, info) {
                    (None, _) => row("File", "No file of its own."),
                    (Some(_), None) => row("File is there", "Reading…"),
                    (Some(_), Some(Err(e))) => row("File", e),
                    (Some(_), Some(Ok(None))) => row("File is there", "No"),
                    (Some(_), Some(Ok(Some((size, changed))))) => {
                        row("File is there", "Yes");
                        row("Size", &size_text(*size));
                        if let Some(changed) = changed {
                            row("Changed", changed);
                        }
                    }
                }
                row("Coordinate system", &self.system);
                row("Extent", &self.extent);
            });
        if let Some(file) = &self.file {
            ui.strong("File");
            ui.add(
                egui::Label::new(RichText::new(file.display().to_string()).monospace())
                    .selectable(true)
                    .wrap(),
            );
        }
        if let Some(problem) = &self.problem {
            ui.colored_label(warn(ui), problem);
        }
        for note in &self.notes {
            ui.label(note);
        }
    }
}

impl App {
    /// Starts the file window for a layer's file, away from the window's thread. Its answer is
    /// taken in [`App::poll`].
    pub(super) fn open_layer_folder(&mut self, i: usize, ctx: &egui::Context) {
        let Some(path) = self.map.rows[i].path.clone() else {
            return;
        };
        self.folder_job = Some(Job::start(ctx, move || open_in_folder(&path)));
    }

    /// Opens the Properties window for a layer, and starts reading its file's size and date.
    pub(super) fn open_properties(&mut self, i: usize, ctx: &egui::Context) {
        let row = self.map.rows[i].clone();
        let extent = self.map.extent_of(i);
        let place = self.map.place().clone();
        let info = row
            .path
            .clone()
            .map(|path| Job::start(ctx, move || file_info(&path)));
        self.properties = Some(Properties {
            name: row.name.clone(),
            kind: kind_of(&row),
            file: row.path.clone(),
            system: plain_system(&place),
            extent: extent_text(extent, &place.unit),
            notes: row.notes.clone(),
            problem: row.problem.clone(),
            info,
        });
    }

    /// The Properties window. Escape and its close button close it.
    pub(super) fn properties_window(&mut self, ctx: &egui::Context) {
        if self.properties.is_none() {
            return;
        }
        if let Some(properties) = &mut self.properties
            && let Some(job) = &mut properties.info
        {
            job.poll_doing("Looking at the file");
        }
        let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut open = true;
        if let Some(properties) = &self.properties {
            egui::Window::new("Properties")
                .open(&mut open)
                .default_width(520.0)
                .show(ctx, |ui| properties.show(ui));
        }
        if !open || escape {
            self.properties = None;
        }
    }
}

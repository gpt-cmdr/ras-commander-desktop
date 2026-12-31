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
pub fn folder_command(path: &Path) -> Result<Command, String> {
    let mut command = folder_command_inner(path)?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(command)
}

fn ordinary_path(text: &str) -> Result<String, String> {
    let mut path = text.replace('/', r"\");
    let refused = "Explorer needs a drive letter or a network share for this path.";
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        path = match rest.split_once('\\') {
            Some((prefix, tail)) if prefix.eq_ignore_ascii_case("UNC") => format!(r"\\{tail}"),
            _ if matches!(rest.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic()) => {
                rest.to_owned()
            }
            _ => return Err(refused.into()),
        };
    }
    // `\\.\` and `\\?\` lead to devices, and neither `..` nor `C:` is a computer.
    let server = path.strip_prefix(r"\\").and_then(|p| p.split('\\').next());
    if server.is_some_and(|s| matches!(s, "" | "." | ".." | "?") || s.contains(':')) {
        return Err(refused.into());
    }
    Ok(path)
}

pub(super) fn computer(path: &Path) -> Option<String> {
    let path = ordinary_path(&path.to_string_lossy()).ok()?;
    let name = path.strip_prefix(r"\\")?.split('\\').next()?;
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(windows)]
fn folder_command_inner(path: &Path) -> Result<Command, String> {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let windows = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("Could not find the Windows folder.")?;
    let mut command = Command::new(windows.join("explorer.exe"));
    command.creation_flags(CREATE_NO_WINDOW);
    select_file(&mut command, path)?;
    Ok(command)
}

#[cfg(windows)]
fn select_file(command: &mut Command, path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;
    let invalid = "Explorer cannot select this file name.";
    let checked = |p: &Path| -> Result<String, String> {
        let text = p
            .to_str()
            .filter(|s| !s.is_empty() && !s.contains('"') && !s.chars().any(char::is_control))
            .ok_or(invalid)?;
        let file = ordinary_path(text)?;
        if file
            .split('\\')
            .any(|part| !matches!(part, "." | "..") && part.ends_with(['.', ' ']))
        {
            return Err("Explorer cannot select a name ending in a dot or space.".to_owned());
        }
        Ok(file)
    };
    let path = std::path::absolute(checked(path)?).map_err(|e| e.to_string())?;
    let file = checked(&path)?;
    // Explorer takes the quotes literally. Command::arg would escape them.
    command.raw_arg(format!("/select,\"{file}\""));
    Ok(())
}

#[cfg(not(windows))]
fn folder_command_inner(path: &Path) -> Result<Command, String> {
    let mut command = Command::new("xdg-open");
    command.arg(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    );
    Ok(command)
}

#[cfg(all(test, windows))]
#[test]
fn windows_receives_the_literal_selection() {
    use std::os::windows::process::CommandExt as _;
    // Read the actual Windows command line in a child, with the selection inside a comment.
    let windows = PathBuf::from(std::env::var_os("WINDIR").unwrap());
    for file in [
        r"C:\Terrain files\ground.hdf",
        r"C:\My Models, 100% & Co\Terrain & Übung.hdf",
        r"\\server\share\My Model\file.hdf",
    ] {
        let mut probe =
            Command::new(windows.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
        probe.raw_arg("-NoProfile -NonInteractive -Command [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); [Environment]::CommandLine; #");
        select_file(&mut probe, Path::new(file)).unwrap();
        let output = probe.output().unwrap();
        let line = String::from_utf8(output.stdout).unwrap();
        assert!(
            output.status.success() && line.trim_end().ends_with(&format!(" /select,\"{file}\"")),
            "{line}"
        );
    }
}

/// Shows `path` in its folder. It is not waited for.
pub fn open_in_folder(path: &Path) -> Result<(), String> {
    let mut command = folder_command(path)?;
    if !path.is_file() {
        return Err(format!("{} is missing", tree::file_name(path)));
    }
    command.spawn().map(|_| ()).map_err(|e| {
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
pub(super) fn plain_system(text: &str) -> &str {
    let text = text.trim();
    if let Some((head, rest)) = text.split_once(['[', '('])
        && matches!(
            head.trim().to_ascii_uppercase().as_str(),
            "PROJCS"
                | "GEOGCS"
                | "PROJCRS"
                | "GEOGCRS"
                | "GEODCRS"
                | "COMPOUNDCRS"
                | "COMPD_CS"
                | "LOCAL_CS"
                | "ENGCRS"
        )
        && let Some((name, _)) = rest
            .trim_start()
            .strip_prefix('"')
            .and_then(|s| s.split_once('"'))
        && !name.is_empty()
    {
        return name;
    }
    text
}

fn coordinate_unit<'a>(own: Option<&str>, place: &'a Place) -> &'a str {
    use rustgis_engine::data::raster::Crs;
    let Some(text) = own.or(place.placed.then_some(place.crs.as_str())) else {
        return &place.unit;
    };
    let Ok(crs) = Crs::parse(text) else {
        return "";
    };
    if crs.is_geographic() {
        let degrees = crs.degrees_per_unit();
        return if (degrees - 1.).abs() < 1e-9 {
            "degrees"
        } else if (degrees - 0.9).abs() < 1e-9 {
            "grads"
        } else {
            ""
        };
    }
    let metres = crs.metres_per_unit();
    if (metres - 1.).abs() < 1e-9 {
        "m"
    } else if (metres - 0.3048).abs() < 1e-6 {
        "ft"
    } else {
        ""
    }
}

#[cfg(test)]
#[test]
fn modern_coordinate_system_names() {
    for head in ["PROJCRS", "GEOGCRS", "COMPOUNDCRS", "COMPD_CS"] {
        let text = format!("{head} [ \"Survey\", OTHER[1]]");
        assert_eq!(plain_system(&text), "Survey");
    }
}

fn extent_text(extent: Extent, unit: &str) -> String {
    let unit = if unit.is_empty() {
        "unit unknown"
    } else {
        unit
    };
    let number = |v: f64| {
        if matches!(unit, "degrees" | "grads") {
            return format!("{v:.5}");
        }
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

#[cfg(test)]
#[test]
fn only_a_computer_has_a_network_name() {
    let name = |path: &str| computer(Path::new(path));
    assert_eq!(name(r"\\server\share\a.hdf").as_deref(), Some("server"));
    for path in [
        r"\\.\C:\ground.tif",
        r"\\?\UNC\.\C:\ground.tif",
        r"\\?\UNC\?\C:\ground.tif",
        r"\\?\UNC\..\server\share\a.hdf",
        r"\\?\UNC\\share\a.hdf",
        r"\\?\UNC\C:\ground.tif",
        r"\\C:\ground.tif",
    ] {
        assert_eq!(name(path), None, "{path}");
        assert!(ordinary_path(path).is_err(), "{path}");
    }
}

#[cfg(test)]
#[test]
fn degrees_keep_five_decimals() {
    assert_eq!(
        coordinate_unit(Some("EPSG:4326"), &Place::default()),
        "degrees"
    );
    assert_eq!(
        coordinate_unit(Some("EPSG:4807"), &Place::default()),
        "grads"
    );
    let extent = Extent {
        min_x: -85.39123,
        max_x: -85.39001,
        min_y: 40.19,
        max_y: 40.19012,
    };
    assert_eq!(
        extent_text(extent, "degrees"),
        "West -85.39123 to east -85.39001, south 40.19000 to north 40.19012 (degrees)"
    );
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
    extent: Option<String>,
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
        ui.add(egui::Label::new(RichText::new(&self.name).strong()).wrap());
        let info = self.info.as_ref().and_then(Job::ready);
        let width = (ui.available_width() - 155.).max(120.);
        egui::Grid::new("layer-properties")
            .max_col_width(width)
            .num_columns(2)
            .striped(true)
            .show(ui, |ui| {
                let mut row = |key: &str, value: &str| {
                    ui.strong(key);
                    ui.add(egui::Label::new(value).wrap());
                    ui.end_row();
                };
                row("Kind", &self.kind);
                match (&self.file, info) {
                    (None, _) => row("File", tree::NO_FILE),
                    (Some(_), None) => row("File is there", "Reading…"),
                    (Some(_), Some(Err(e))) => row("File is there", e),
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
                if let Some(extent) = &self.extent {
                    row("Extent", extent);
                }
            });
        if let Some(file) = &self.file {
            ui.strong("File");
            ui.add(
                egui::Label::new(RichText::new(file.display().to_string()).monospace())
                    .selectable(true)
                    .wrap(),
            );
        }
        if let Some(problem) = &self.problem
            && !(matches!(info, Some(Ok(Some(_)))) && problem.ends_with(" is missing"))
        {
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
        let row = &self.map.rows[i];
        let place = self.map.place();
        let own = row.crs.as_deref().filter(|s| !s.trim().is_empty());
        let system = match own {
            Some(text) => plain_system(text).to_owned(),
            None if row.what.is_some() && row.problem.is_none() => {
                "Known once the layer is switched on".into()
            }
            None if place.placed => format!("{} (of the project)", plain_system(&place.crs)),
            None => "Not known".into(),
        };
        let info = row
            .path
            .clone()
            .map(|path| Job::start(ctx, move || file_info(&path)));
        ctx.move_to_top(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::unique("Properties"),
        ));
        self.properties = Some(Properties {
            name: row.name.clone(),
            kind: kind_of(row),
            file: row.path.clone(),
            system,
            extent: (!row.native.is_empty())
                .then(|| extent_text(row.native, coordinate_unit(own, place))),
            notes: row.notes.clone(),
            // The row for the file says this already.
            problem: row.problem.clone().filter(|p| p != tree::NO_FILE),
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
        let mut open = true;
        if let Some(properties) = &self.properties {
            egui::Window::new("Properties")
                .id(egui::Id::unique("Properties"))
                .constrain_to(crate::frame::under_bar(ctx))
                .default_height(310.)
                .open(&mut open)
                .default_width(520.0)
                .vscroll(true)
                .show(ctx, |ui| properties.show(ui));
        }
        if !open {
            self.properties = None;
        }
    }
}

//! The few things remembered between launches.

use ras_gui_core::engine::{Solver, Version};
use serde::{Deserialize, Serialize};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

type Fields = serde_json::Map<String, serde_json::Value>;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The engine the user chose; otherwise it is searched for.
    pub engine: Option<PathBuf>,
    /// Folder of the oneMKL runtime, when `PATH` does not have it.
    pub mkl_dir: Option<PathBuf>,
    /// The CUDA plugin of the GPU solvers, when it is not beside the engine.
    pub gpu_plugin: Option<PathBuf>,
    /// The Python with RAS Commander the user chose; otherwise it is searched for.
    pub python: Option<PathBuf>,
    pub last_project: Option<PathBuf>,
    /// Whether the window has dark colours.
    pub dark: bool,
    /// What is open below the map, by its name in the window.
    pub drawer: Option<String>,
    /// How high that is, in points, once the user has chosen it.
    pub drawer_height: Option<f32>,
    /// Whether an agent may use the window.
    pub agent_access: bool,
    /// Whether the street map is wanted. `street_map` and `no_street_map` from earlier versions say
    /// nothing any more: they are from before the street map was off at every start.
    pub street_tiles: bool,
    /// The size of the window in points when it does not fill the screen, once it was changed.
    pub window: Option<[f32; 2]>,
    pub fills_screen: bool,
    #[serde(flatten)]
    pub choices: Choices,
    /// Fields from a newer version of the program, kept as they are.
    #[serde(flatten)]
    pub extra: Fields,
    /// Where these are kept; `None` keeps them in memory only.
    #[serde(skip)]
    pub file: Option<PathBuf>,
    /// Why the saved choices could not be read, in words for the window.
    #[serde(skip)]
    pub notice: Option<String>,
    /// The damaged file could not be kept, so nothing is saved this time.
    #[serde(skip)]
    pub save_blocked: bool,
    /// What this window read or saved last. Whatever differs from it was chosen here since.
    #[serde(skip)]
    pub known: Arc<Mutex<Fields>>,
}

/// What runs plans, and the panels beside the map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    /// The names are the engine's. One that only a later version knows stays until another is chosen.
    pub solver: Option<String>,
    pub solve_as: Option<String>,
    /// Whether HEC-RAS runs plans, and which one.
    pub hec_ras: bool,
    pub hec_ras_version: Option<String>,
    pub follow_hec_ras: bool,
    pub at_once: Option<usize>,
    pub threads: usize,
    pub plan_panel: bool,
    pub layer_panel: bool,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            solver: None,
            solve_as: None,
            hec_ras: false,
            hec_ras_version: None,
            follow_hec_ras: false,
            at_once: None,
            threads: 1,
            plan_panel: true,
            layer_panel: true,
        }
    }
}

impl Choices {
    pub fn solver(&self) -> Option<Solver> {
        Solver::from_flag(self.solver.as_deref()?)
    }

    pub fn solve_as(&self) -> Option<Version> {
        let mut all = Version::ALL.into_iter();
        all.find(|v| self.solve_as.as_deref() == Some(v.flag()))
    }
}

/// How long a start waits for a window that saves.
const TURN: Duration = Duration::from_secs(2);
/// How long a save tries while another program has the file. A window that closes waits for longer.
const PATIENCE: Duration = Duration::from_secs(8);
const NAME: &str = "ras-commander-desktop";
/// What this program was called before. Its settings are read until there are own ones.
const FORMER_NAME: &str = "ras-commander-fast-gui";

/// Where programs keep their settings for this user.
fn base() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if let Some(p) = std::env::var_os("XDG_CONFIG_HOME") {
        Some(PathBuf::from(p))
    } else {
        std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config"))
    }
}

/// Saved settings, or the defaults when there are none or they cannot be read.
pub fn load() -> Settings {
    load_from(base())
}

pub(crate) fn load_from(base: Option<PathBuf>) -> Settings {
    let own = base.as_ref().map(|b| b.join(NAME).join("settings.json"));
    // Nobody saves while this is held. A window that waits to save gets it before one that only tries.
    let turn = own.and_then(|file| {
        let (turn, start) = (lock_file(&file).ok()?, Instant::now());
        let free = || turn.try_lock().is_ok();
        let pause = || std::thread::sleep(Duration::from_millis(20));
        let mut mine = free();
        while !mine {
            if start.elapsed() > TURN {
                return None;
            }
            pause();
            // That window lets go for a moment between two choices, so this looks twice.
            mine = free() && turn.unlock().is_ok() && {
                pause();
                free()
            };
        }
        Some(turn)
    });
    let mut settings = read_from(base);
    if turn.is_none() {
        // Somebody may just have turned them off. `known` has the same, so nothing is written over.
        (settings.agent_access, settings.street_tiles) = (false, false);
    }
    let known = settings.fields().unwrap_or_default();
    Settings {
        known: Arc::new(Mutex::new(known)),
        ..settings
    }
}

/// Held by one window at a time, from reading to writing. Windows lets go of it by itself when a
/// window ends.
fn lock_file(settings: &Path) -> std::io::Result<std::fs::File> {
    let mut file = std::fs::File::options();
    let file = file.write(true).create(true).truncate(false);
    file.open(settings.with_extension("lock"))
}

fn read_from(base: Option<PathBuf>) -> Settings {
    let of = |name| base.as_ref().map(|b| b.join(name).join("settings.json"));
    let file = of(NAME);
    let Some(own_file) = file.clone() else {
        return Settings {
            file,
            ..Settings::default()
        };
    };
    let former = of(FORMER_NAME);
    // Own settings win, even damaged ones. The earlier program's file is only a fallback.
    let (source, is_former) = if own_file.exists() {
        (own_file.clone(), false)
    } else if let Some(former_file) = former.filter(|p| p.exists()) {
        (former_file, true)
    } else {
        return Settings {
            file,
            ..Settings::default()
        };
    };
    // A file that cannot be read for a moment is not damaged: try again for a second.
    let bytes = again(Duration::from_secs(1), || std::fs::read(&source));
    let Ok(bytes) = bytes else {
        return unreadable(file, &source, is_former);
    };
    match serde_json::from_slice::<Settings>(&bytes) {
        Ok(mut saved) => {
            saved.file = file;
            saved.notice = None;
            saved.save_blocked = false;
            saved
        }
        Err(_) => damaged(file, &source, is_former, &bytes),
    }
}

fn again<T>(patience: Duration, act: impl Fn() -> std::io::Result<T>) -> std::io::Result<T> {
    let start = Instant::now();
    loop {
        match act() {
            Err(_) if start.elapsed() < patience => {
                std::thread::sleep(Duration::from_millis(50));
            }
            done => return done,
        }
    }
}

/// The defaults when the file could not be read at all. Nothing is kept and nothing is
/// written over it.
fn unreadable(file: Option<PathBuf>, source: &Path, is_former: bool) -> Settings {
    if is_former {
        return Settings {
            file,
            notice: Some(format!(
                "The choices saved at {} could not be read, so the usual choices are being \
                 used. That file was left as it is.",
                source.display()
            )),
            ..Settings::default()
        };
    }
    Settings {
        file,
        notice: Some(format!(
            "The choices saved at {} could not be read, so the usual choices are being \
             used. Your choices will not be saved this time, so that file is not written \
             over.",
            source.display()
        )),
        save_blocked: true,
        ..Settings::default()
    }
}

/// The defaults after a file that was read and could not be understood. Its bytes are kept
/// beside it first, so that no later save can write over the only copy — once: damage that
/// is already kept is not kept or said again. The earlier program's file is left as it is.
fn damaged(file: Option<PathBuf>, source: &Path, is_former: bool, bytes: &[u8]) -> Settings {
    if is_former {
        return Settings {
            file,
            notice: Some(format!(
                "The choices saved at {} could not be read, so the usual choices are being \
                 used. That file was left as it is.",
                source.display()
            )),
            ..Settings::default()
        };
    }
    match keep_damaged(source, bytes) {
        Kept::New(kept) => Settings {
            file,
            notice: Some(format!(
                "The choices saved at {} could not be read, so the usual choices are being \
                 used. The file was kept as {}.",
                source.display(),
                kept.display()
            )),
            ..Settings::default()
        },
        Kept::Already => Settings {
            file,
            ..Settings::default()
        },
        Kept::Failed => Settings {
            file,
            notice: Some(format!(
                "The choices saved at {} could not be read, so the usual choices are being \
                 used. The file could not be kept, so your choices will not be saved this \
                 time.",
                source.display()
            )),
            save_blocked: true,
            ..Settings::default()
        },
    }
}

enum Kept {
    New(PathBuf),
    Already,
    Failed,
}

fn damaged_name(dir: &Path, n: usize) -> PathBuf {
    if n == 1 {
        dir.join("settings damaged.json")
    } else {
        dir.join(format!("settings damaged {n}.json"))
    }
}

/// Keeps the damaged bytes beside the settings file, under the first free kept name.
fn keep_damaged(source: &Path, bytes: &[u8]) -> Kept {
    let Some(dir) = source.parent() else {
        return Kept::Failed;
    };
    // Already kept once, under the newest kept name: no other copy, and no word again.
    let mut n = 1;
    let mut newest = None;
    while damaged_name(dir, n).exists() {
        newest = Some(damaged_name(dir, n));
        n += 1;
    }
    if let Some(newest) = newest
        && std::fs::read(&newest).is_ok_and(|kept| kept == bytes)
    {
        return Kept::Already;
    }
    let kept = damaged_name(dir, n);
    let mut file = match std::fs::File::create_new(&kept) {
        Ok(f) => f,
        // Another window that starts at this moment was quicker, and keeps the same bytes.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Kept::Already,
        Err(_) => return Kept::Failed,
    };
    if file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .is_err()
    {
        drop(file);
        let _ = std::fs::remove_file(&kept);
        return Kept::Failed;
    }
    Kept::New(kept)
}

impl Settings {
    fn fields(&self) -> Result<Fields, String> {
        match serde_json::to_value(self) {
            Ok(serde_json::Value::Object(fields)) => Ok(fields),
            Ok(_) => unreachable!("settings have fields"),
            Err(e) => Err(format!("settings were not saved: {e}")),
        }
    }

    /// Puts what was chosen in this window into the file as it is now, where another window can have
    /// saved its own choices meanwhile.
    pub fn save(&self) -> Result<(), String> {
        if self.save_blocked {
            return Err(
                "Your choices will not be saved this time, because the saved choices could \
                 not be read and were not written over."
                    .into(),
            );
        }
        let Some(path) = &self.file else {
            return Ok(());
        };
        let failed = |e: std::io::Error| format!("settings were not saved: {e}");
        let own = self.fields()?;
        let dir = path.parent().unwrap_or(Path::new("."));
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(failed)?;
        }
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let turn = lock_file(path).map_err(failed)?;
        turn.lock().map_err(failed)?;
        let mut all = if path.try_exists().map_err(failed)? {
            let bytes = again(PATIENCE, || std::fs::read(path)).map_err(failed)?;
            match serde_json::from_slice::<Settings>(&bytes) {
                Ok(newest) => newest.fields()?,
                Err(_) => match keep_damaged(path, &bytes) {
                    Kept::Already => own.clone(),
                    _ => {
                        return Err(
                            "settings were not saved: the file they are in could not be read"
                                .into(),
                        );
                    }
                },
            }
        } else {
            own.clone()
        };
        let chosen = own.iter().filter(|(name, v)| known.get(*name) != Some(v));
        all.extend(chosen.map(|(name, v)| (name.clone(), v.clone())));
        let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
        // Written beside the old file first, and put in its place only when whole, so a
        // stopped write can never leave half a file, and one that starts meanwhile reads it whole.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let (mut tmp, tmp_path) = loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let candidate = dir.join(format!(".settings-{}-{n}.tmp", std::process::id()));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(f) => break (f, candidate),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(failed(e)),
            }
        };
        let written = tmp.write_all(text.as_bytes()).and_then(|()| tmp.sync_all());
        drop(tmp);
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(failed(e));
        }
        if let Err(e) = again(PATIENCE, || std::fs::rename(&tmp_path, path)) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(failed(e));
        }
        *known = own;
        Ok(())
    }
}

impl Settings {
    pub(crate) fn attempts(&self) -> PathBuf {
        if let Some(dir) = self.file.as_deref().and_then(Path::parent) {
            return dir.join("attempts");
        }
        #[cfg(test)]
        return std::env::temp_dir().join(format!("desktop-attempts-{}", std::process::id()));
        #[cfg(not(test))]
        PathBuf::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder with settings files, by the name of the program that wrote them.
    fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let base = std::env::temp_dir().join(format!("ras-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for (program, text) in files {
            std::fs::create_dir_all(base.join(program)).unwrap();
            std::fs::write(base.join(program).join("settings.json"), text).unwrap();
        }
        base
    }

    const OLD: &str = r#"{"engine":"old.exe","last_project":"a.prj","no_street_map":true}"#;

    #[test]
    fn settings_from_before_the_rename_are_taken_over_and_left_alone() {
        let base = folder("over", &[("ras-commander-fast-gui", OLD)]);
        let mut s = load_from(Some(base.clone()));
        assert_eq!(s.engine, Some("old.exe".into()));
        assert_eq!(s.last_project, Some("a.prj".into()));
        s.engine = Some("new.exe".into());
        s.save().unwrap();
        let new = base.join("ras-commander-desktop").join("settings.json");
        assert_eq!(s.file.as_deref(), Some(new.as_path()));
        assert_eq!(load_from(Some(base.clone())).engine, Some("new.exe".into()));
        // The earlier program still works beside this one.
        let old = base.join("ras-commander-fast-gui").join("settings.json");
        assert_eq!(std::fs::read_to_string(old).unwrap(), OLD);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn own_settings_win_over_earlier_ones_even_when_they_cannot_be_read() {
        for text in ["{}", "not JSON"] {
            let files = [
                ("ras-commander-fast-gui", OLD),
                ("ras-commander-desktop", text),
            ];
            let base = folder("own", &files);
            assert_eq!(load_from(Some(base.clone())).engine, None, "{text}");
            std::fs::remove_dir_all(base).unwrap();
        }
    }

    #[test]
    fn earlier_settings_that_cannot_be_read_are_left_as_they_are() {
        let cut = &OLD[..20];
        for (text, engine) in [
            ("", None),
            (cut, None),
            (r#"{"engine":"a.exe","later":1}"#, Some("a.exe")),
        ] {
            let base = folder("cut", &[("ras-commander-fast-gui", text)]);
            let s = load_from(Some(base.clone()));
            assert_eq!(s.engine, engine.map(Into::into), "{text}");
            s.save().unwrap();
            let old = base.join("ras-commander-fast-gui").join("settings.json");
            assert_eq!(std::fs::read_to_string(old).unwrap(), text);
            std::fs::remove_dir_all(base).unwrap();
        }
    }

    #[test]
    fn damaged_own_settings_are_kept_beside_them_before_anything_is_written() {
        let damaged = r#"{"engine":"a.exe","last_project":"#;
        let base = folder("damaged", &[("ras-commander-desktop", damaged)]);
        let dir = base.join("ras-commander-desktop");
        let s = load_from(Some(base.clone()));
        assert_eq!(s.engine, None);
        // Nothing has been written over the damaged file yet.
        assert_eq!(
            std::fs::read_to_string(dir.join("settings.json")).unwrap(),
            damaged
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("settings damaged.json")).unwrap(),
            damaged
        );
        // Saving afterwards is fine, and the kept copy stays.
        let mut s = s;
        s.engine = Some("new.exe".into());
        s.save().unwrap();
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(saved["engine"], "new.exe");
        assert_eq!(
            std::fs::read_to_string(dir.join("settings damaged.json")).unwrap(),
            damaged
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn an_earlier_kept_damaged_file_is_not_overwritten() {
        let damaged = "not JSON at all";
        let base = folder("numbered", &[("ras-commander-desktop", damaged)]);
        let dir = base.join("ras-commander-desktop");
        std::fs::write(dir.join("settings damaged.json"), "earlier damage").unwrap();
        let _ = load_from(Some(base.clone()));
        assert_eq!(
            std::fs::read_to_string(dir.join("settings damaged.json")).unwrap(),
            "earlier damage"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("settings damaged 2.json")).unwrap(),
            damaged
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn in_doubt_nothing_leaves_the_computer_and_the_choice_stays() {
        let on = r#"{"agent_access":true,"street_tiles":true,"dark":true}"#;
        let base = folder("doubt", &[(NAME, on)]);
        let file = base.join(NAME).join("settings.json");
        let out = || {
            let now = load_from(Some(base.clone()));
            (now.agent_access, now.street_tiles)
        };
        assert_eq!(out(), (true, true));
        let held = lock_file(&file).unwrap();
        held.lock().unwrap();
        let mut s = load_from(Some(base.clone()));
        assert_eq!(
            (s.agent_access, s.street_tiles, s.dark),
            (false, false, true)
        );
        drop(held);
        s.python = Some("p.exe".into());
        s.save().unwrap();
        assert_eq!(out(), (true, true), "nobody chose that");
        // What is chosen in that window counts.
        for on in [true, false] {
            s.street_tiles = on;
            s.save().unwrap();
            assert_eq!(out(), (true, on));
        }
        for bad in [&on[..40], r#"{"agent_access":true,"street_tiles":1}"#, "{}"] {
            std::fs::write(&file, bad).unwrap();
            assert_eq!(out(), (false, false), "{bad}");
        }
        std::fs::remove_dir_all(base).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn an_off_is_saved_although_another_program_has_the_file_for_a_while() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let on = r#"{"agent_access":true,"street_tiles":true}"#;
        let base = folder("off held", &[(NAME, on)]);
        let file = base.join(NAME).join("settings.json");
        // Once it can't be read either, and once only not be replaced.
        for share in [0, 1] {
            std::fs::write(&file, on).unwrap();
            let mut closing = load_from(Some(base.clone()));
            let mut alone = std::fs::File::options();
            let held = alone.read(true).share_mode(share).open(&file).unwrap();
            (closing.agent_access, closing.street_tiles) = (false, false);
            let saves = std::thread::spawn(move || closing.save());
            std::thread::sleep(Duration::from_millis(100));
            for _ in 0..2 {
                let start = load_from(Some(base.clone()));
                assert!(!start.agent_access && !start.street_tiles, "{share}");
            }
            drop(held);
            saves.join().unwrap().unwrap();
            let now = load_from(Some(base.clone()));
            assert!(!now.agent_access && !now.street_tiles, "{share}");
        }
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_start_gets_what_a_window_still_waits_to_save() {
        let base = folder("overtake", &[(NAME, "{}")]);
        let load = || load_from(Some(base.clone()));
        let held = lock_file(&base.join(NAME).join("settings.json")).unwrap();
        for n in 0..20 {
            held.lock().unwrap();
            let mut closing = Settings {
                street_tiles: true,
                ..Settings::default()
            };
            closing.file = Some(base.join(NAME).join("settings.json"));
            let saves = std::thread::spawn(move || {
                closing.save()?;
                closing.agent_access = n % 2 == 0;
                closing.save()
            });
            std::thread::sleep(Duration::from_millis(50));
            std::thread::scope(|s| {
                let starts = s.spawn(load);
                std::thread::sleep(Duration::from_millis(50));
                held.unlock().unwrap();
                let now = starts.join().unwrap();
                assert_eq!((now.agent_access, now.street_tiles), (n % 2 == 0, true));
            });
            saves.join().unwrap().unwrap();
        }
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn one_wrong_field_counts_as_damaged() {
        let base = folder(
            "wrongfield",
            &[("ras-commander-desktop", r#"{"engine":5}"#)],
        );
        let dir = base.join("ras-commander-desktop");
        let s = load_from(Some(base.clone()));
        assert_eq!(s.engine, None);
        assert_eq!(
            std::fs::read_to_string(dir.join("settings damaged.json")).unwrap(),
            r#"{"engine":5}"#
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_field_from_a_newer_version_is_kept_after_saving() {
        let text = r#"{"engine":"a.exe","future_thing":{"x":1}}"#;
        let base = folder("future", &[("ras-commander-desktop", text)]);
        let dir = base.join("ras-commander-desktop");
        let s = load_from(Some(base.clone()));
        assert_eq!(s.engine, Some("a.exe".into()));
        assert!(!dir.join("settings damaged.json").exists());
        s.save().unwrap();
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(saved["engine"], "a.exe");
        assert_eq!(saved["future_thing"], serde_json::json!({"x": 1}));
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn saves_at_the_same_time_leave_one_whole_file() {
        let base = folder("race", &[("ras-commander-desktop", "{}")]);
        let dir = base.join("ras-commander-desktop");
        let mut first = load_from(Some(base.clone()));
        let mut two = load_from(Some(base.clone()));
        // A long value makes an in-place write take long enough to be seen half done.
        first.last_project = Some("a".repeat(300_000).into());
        two.last_project = Some("b".repeat(300_000).into());
        let (a, b) = (first, two);
        // Two windows at once, each with its own settings, and no save may fail.
        let (ta, tb) = (a.clone(), b.clone());
        let save_all = |s: Settings| {
            std::thread::spawn(move || {
                for _ in 0..15 {
                    s.save()?;
                }
                Ok::<(), String>(())
            })
        };
        let (one, two) = (save_all(ta), save_all(tb));
        let mut halves = 0;
        while !one.is_finished() || !two.is_finished() {
            if let Ok(text) = std::fs::read_to_string(dir.join("settings.json"))
                && serde_json::from_str::<serde_json::Value>(&text).is_err()
            {
                halves += 1;
            }
        }
        one.join().unwrap().unwrap();
        two.join().unwrap().unwrap();
        assert_eq!(halves, 0, "a reader saw a half-written settings file");
        let text = std::fs::read_to_string(dir.join("settings.json")).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&text).unwrap();
        let project = saved["last_project"].as_str().unwrap();
        assert!(
            project == a.last_project.unwrap().to_string_lossy()
                || project == b.last_project.unwrap().to_string_lossy()
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    /// An older window saved everything it knew, and with it took back what another one had chosen.
    #[test]
    fn a_window_saves_only_what_was_chosen_in_it() {
        for order in [[0, 1], [1, 0]] {
            let text = r#"{"engine":"a.exe","later":1}"#;
            let base = folder("chosen", &[("ras-commander-desktop", text)]);
            let mut windows = [(); 2].map(|()| load_from(Some(base.clone())));
            windows[0].dark = true;
            windows[1].drawer = Some("Runs".into());
            windows[1].drawer_height = Some(310.625);
            for i in order {
                windows[i].save().unwrap();
            }
            // And once more, now that both have saved.
            windows[1].drawer = Some("Results".into());
            windows[1].save().unwrap();
            windows[0].python = Some("p.exe".into());
            windows[0].save().unwrap();
            let now = load_from(Some(base.clone()));
            assert!(now.dark, "{order:?}: {now:?}");
            assert_eq!(now.drawer.as_deref(), Some("Results"), "{order:?}");
            assert_eq!(now.drawer_height, Some(310.625), "{order:?}");
            assert_eq!(now.python, Some("p.exe".into()), "{order:?}");
            assert_eq!(now.engine, Some("a.exe".into()), "{order:?}");
            assert_eq!(now.extra["later"], 1, "{order:?}");
            std::fs::remove_dir_all(base).unwrap();
        }
    }

    #[test]
    fn windows_that_save_at_the_same_time_lose_nothing() {
        let base = folder("together", &[("ras-commander-desktop", "{}")]);
        let window = |choose: fn(&mut Settings, u8), kept: fn(&Settings, u8) -> bool| {
            let base = base.clone();
            std::thread::spawn(move || {
                let load = || load_from(Some(base.clone()));
                let mut own = load();
                let mut lost = 0;
                for n in 0..60 {
                    choose(&mut own, n);
                    own.save().unwrap();
                    // The other one goes on, and must not take this back.
                    lost += (0..3).filter(|_| !kept(&load(), n)).count();
                }
                lost
            })
        };
        let windows = [
            window(
                |s, n| s.engine = Some(n.to_string().into()),
                |s, n| s.engine == Some(n.to_string().into()),
            ),
            window(
                |s, n| s.drawer_height = Some(n.into()),
                |s, n| s.drawer_height == Some(n.into()),
            ),
        ];
        assert_eq!(windows.map(|w| w.join().unwrap()), [0, 0]);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn what_could_not_be_saved_is_saved_with_the_next_choice() {
        let text = r#"{"engine":"a.exe"}"#;
        let base = folder("next", &[("ras-commander-desktop", text)]);
        let file = base.join("ras-commander-desktop").join("settings.json");
        let mut s = load_from(Some(base.clone()));
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        s.dark = true;
        assert!(s.save().is_err());
        std::fs::remove_dir(&file).unwrap();
        // Another window's choice, meanwhile.
        std::fs::write(&file, r#"{"engine":"b.exe"}"#).unwrap();
        s.drawer = Some("Runs".into());
        s.save().unwrap();
        let now = load_from(Some(base.clone()));
        assert!(now.dark);
        assert_eq!(now.engine, Some("b.exe".into()));
        assert_eq!(now.drawer.as_deref(), Some("Runs"));
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_file_damaged_since_the_start_is_kept_before_it_is_written_over() {
        let text = r#"{"engine":"a.exe"}"#;
        let base = folder("since", &[("ras-commander-desktop", text)]);
        let dir = base.join("ras-commander-desktop");
        let mut s = load_from(Some(base.clone()));
        std::fs::write(dir.join("settings.json"), "junk").unwrap();
        s.dark = true;
        // It is said once, and nothing is lost by the next choice.
        assert!(s.save().unwrap_err().contains("could not be read"));
        let kept = std::fs::read_to_string(dir.join("settings damaged.json"));
        assert_eq!(kept.unwrap(), "junk");
        s.save().unwrap();
        let now = load_from(Some(base.clone()));
        assert!(now.dark && now.engine == Some("a.exe".into()), "{now:?}");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn the_notice_names_the_damaged_file_and_its_kept_copy() {
        let base = folder("notice", &[("ras-commander-desktop", "junk")]);
        let s = load_from(Some(base.clone()));
        let notice = s.notice.clone().expect("a notice");
        assert!(notice.contains("settings.json"), "{notice}");
        assert!(notice.contains("settings damaged.json"), "{notice}");
        assert!(!s.save_blocked, "{notice}");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_damaged_file_that_cannot_be_kept_turns_saving_off() {
        let base = folder("blocked", &[("ras-commander-desktop", "{}")]);
        let file = base.join("ras-commander-desktop").join("settings.json");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        let s = load_from(Some(base.clone()));
        assert!(s.save_blocked);
        let notice = s.notice.clone().expect("a notice");
        assert!(notice.contains("will not be saved"), "{notice}");
        assert!(s.save().is_err());
        assert!(file.is_dir(), "the damaged place is untouched");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn damaged_earlier_settings_say_so_and_stay_writable_for_own_ones() {
        let base = folder(
            "formerbad",
            &[("ras-commander-fast-gui", "junk from before")],
        );
        let s = load_from(Some(base.clone()));
        assert!(s.notice.is_some());
        assert!(!s.save_blocked);
        let old = base.join("ras-commander-fast-gui").join("settings.json");
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "junk from before");
        assert!(
            !base
                .join("ras-commander-fast-gui")
                .join("settings damaged.json")
                .exists()
        );
        s.save().unwrap();
        assert_eq!(std::fs::read_to_string(old).unwrap(), "junk from before");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_chosen_python_is_remembered() {
        let text = r#"{"python":"chosen-python.exe"}"#;
        let base = folder("python", &[("ras-commander-desktop", text)]);
        let s = load_from(Some(base.clone()));
        assert_eq!(s.python, Some("chosen-python.exe".into()));
        s.save().unwrap();
        let saved: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(base.join("ras-commander-desktop").join("settings.json"))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(saved["python"], "chosen-python.exe");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_can_be_read_again_a_moment_later_is_read() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let text = r#"{"engine":"back.exe"}"#;
        let base = folder("again", &[("ras-commander-desktop", text)]);
        let file = base.join("ras-commander-desktop").join("settings.json");
        // Another program keeps it to itself for a moment. It is there all the time.
        let mut alone = std::fs::OpenOptions::new();
        let held = alone.read(true).share_mode(0).open(&file).unwrap();
        assert!(std::fs::read(&file).is_err());
        let other = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        let s = load_from(Some(base.clone()));
        other.join().unwrap();
        assert_eq!(s.engine, Some("back.exe".into()));
        assert!(s.notice.is_none(), "{:?}", s.notice);
        assert!(!s.save_blocked);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_file_that_stays_unreadable_is_no_damage_and_nothing_is_kept() {
        let base = folder("unreadable", &[("ras-commander-desktop", "{}")]);
        let dir = base.join("ras-commander-desktop");
        let file = dir.join("settings.json");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        let s = load_from(Some(base.clone()));
        assert!(s.save_blocked);
        let notice = s.notice.clone().expect("a notice");
        assert!(notice.contains("will not be saved"), "{notice}");
        assert!(s.save().is_err());
        assert!(file.is_dir(), "the file is not written over");
        assert!(
            !dir.join("settings damaged.json").exists(),
            "no damaged copy is made of a file that could not be read"
        );
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn damage_already_kept_is_not_kept_again_or_said_again() {
        let damaged = "junk, kept before";
        let base = folder("keptbefore", &[("ras-commander-desktop", damaged)]);
        let dir = base.join("ras-commander-desktop");
        std::fs::write(dir.join("settings damaged.json"), damaged).unwrap();
        let s = load_from(Some(base.clone()));
        assert_eq!(s.engine, None);
        assert!(s.notice.is_none(), "it was said last time: {:?}", s.notice);
        assert!(!s.save_blocked);
        let kept: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("damaged"))
            .collect();
        assert_eq!(kept, ["settings damaged.json"]);
        s.save().unwrap();
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_settings_file_that_cannot_be_written_stays_as_it_is() {
        let base = folder("nowrite", &[("ras-commander-desktop", "{}")]);
        let file = base.join("ras-commander-desktop").join("settings.json");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        let s = Settings {
            engine: Some("new.exe".into()),
            file: Some(file.clone()),
            ..Settings::default()
        };
        let why = s.save().unwrap_err();
        assert!(why.contains("not saved"), "{why}");
        assert!(file.is_dir(), "what was there stays whole");
        let left: Vec<String> = std::fs::read_dir(file.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "settings.lock")
            .collect();
        assert_eq!(left, ["settings.json"], "no half-written file is left");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn without_a_settings_folder_the_defaults_are_kept_in_memory() {
        let s = load_from(None);
        assert_eq!((s.engine.clone(), s.file.clone()), (None, None));
        s.save().unwrap();
    }
}

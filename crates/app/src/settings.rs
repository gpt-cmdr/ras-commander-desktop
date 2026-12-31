//! The few things remembered between launches.

use serde::{Deserialize, Serialize};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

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
    /// The user has turned the street map on, whose tiles are downloaded for the area on screen.
    pub street_map: bool,
    /// Whether the window has dark colours.
    pub dark: bool,
    /// What is open below the map, by its name in the window.
    pub drawer: Option<String>,
    /// How high that is, in points, once the user has chosen it.
    pub drawer_height: Option<f32>,
    /// Fields from a newer version of the program, kept as they are.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
    /// Where these are kept; `None` keeps them in memory only.
    #[serde(skip)]
    pub file: Option<PathBuf>,
    /// Why the saved choices could not be read, in words for the window.
    #[serde(skip)]
    pub notice: Option<String>,
    /// The damaged file could not be kept, so nothing is saved this time.
    #[serde(skip)]
    pub save_blocked: bool,
}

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

fn load_from(base: Option<PathBuf>) -> Settings {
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
    let bytes = read_again(&source);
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

fn read_again(path: &Path) -> std::io::Result<Vec<u8>> {
    let start = std::time::Instant::now();
    loop {
        match std::fs::read(path) {
            Ok(bytes) => return Ok(bytes),
            Err(e) if start.elapsed() < Duration::from_secs(1) => {
                drop(e);
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(e),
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
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let dir = path.parent().unwrap_or(Path::new("."));
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(failed)?;
        }
        // Written beside the old file first, and put in its place only when whole, so a
        // stopped write and two windows saving at once can never leave a mixed file.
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
        if let Err(e) = std::fs::rename(&tmp_path, path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(failed(e));
        }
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
        // On from the start then, unless turned off. Now it is only on once it was turned on.
        assert!(!s.street_map);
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

    /// Its tiles tell another server where the model is.
    #[test]
    fn the_street_map_stays_off_unless_it_was_turned_on_and_saved() {
        for text in [
            "{}",
            r#"{"no_street_map":false}"#,
            r#"{"no_street_map":true}"#,
            r#"{"street_map":true,"engine":5}"#,
            r#"{"street_map":true,"#,
        ] {
            for program in ["ras-commander-desktop", "ras-commander-fast-gui"] {
                let base = folder("streets", &[(program, text)]);
                assert!(!load_from(Some(base)).street_map, "{program} {text}");
            }
        }
        let base = folder("streets", &[("ras-commander-desktop", "{}")]);
        for on in [true, false] {
            let mut s = load_from(Some(base.clone()));
            s.street_map = on;
            s.save().unwrap();
            assert_eq!(load_from(Some(base.clone())).street_map, on);
        }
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
        let one = load_from(Some(base.clone()));
        let mut two = one.clone();
        let mut first = one;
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

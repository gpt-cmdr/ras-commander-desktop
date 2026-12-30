//! The few things remembered between launches.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The engine the user chose; otherwise it is searched for.
    pub engine: Option<PathBuf>,
    /// Folder of the oneMKL runtime, when `PATH` does not have it.
    pub mkl_dir: Option<PathBuf>,
    /// The CUDA plugin of the GPU solvers, when it is not beside the engine.
    pub gpu_plugin: Option<PathBuf>,
    pub last_project: Option<PathBuf>,
    /// The user has turned the street map off, whose tiles are downloaded for the area on screen.
    pub no_street_map: bool,
    /// Where these are kept; `None` keeps them in memory only.
    #[serde(skip)]
    pub file: Option<PathBuf>,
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
    let own = file.as_ref().is_some_and(|p| p.exists());
    let saved: Option<Settings> = if own { file.clone() } else { of(FORMER_NAME) }
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok());
    Settings {
        file,
        ..saved.unwrap_or_default()
    }
}

impl Settings {
    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.file else {
            return Ok(());
        };
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(path, text))
            .map_err(|e| format!("settings were not saved: {e}"))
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
        assert!(s.no_street_map);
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
    fn without_a_settings_folder_the_defaults_are_kept_in_memory() {
        let s = load_from(None);
        assert_eq!((s.engine.clone(), s.file.clone()), (None, None));
        s.save().unwrap();
    }
}

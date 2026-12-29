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

fn file() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else if let Some(p) = std::env::var_os("XDG_CONFIG_HOME") {
        PathBuf::from(p)
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join(".config")
    };
    Some(base.join("ras-commander-fast-gui").join("settings.json"))
}

/// Saved settings, or the defaults when there are none or they cannot be read.
pub fn load() -> Settings {
    let file = file();
    let saved: Option<Settings> = file
        .as_ref()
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

//! Finds the HEC-RAS projects in what a user drops on the window.

use std::collections::HashSet;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// A HEC-RAS project file, before it is opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub title: String,
}

/// The projects among `paths`: project files, folders that hold some, or folders of such folders.
///
/// # Errors
/// When there is none, with the reason for the user.
pub fn projects(paths: &[PathBuf]) -> Result<Vec<Found>, String> {
    let mut found = Vec::new();
    let mut problem = None;
    for path in paths {
        match in_one(path) {
            Ok(more) => found.extend(more),
            Err(e) => problem = problem.or(Some(e)),
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    // Two paths can lead to one file, such as a link to a folder beside that folder.
    let mut seen = HashSet::new();
    found.retain(|f| seen.insert(f.path.canonicalize().unwrap_or_else(|_| f.path.clone())));
    if found.is_empty() {
        return Err(problem.unwrap_or_else(|| "nothing was dropped".into()));
    }
    Ok(found)
}

fn in_one(path: &Path) -> Result<Vec<Found>, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    if !std::fs::metadata(path).map_err(fail)?.is_dir() {
        if !is_prj(path) {
            return Err(format!(
                "{} is not a HEC-RAS project. Drop its .prj file or its folder.",
                path.display()
            ));
        }
        return match title(path).map_err(fail)? {
            Some(title) => Ok(vec![Found {
                path: path.into(),
                title,
            }]),
            None => Err(format!(
                "{} is not a HEC-RAS project file. Map projection files also end in .prj.",
                path.display()
            )),
        };
    }
    let (mut found, folders) = in_folder(path).map_err(fail)?;
    if found.is_empty() {
        // A folder that cannot be read does not hide the others.
        found = folders
            .iter()
            .filter_map(|f| in_folder(f).ok())
            .flat_map(|(found, _)| found)
            .collect();
    }
    if found.is_empty() {
        return Err(format!(
            "No HEC-RAS project (.prj) was found in {} or the folders directly in it.",
            path.display()
        ));
    }
    Ok(found)
}

/// The projects directly in a folder, and its folders.
fn in_folder(dir: &Path) -> std::io::Result<(Vec<Found>, Vec<PathBuf>)> {
    let (mut found, mut folders) = (Vec::new(), Vec::new());
    // An entry that cannot be read does not hide the others.
    for entry in std::fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            folders.push(path);
        } else if is_prj(&path)
            && let Ok(Some(title)) = title(&path)
        {
            found.push(Found { path, title });
        }
    }
    Ok((found, folders))
}

fn is_prj(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("prj"))
}

/// The title of a HEC-RAS project file. None for another file, such as a map projection.
fn title(path: &Path) -> std::io::Result<Option<String>> {
    let mut start = Vec::new();
    File::open(path)?.take(4096).read_to_end(&mut start)?;
    let text = String::from_utf8_lossy(&start);
    let title = text.lines().find_map(|line| {
        line.trim_start_matches('\u{feff}')
            .strip_prefix("Proj Title=")
    });
    Ok(title.map(|t| t.trim().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_are_known_by_what_they_hold() {
        let top = std::env::temp_dir().join(format!("ras-gui-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        for (file, text) in [
            ("a/Model.prj", "Proj Title=First\r\nCurrent Plan=p01\r\n"),
            ("a/Texas.prj", "PROJCS[\"NAD_1983\"]"),
            ("a/Model.g01", "Geom Title=G\n"),
            ("a/old/Old.prj", "Proj Title=Old\n"),
            ("b/Model.PRJ", "\u{feff}Proj Title= Second \n"),
            ("c/deep/Model.prj", "Proj Title=Too deep\n"),
            ("d/Texas.prj", "PROJCS[\"NAD_1983\"]"),
        ] {
            let path = top.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let titles = |names: &[&str]| {
            let paths: Vec<_> = names.iter().map(|n| top.join(n)).collect();
            projects(&paths).map(|f| f.into_iter().map(|f| f.title).collect::<Vec<_>>())
        };
        assert_eq!(titles(&["a/Model.prj"]).unwrap(), ["First"]);
        // Its own project, not the projection file beside it or the project in a folder below.
        assert_eq!(titles(&["a"]).unwrap(), ["First"]);
        assert_eq!(titles(&["a", "a/Model.prj"]).unwrap(), ["First"]);
        assert_eq!(titles(&["a", "b/../a"]).unwrap(), ["First"]);
        assert_eq!(titles(&["a/Model.g01", "b"]).unwrap(), ["Second"]);
        assert_eq!(titles(&[""]).unwrap(), ["First", "Second"]);
        let error = |name| titles(&[name]).unwrap_err();
        assert!(error("a/Texas.prj").contains("Map projection files"));
        assert!(error("a/Model.g01").contains("Drop its .prj file"));
        assert!(error("d").contains("No HEC-RAS project"));
        assert!(error("gone").contains("gone"));
        std::fs::remove_dir_all(&top).unwrap();
    }
}

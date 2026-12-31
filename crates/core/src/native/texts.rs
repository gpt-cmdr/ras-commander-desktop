//! Whether somebody changed a model since a person was asked about it.

use super::{outside, plan_number};
use std::collections::BTreeSet;
use std::hash::{BuildHasher as _, RandomState};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// The small text files that a plan's runs come from, each with what it held when it was looked at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Texts(BTreeSet<(PathBuf, u64)>);

impl Texts {
    /// The project file, the plan, and the geometry and flow file that the plan names.
    pub fn of(project: &Path, plan: &Path) -> Self {
        // The plan before the names in it, so that no change to them is missed.
        let mut files: Vec<_> = [project, plan].map(|p| (p.to_owned(), held(p))).into();
        let named = ["geom file", "flow file"].map(|key| named(plan, key));
        files.extend(named.into_iter().flatten().map(|extension| {
            let file = plan.with_extension(extension);
            let held = held(&file);
            (file, held)
        }));
        Self(files.into_iter().collect())
    }

    /// Those of several plans.
    pub fn all<'a>(texts: impl IntoIterator<Item = &'a Self>) -> Self {
        Self(texts.into_iter().flat_map(|t| t.0.clone()).collect())
    }

    /// Whether one of them holds something else by now.
    pub fn changed(&self) -> bool {
        self.0.iter().any(|(file, was)| held(file) != *was)
    }

    /// Whether what was read for the copy is another text than the one of this extension that was
    /// looked at. `None` could not be read.
    pub(super) fn another(&self, extension: &str, text: Option<&[u8]>) -> bool {
        let mut looked_at = self.0.iter().filter(|(f, _)| plan_number(f) == extension);
        looked_at.any(|(_, was)| holds(text) != *was)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn held(file: &Path) -> u64 {
    holds(std::fs::read(file).ok().as_deref())
}

/// Tells what a text holds from anything else it could hold, as long as this program runs. One that
/// cannot be read is not the same as an empty one.
fn holds(text: Option<&[u8]>) -> u64 {
    static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    KEY.hash_one(text)
}

/// What a plan's text gives for a key, such as `g04` for `Geom File=g04`.
pub(super) fn named(plan: &Path, key: &str) -> Option<String> {
    let bytes = outside::whole_lines(std::fs::read(plan).ok()?);
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines().filter_map(|l| l.split_once('='));
    let (_, name) = lines.find(|(k, _)| k.trim().eq_ignore_ascii_case(key))?;
    // With a separator in it, it is no file beside the plan.
    (!name.contains(['/', '\\'])).then(|| name.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::super::Temporary;
    use super::*;

    #[test]
    fn a_change_to_any_text_that_a_plan_comes_from_is_seen() {
        let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-texts").unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.0.join(name), text).unwrap();
        let files = ["M.prj", "M.p01", "M.g02", "M.u01"];
        let plan = "Geom File=g02\r\nFlow File=u01\r\n";
        for name in ["M.prj", "M.p01", "M.g01", "M.g02", "M.u01"] {
            write(name, plan);
        }
        let look = || Texts::of(&dir.0.join("M.prj"), &dir.0.join("M.p01"));
        for name in files {
            let (texts, other) = (look(), Texts::default());
            assert!(!Texts::all([&texts, &other]).changed(), "{name}");
            // As long as before.
            write(name, &plan.replace("02", "01"));
            assert!(texts.changed(), "{name}");
            assert!(Texts::all([&look(), &texts]).changed(), "{name}");
            write(name, plan);
            assert!(!texts.changed());
            std::fs::remove_file(dir.0.join(name)).unwrap();
            assert!(texts.changed(), "{name} is gone");
            write(name, plan);
        }
        write("M.g01", "another plan's");
        assert!(!look().changed() && !Texts::default().changed());
        // What a plan names can be anything.
        write("M.p01", "Geom File=g01/../g02\r\nFlow File=u0/1\r\n");
        assert!(!look().changed());
    }
}

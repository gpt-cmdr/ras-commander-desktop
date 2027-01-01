//! Whether somebody changed a model since a person was asked about it.

use super::{outside, plan_number};
use std::collections::BTreeSet;
use std::hash::{BuildHasher as _, RandomState};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// How a geometry and a flow file end, before their number.
const NAMED: [char; 4] = ['g', 'u', 'f', 'q'];

/// The small text files that a plan's runs come from, each with what it held when it was looked at.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Texts(BTreeSet<(PathBuf, u64)>);

impl Texts {
    /// The project file, the plan, and the geometry and flow file that the plan names.
    pub fn of(project: &Path, plan: &Path) -> Self {
        // Read once, so that the names in it are those of the text that is noted.
        let text = std::fs::read(plan).ok();
        let keys = text.clone().and_then(|t| outside::keys(plan, t).ok());
        let mut named = keys.as_ref().map(outside::beside).unwrap_or_default();
        named.retain(|n| n.starts_with(NAMED));
        let files = named.iter().map(|n| plan.with_extension(n));
        let files = files.chain([project.to_owned()]);
        let mut noted: BTreeSet<_> = files.map(|f| (f.clone(), held(&f))).collect();
        noted.insert((plan.to_owned(), holds(text.as_deref())));
        Self(noted)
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
    /// looked at, or none was, although a person was asked. `None` could not be read.
    pub(super) fn another(&self, extension: &str, text: Option<&[u8]>) -> bool {
        let looked_at = self.0.iter().filter(|(f, _)| plan_number(f) == extension);
        let mut looked_at = looked_at.map(|(_, was)| *was).peekable();
        if looked_at.peek().is_none() {
            // The project and the plans begin with `p`.
            return !self.is_empty()
                && (extension.starts_with('p') || extension.starts_with(NAMED));
        }
        looked_at.any(|was| holds(text) != was)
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

#[cfg(test)]
mod tests {
    use super::super::Temporary;
    use super::*;

    #[test]
    fn a_change_to_any_text_that_a_plan_comes_from_is_seen() {
        let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-texts").unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.0.join(name), text).unwrap();
        let files = ["M.prj", "M.p01", "M.g02", "M.u01"];
        let look = || Texts::of(&dir.0.join("M.prj"), &dir.0.join("M.p01"));
        // A text in UTF-8 can begin with a mark.
        for plan in [
            "Geom File=g02\r\nFlow File=u01\r\n",
            "\u{feff}Flow File=u01\nGEOM FILE= G02\n",
        ] {
            for name in ["M.prj", "M.p01", "M.g01", "M.g02", "M.u01"] {
                write(name, plan);
            }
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
        }
        write("M.g01", "another plan's");
        assert!(!look().changed() && !Texts::default().changed());
        // What a plan names can be anything.
        write("M.p01", "Geom File=g01/../g02\r\nFlow File=u0/1\r\n");
        assert!(!look().changed());
    }

    /// Somebody saved the plan between two looks at it, or it names a file in a way nobody knew.
    #[test]
    fn a_text_that_was_not_looked_at_is_another_one() {
        let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-texts").unwrap();
        let plan = "Geom File=g02\nFlow File=u01\nSediment File=s01\n";
        for name in ["M.prj", "M.p01", "M.g02", "M.u01"] {
            std::fs::write(dir.0.join(name), plan).unwrap();
        }
        let whole = Texts::of(&dir.0.join("M.prj"), &dir.0.join("M.p01"));
        for extension in ["prj", "p01", "g02", "u01"] {
            for text in [Some(plan.as_bytes()), None] {
                assert_eq!(whole.another(extension, text), text.is_none());
                let mut texts = whole.clone();
                texts.0.retain(|(f, _)| plan_number(f) != extension);
                assert!(texts.another(extension, text), "{extension}");
                // Nobody was asked.
                assert!(!Texts::default().another(extension, text));
            }
        }
        // Only those four are looked at.
        assert!(!whole.another("s01", Some(b"")) && !whole.another("w01", None));
    }
}

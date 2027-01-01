//! Whether somebody changed a model since a person was asked about it.

use super::{outside, plan_number};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

type Files = BTreeSet<(PathBuf, Option<[u8; 32]>)>;

/// How a geometry and a flow file end, before their number.
const NAMED: [char; 4] = ['g', 'u', 'f', 'q'];

/// The small text files that a plan's runs come from, each with what it held when it was looked at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Texts(Files, Files);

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
        Self(noted, Files::new())
    }

    /// For Validate, include the data that the texts refer to. Only the digest goes in the record.
    pub fn comparison(project: &Path, plan: &Path) -> Result<Self, String> {
        use crate::mapper::{self, Pixels, What};
        let mut texts = Self::of(project, plan);
        let mut paths = BTreeSet::new();
        for (file, _) in &texts.0 {
            paths.extend(outside::inputs(file)?);
        }
        let map = project.with_extension("rasmap");
        if map.is_file() {
            paths.insert(map);
            for item in mapper::read(project)
                .groups
                .into_iter()
                .flat_map(|g| g.items)
            {
                let raster = match item.what {
                    What::Terrain(..) => mapper::terrain(&item.path),
                    What::Classes(colors) => mapper::classification(&item.path, &colors),
                    _ => continue,
                };
                paths.insert(item.path);
                match raster.map(|r| r.pixels) {
                    Ok(Pixels::Files(files)) => paths.extend(files),
                    Ok(Pixels::Combined { first, second, .. }) => paths.extend([first.0, second.0]),
                    Err(why) => return Err(why),
                }
            }
        }
        for path in paths {
            let digest =
                held(&path).ok_or_else(|| format!("Could not read {}", outside::shown(&path)))?;
            texts.1.insert((path, Some(digest)));
        }
        Ok(texts)
    }

    fn digest(&self, data: bool) -> [u8; 32] {
        let mut digest = Sha256::new();
        for (_, value) in self.0.iter().chain(self.1.iter().filter(|_| data)) {
            digest.update(value.unwrap_or_default());
        }
        digest.finalize().into()
    }

    pub(crate) fn note(&self, extra: &mut serde_json::Map<String, serde_json::Value>) {
        if !self.is_empty() {
            let key = if self.1.is_empty() {
                "sources"
            } else {
                "approved_inputs"
            };
            extra.insert(key.into(), serde_json::json!(self.digest(true)));
        }
    }

    /// A record of just the texts proves a change to them, not that other files stayed the same.
    pub(crate) fn matches(
        &self,
        extra: &serde_json::Map<String, serde_json::Value>,
    ) -> Option<bool> {
        let full = extra.get("approved_inputs");
        let value = full.or_else(|| extra.get("sources"))?;
        let recorded: [u8; 32] = serde_json::from_value(value.clone()).ok()?;
        let same = recorded == self.digest(full.is_some());
        (!same || full.is_some() || self.1.is_empty()).then_some(same)
    }

    pub fn prepared(input: &Path, files: &crate::project::Companions) -> Option<[u8; 32]> {
        let mut digest = Sha256::new();
        for path in [input, &files.boundary, &files.execution] {
            digest.update(held(path)?);
        }
        Some(digest.finalize().into())
    }

    /// Those of several plans.
    pub fn all<'a>(texts: impl IntoIterator<Item = &'a Self>) -> Self {
        let mut all = Self::default();
        for t in texts {
            all.0.extend(t.0.iter().cloned());
            all.1.extend(t.1.iter().cloned());
        }
        all
    }

    /// Whether one of them holds something else by now.
    pub fn changed(&self) -> bool {
        self.0
            .iter()
            .chain(&self.1)
            .any(|(file, was)| held(file) != *was)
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

fn held(file: &Path) -> Option<[u8; 32]> {
    crate::validate::hash(
        std::fs::File::open(file).ok()?,
        &AtomicBool::new(false),
        None,
        &|_| {},
    )
    .ok()
}

fn holds(text: Option<&[u8]>) -> Option<[u8; 32]> {
    text.map(|b| Sha256::digest(b).into())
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

#[test]
fn missing_inputs_distinguish_an_edit_from_a_touch() {
    use super::Temporary;
    let dir = Temporary::new(&std::env::temp_dir(), "missing-inputs").unwrap();
    let p = dir.0.join("M.p01");
    let project = dir.0.join("M.prj");
    std::fs::write(&project, "Proj Title=Model\n").unwrap();
    std::fs::write(&p, "Geom File=g01\nFlow File=u01\n").unwrap();
    let g = dir.0.join("M.g01");
    std::fs::write(&g, "n=0.03\n").unwrap();
    std::fs::write(dir.0.join("M.u01"), "DSS File=rain.dss\n").unwrap();
    let rain = dir.0.join("rain.dss");
    std::fs::write(&rain, "123").unwrap();
    let read = || Texts::comparison(&project, &p).unwrap();
    let before = read();
    let file = std::fs::File::options().write(true).open(&g).unwrap();
    let then = file.metadata().unwrap().modified().unwrap();
    file.set_modified(then + std::time::Duration::from_secs(5))
        .unwrap();
    assert_eq!(read(), before);
    std::fs::write(&g, "n=0.05\n").unwrap();
    file.set_modified(then).unwrap();
    assert_ne!(read(), before);
    std::fs::write(&g, "n=0.03\n").unwrap();
    std::fs::write(rain, "456").unwrap();
    assert_ne!(read(), before);
}

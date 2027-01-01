//! Whether somebody changed a model since a person was asked about it.

use super::{outside, plan_number};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;
type Hash = [u8; 32];
type Stamp = Option<(u64, SystemTime)>;
fn stamp(p: &Path) -> Stamp {
    let m = p.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}
pub(super) type Data = BTreeMap<PathBuf, (Stamp, Option<Hash>)>;

type Files = BTreeSet<(PathBuf, Option<[u8; 32]>)>;

/// How a geometry and a flow file end, before their number.
const NAMED: [char; 4] = ['g', 'u', 'f', 'q'];

/// The small text files that a plan's runs come from, each with what it held when it was looked at.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, std::hash::Hash, serde::Serialize, serde::Deserialize,
)]
pub struct Texts(Files, Data, Option<PathBuf>);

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
        Self(noted, Data::new(), None)
    }

    /// The plan's own files. A view, another current plan or another plan's layers do not belong.
    pub fn comparison(project: &Path, plan: &Path) -> Result<Self, String> {
        use crate::mapper::{self, Pixels};
        let mut model = Self::of(project, plan);
        model.2 = Some(project.into());
        model.0.retain(|(f, _)| f != project);
        let mut paths = BTreeSet::new();
        for (file, _) in &model.0 {
            paths.extend(outside::inputs(file)?);
            if plan_number(file).starts_with('g') {
                for (layer, terrain) in mapper::used_layers(file) {
                    let raster = if terrain {
                        mapper::terrain(&layer)
                    } else {
                        mapper::classification(&layer, &Default::default())
                    };
                    paths.insert(layer.clone());
                    match raster.map(|r| r.pixels) {
                        Ok(Pixels::Files(all)) => paths.extend(all),
                        Ok(Pixels::Combined { first, second, .. }) => {
                            paths.extend([first.0, second.0])
                        }
                        Err(_) => (),
                    }
                }
            }
        }
        let units = project_units(std::fs::read(project).ok().as_deref());
        model.0.insert((project.into(), units));
        for file in paths {
            let stamp = stamp(&file);
            model.1.entry(file).or_insert((stamp, None));
        }
        Ok(model)
    }

    /// Only at approval and before comparing. In between, check the stamps and the small texts.
    pub fn check(&mut self, stop: &AtomicBool, say: &dyn Fn(usize)) -> bool {
        self.check_once(stop, say, &mut Data::new())
    }
    pub(super) fn check_once(
        &mut self,
        stop: &AtomicBool,
        say: &dyn Fn(usize),
        cache: &mut Data,
    ) -> bool {
        if self.changed() {
            return false;
        }
        for (file, (when, hash)) in &mut self.1 {
            if let Some((size, _)) = *when {
                if let Some((seen, digest)) = cache.get(file)
                    && seen == when
                {
                    *hash = *digest;
                    continue;
                }
                let done = std::cell::Cell::new(0u64);
                let now = Self::hash(file, stop, &|n| {
                    let percent = |bytes| 100 * bytes / size.max(1);
                    let next = done.get() + n as u64;
                    if percent(next) != percent(done.replace(next)) {
                        say(percent(next) as usize)
                    }
                });
                if hash.is_some() && *hash != now || stamp(file) != *when {
                    return false;
                }
                *hash = now;
                cache.insert(file.clone(), (*when, now));
            }
        }
        !stop.load(Ordering::Relaxed)
    }
    pub fn hash(file: &Path, stop: &AtomicBool, say: &dyn Fn(usize)) -> Option<Hash> {
        crate::validate::hash(std::fs::File::open(file).ok()?, stop, None, say).ok()
    }
    fn names(&self) -> Data {
        let project = self.2.as_deref().unwrap_or(Path::new(""));
        let root = project.parent().unwrap_or(project);
        self.0
            .iter()
            .map(|(p, h)| (p, (None, *h)))
            .chain(self.1.iter().map(|(p, d)| (p, *d)))
            .map(|(p, d)| (p.strip_prefix(root).unwrap_or(p).into(), d))
            .collect()
    }
    /// Rust prepares one plan at a time. Keep its project, geometry and flow for recovery too.
    pub(super) fn for_preparation(&self, plan: &str, named: &[String]) -> Self {
        let mut texts = self.clone();
        texts.0.retain(|(path, _)| {
            let key = plan_number(path);
            key == "prj" || key == plan || key.starts_with(NAMED) && named.contains(&key)
        });
        texts
    }

    pub(super) fn for_plan(&self, p: &Path) -> bool {
        self.2.is_some() && self.0.iter().any(|(file, _)| file == p)
    }
    pub(crate) fn note(&self, extra: &mut Map<String, Value>) {
        extra.insert("model_files".into(), json!(self.names()));
    }
    pub(crate) fn matches(&self, extra: &Map<String, Value>) -> Option<Result<(), String>> {
        let mut previous: Data = serde_json::from_value(extra.get("model_files")?.clone()).ok()?;
        let mut known = true;
        for (p, (when, h)) in self.names() {
            let file = outside::shown(&p);
            let Some((old, hash)) = previous.remove(&p) else {
                return Some(Err(format!("{file} may have changed (by date)")));
            };
            match (h, hash) {
                (Some(a), Some(b)) if a == b => (),
                _ if when.is_some() && when == old && (h.is_none() || hash.is_none()) => (),
                (Some(_), Some(_)) => return Some(Err(format!("{file} has changed since"))),
                _ if old != when => return Some(Err(format!("{file} may have changed (by date)"))),
                _ => known = false,
            }
        }
        if let Some(p) = previous.keys().next() {
            return Some(Err(format!(
                "{} may have changed (by date)",
                outside::shown(p)
            )));
        }
        known.then_some(Ok(()))
    }
    pub fn prepared(
        input: &Path,
        files: &crate::project::Companions,
        stop: &AtomicBool,
    ) -> Option<BTreeMap<PathBuf, Hash>> {
        [input, &files.boundary, &files.execution]
            .into_iter()
            .map(|p| Some((p.to_owned(), Self::hash(p, stop, &|_| {})?)))
            .collect()
    }

    /// Those of several plans.
    pub fn all<'a>(texts: impl IntoIterator<Item = &'a Self>) -> Self {
        let files = texts.into_iter().flat_map(|t| t.0.clone()).collect();
        Self(files, Data::new(), None)
    }

    /// Whether one of them holds something else by now.
    pub fn changed(&self) -> bool {
        self.0.iter().any(|(file, was)| {
            if Some(file) == self.2.as_ref() {
                project_units(std::fs::read(file).ok().as_deref()) != *was
            } else {
                held(file) != *was
            }
        }) || self
            .1
            .iter()
            .any(|(p, (s, _))| s.is_some() && *s != stamp(p))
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
        let now = if extension == "prj" && self.2.is_some() {
            project_units(text)
        } else {
            holds(text)
        };
        looked_at.any(|was| now != was)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn project_units(text: Option<&[u8]>) -> Option<Hash> {
    let mut lines = text?.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
    let units = lines.find(|line| line.ends_with(b" Units"));
    holds(Some(units.unwrap_or_default()))
}
fn held(file: &Path) -> Option<Hash> {
    holds(std::fs::read(file).ok().as_deref())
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
    let read = || {
        let mut t = Texts::comparison(&project, &p).unwrap();
        assert!(t.check(&AtomicBool::new(false), &|_| {}));
        t
    };
    let before = read();
    let mut cache = Data::new();
    let mut first = Texts::comparison(&project, &p).unwrap();
    let mut record = Map::new();
    first.note(&mut record);
    assert_eq!(first.matches(&record), Some(Ok(())));
    let mut second = first.clone();
    let stop = AtomicBool::new(false);
    assert!(first.check_once(&stop, &|_| {}, &mut cache));
    assert!(!cache.is_empty());
    assert!(second.check_once(&stop, &|_| panic!("shared data read twice"), &mut cache));
    assert_eq!(second, before);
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

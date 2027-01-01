//! Geometry tables are made once for all the plans that share a geometry.
use super::{
    DEEP, DELETE, NotKept, Order, Task, extras, geometry_number, job::look_at, made_dir, make_way,
    not_yet, outside, plan_number, runs, same,
};
use crate::{
    attempt,
    engine::Status,
    prepared::{self, name},
    tables,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::{fs, sync::atomic::AtomicBool, time::SystemTime};

fn text(plan: &Path) -> Result<PathBuf, String> {
    let n = geometry_number(plan)
        .filter(|n| n.len() == 2 && n.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| format!("{} names no geometry.", name(plan)))?;
    Ok(plan.with_extension(format!("g{n}")))
}

pub(super) fn select(order: &mut Order) -> Result<(), String> {
    if order.task == Task::Geometry {
        let mut seen = std::collections::HashSet::new();
        let mut plans = Vec::new();
        for p in &order.plans {
            let keys = outside::keys(p, fs::read(p).map_err(|e| outside::unreadable(p, &e))?)?;
            let flow = keys.values("Flow File").next().unwrap_or_default();
            if !flow.starts_with(['u', 'U']) {
                return Err(format!("Choose an unsteady plan instead of {}.", name(p)));
            }
            if seen.insert(outside::one_case(&text(p)?)) {
                plans.push(p.clone())
            }
        }
        order.plans = plans;
    }
    Ok(())
}

pub(super) type Inputs = BTreeMap<PathBuf, Input>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Input {
    length: u64,
    modified: SystemTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<[u8; 32]>,
}

// Hash the exact bytes already read for the copy, before rewriting paths or line endings.
pub(super) fn text_hash(ext: &str, bytes: &[u8]) -> [u8; 32] {
    if ext != "prj" {
        return Sha256::digest(bytes).into();
    }
    let mut digest = Sha256::new();
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        let key = line.split(|b| *b == b'=').next().unwrap_or_default();
        if !key.trim_ascii().eq_ignore_ascii_case(b"current plan") {
            digest.update(line);
        }
    }
    digest.finalize().into()
}

pub(super) fn note(
    inputs: &mut Inputs,
    p: &Path,
    m: &fs::Metadata,
    sha256: Option<[u8; 32]>,
) -> Result<(), String> {
    if name(p).eq_ignore_ascii_case("PostProcessing.hdf") {
        return Ok(());
    }
    let input = Input {
        length: m.len(),
        modified: m.modified().map_err(|e| outside::unreadable(p, &e))?,
        sha256,
    };
    inputs.insert(p.into(), input);
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Source {
    geometry: PathBuf,
    inputs: Inputs,
    before: Option<(u64, SystemTime)>,
    companion: Option<(u64, SystemTime)>,
}

fn stamp(p: &Path) -> Option<(u64, SystemTime)> {
    let m = p.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}

pub(super) fn check_parent(copy: &Path, p: &Path) -> Result<(), String> {
    let local = p.strip_prefix(copy).map_err(|e| e.to_string())?;
    let depth = local.components().count();
    attempt::way(p.parent().unwrap(), depth).map_err(|_| format!("Cannot safely copy {}.", name(p)))
}

/// What HEC-RAS showed while it made the tables of a geometry, in the copy.
fn messages(geometry: &Path) -> PathBuf {
    geometry.with_added_extension("messages.txt")
}

/// Puts a file in its place. Nothing that is there is replaced: it is the same file or in the way.
fn arrive(from: &Path, to: &Path) -> Result<(), NotKept> {
    let part = from.with_added_extension("part");
    for p in [from, &part, to] {
        safe(p).map_err(|e| not_yet(p, e))?;
    }
    if to.try_exists().map_err(|e| not_yet(to, e))? {
        return match same(from, to) {
            true => Ok(()),
            false => Err(NotKept::NotYet(format!(
                "{} is there already. It is another file than the one HEC-RAS made, or one of the two \
                 can't be read.",
                outside::shown(to)
            ))),
        };
    }
    // Under its name it is always whole.
    let copied = extras::patient(|| {
        fs::copy(from, &part)?;
        // The copy is removed soon, and the computer can lose its power.
        fs::File::options().write(true).open(&part)?.sync_all()
    });
    let moved = match copied {
        Ok(()) => extras::patient(|| attempt::move_new(&part, to)).map_err(|e| not_yet(to, e)),
        Err(e) => Err(not_yet(from, e)),
    };
    moved.inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}

fn safe(p: &Path) -> std::io::Result<()> {
    match p.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => attempt::inside(p),
    }
}

#[cfg(all(test, windows))]
thread_local! {pub(super) static HASHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };}

// Apply this to earlier records too. Drawing layers and run outputs are not
// hydraulic inputs. External references were resolved when the copy was made.
fn relevant(path: &Path, geometry: &Path) -> bool {
    if path.is_absolute() {
        return true;
    }
    if path
        .components()
        .any(|p| p.as_os_str().eq_ignore_ascii_case("Features"))
    {
        return false;
    }
    let path = outside::one_case(path);
    let g = outside::one_case(geometry);
    if path == g || path == g.with_added_extension("hdf") || path == g.with_extension("prj") {
        return true;
    }
    if path.parent() == Some(Path::new(""))
        && name(&path).starts_with(&format!("{}.", name(&g.with_extension(""))))
        && path.with_extension("") != g.with_extension("")
    {
        return false;
    }
    matches!(
        plan_number(&path).as_str(),
        "prj" | "tif" | "tiff" | "vrt" | "hdf"
    )
}

impl Source {
    pub(super) fn begin(plan: &Path, copy: &Path, all: &Inputs) -> Result<Self, String> {
        let geometry = PathBuf::from(name(&text(plan)?));
        let g = copy.join(&geometry);
        let hdf = g.with_added_extension("hdf");
        let n = &plan_number(&g)[1..];
        let x = g.with_extension(format!("x{n}"));
        let plan = copy.join(name(plan));
        let problem = |_| format!("Cannot prepare a safe working copy for {}.", name(&g));
        attempt::inside(copy).map_err(problem)?;
        let c = g.with_extension(format!("c{n}"));
        for path in [&g, &plan, &hdf, &c] {
            safe(path).map_err(problem)?
        }
        let data = |ext| plan.with_added_extension(ext);
        let data_files = [data("data_errors.txt"), data("data_warnings.txt")];
        for path in data_files.into_iter().chain([x, messages(&g)]) {
            safe(&path).map_err(problem)?;
            if path.exists() {
                fs::remove_file(&path).map_err(problem)?
            }
        }
        let mut inputs = all.clone();
        inputs.retain(|path, _| relevant(path, &geometry));
        let before = stamp(&hdf);
        Ok(Self {
            geometry,
            inputs,
            before,
            companion: stamp(&c),
        })
    }

    fn changed(
        &self,
        root: &Path,
        hashes: &mut HashMap<PathBuf, Option<[u8; 32]>>,
    ) -> Option<PathBuf> {
        let mut texts = Vec::new();
        for (key, was) in &self.inputs {
            if !relevant(key, &self.geometry) {
                continue;
            }
            let path = root.join(key);
            let Some((length, date)) = stamp(&path) else {
                return Some(path);
            };
            if (length, date) == (was.length, was.modified) {
                continue;
            }
            let Some(expected) = was.sha256 else {
                return Some(path);
            };
            let project = plan_number(key) == "prj";
            // Only the project has a line whose length need not stay the same.
            if !project && length != was.length {
                return Some(path);
            }
            texts.push((project, path, expected));
        }
        // Leave the potentially large geometry until all cheaper checks have passed.
        texts.sort_by_key(|(project, ..)| !project);
        texts.into_iter().find_map(|(project, path, expected)| {
            let now = hashes.entry(outside::one_case(&path)).or_insert_with(|| {
                if project {
                    return fs::read(&path).ok().map(|bytes| text_hash("prj", &bytes));
                }
                #[cfg(all(test, windows))]
                HASHES.set(HASHES.get() + 1);
                let file = fs::File::open(&path).ok()?;
                crate::validate::hash(file, &AtomicBool::new(false), None, &|_| {}).ok()
            });
            (*now != Some(expected)).then_some(path)
        })
    }

    /// What HEC-RAS makes: where, and the name it gets in the folder of the run.
    fn files(&self, copy: &Path) -> [(PathBuf, String); 4] {
        let g = copy.join(&self.geometry);
        let n = &plan_number(&g)[1..];
        let own = |p: PathBuf| {
            let name = name(&p);
            (p, name)
        };
        [
            own(g.with_extension(format!("x{n}"))),
            own(g.with_extension(format!("c{n}"))),
            own(g.with_added_extension("hdf")),
            (messages(&g), extras::MESSAGES.into()),
        ]
    }

    /// Checks what HEC-RAS made and copies it into the folder of the run. When this is done, all of it
    /// has arrived. Returns the files as they are there.
    pub(super) fn publish(
        &self,
        plan: &Path,
        to: &Path,
        extras: &extras::Extras,
    ) -> Result<Vec<(String, extras::State)>, NotKept> {
        use NotKept::Useless;
        let copy = &extras.copy;
        make_way(copy, to)?;
        if self
            .changed(plan.parent().unwrap(), &mut HashMap::new())
            .is_some()
        {
            return Err(Useless(super::CHANGED.into()));
        }
        let files = self.files(copy);
        let [x, c, hdf, messages] = files.each_ref().map(|(p, _)| p);
        for p in [x, c, hdf, messages] {
            safe(p).map_err(|e| not_yet(p, e))?;
        }
        let made_c = c.try_exists().map_err(|e| not_yet(c, e))? && stamp(c) != self.companion;
        let check = || {
            let file = name(hdf);
            if self.before.is_some() && stamp(hdf) == self.before {
                return Err(format!("HEC-RAS left {file} unchanged."));
            }
            let cat = tables::open(hdf).map_err(|_| format!("{file} cannot be read."))?;
            if cat.kind != tables::Kind::Geometry {
                return Err(format!("{file} is not a geometry file."));
            }
            if let Some(why) = cat.incomplete() {
                return Err(format!("{file}: {why}."));
            }
            prepared::execution(x, cat.version.as_deref().unwrap_or_default())
        };
        if check().is_err() {
            for p in [x, hdf] {
                super::patient_read(p).map_err(|e| match copy.try_exists() {
                    _ if e.kind() != std::io::ErrorKind::NotFound => not_yet(p, e),
                    Ok(true) => Useless(format!(
                        "{} is not in the copy of the project that HEC-RAS worked in.",
                        name(p)
                    )),
                    Ok(false) => Useless(format!(
                        "HEC-RAS has finished this plan, but not all of its files are known to have \
                         arrived. {}",
                        self.places(copy, to)
                    )),
                    Err(e) => not_yet(copy, e),
                })?;
            }
            check().map_err(Useless)?;
        }
        let shown = !extras.messages.is_empty();
        if shown {
            extras::patient(|| fs::write(messages, extras.messages.join("\n")))
                .map_err(|e| not_yet(messages, e))?;
        }
        let mut arrived = Vec::new();
        for (from, name) in &files {
            if (from != c || made_c) && (from != messages || shown) {
                let to = to.join(name);
                arrive(from, &to)?;
                let gone = || NotKept::NotYet(format!("{} went away.", outside::shown(&to)));
                arrived.push((name.clone(), extras::state(&to).ok_or_else(gone)?));
            }
        }
        Ok(arrived)
    }

    /// Where the files are that HEC-RAS made, for a person. Those in the folder of the run are known to be
    /// its own only when the copy has the same.
    pub(super) fn places(&self, copy: &Path, to: &Path) -> String {
        let files = self.files(copy);
        let list = |names: Vec<String>, before: &str| match names.join(", ") {
            none if none.is_empty() => none,
            names => format!(" {}{before}{names}.", outside::shown(to)),
        };
        let at = outside::shown(copy);
        if !copy.is_dir() {
            let there = files.into_iter().filter(|(_, n)| to.join(n).is_file());
            let there = list(there.map(|(_, n)| n).collect(), " has ");
            return format!(
                "The copy of the project that it worked in is not there any more: {at}.{there}"
            );
        }
        let made: Vec<_> = (files.iter())
            .filter(|(p, _)| p.is_file() && (*p != files[1].0 || stamp(p) != self.companion))
            .collect();
        let names: Vec<_> = made.iter().map(|(p, _)| name(p)).collect();
        let names = match &names[..] {
            [] => "none of its files any more".to_owned(),
            names => names.join(", "),
        };
        let arrived = made.iter().filter(|(p, n)| same(p, &to.join(n)));
        let arrived = list(arrived.map(|(_, n)| n.clone()).collect(), " has the same ");
        format!("{at} has {names}. {DELETE}{arrived}")
    }
}

/// One choice in the table viewer, or an explanation if the project file cannot be read.
#[derive(Clone, Debug, Default)]
pub struct GeometryFile {
    pub path: PathBuf,
    pub description: String,
    pub messages: Option<String>,
    pub attempt: Option<String>,
    pub version: Option<String>,
    pub computed: Option<String>,
    pub started_ms: Option<u64>,
    pub modified_ms: Option<u64>,
    pub changed: bool,
    pub unreadable: bool,
}

/// Build on a project reader thread. Read each record and each geometry only once per list.
pub struct GeometryFiles {
    made: Vec<(super::NativeRun, Source)>,
    cache: HashMap<PathBuf, Vec<GeometryFile>>,
}

impl GeometryFiles {
    pub fn new(runs_dir: &Path, notes: &Path) -> Self {
        let dirs = fs::read_dir(made_dir(runs_dir)).into_iter().flatten();
        let mut made: Vec<_> = dirs
            .flatten()
            .filter_map(|e| {
                attempt::way(&e.path(), DEEP).ok()?;
                let mut r = runs::record(&e.path())?;
                if r.task != Task::Geometry || r.status() != Status::Written {
                    return None;
                }
                look_at(&mut r, notes);
                if r.waits {
                    return None;
                }
                let source = serde_json::from_value(r.extra.remove("geometry")?).ok()?;
                Some((r, source))
            })
            .collect();
        made.sort_by_key(|(r, _)| std::cmp::Reverse(r.started_ms));
        let cache = HashMap::new();
        Self { made, cache }
    }

    /// Newest first, then the project's own file. An empty list means no tables.
    pub fn for_plan(&mut self, plan: &Path) -> Result<Vec<GeometryFile>, String> {
        let g = text(plan)?;
        let key = outside::one_case(&g);
        if let Some(files) = self.cache.get(&key) {
            return Ok(files.clone());
        }
        let mut hashes = HashMap::new();
        let mut files = Vec::new();
        for (run, source) in &self.made {
            if key.file_name() != Some(outside::one_case(&source.geometry).as_os_str()) {
                continue;
            }
            let path = run.folder.join(source.geometry.with_added_extension("hdf"));
            if attempt::inside(&path).is_err() || !path.is_file() {
                continue;
            }
            let change = source.changed(g.parent().unwrap(), &mut hashes);
            let changed = change.is_some();
            let state = match change {
                Some(file) => format!("Inputs have changed since ({})", name(&file)),
                None => "No change seen".into(),
            };
            let by = format!("Made by HEC-RAS {}", run.hec_ras);
            files.push(GeometryFile {
                description: format!("{by}. {state} (matching size and date count as unchanged)."),
                version: Some(run.hec_ras.clone()),
                started_ms: Some(run.started_ms),
                modified_ms: crate::engine::written_ms(&path),
                computed: Some(crate::engine::stamp(run.started_ms / 1000)),
                attempt: run.attempt().map(String::from),
                messages: extras::messages(&path),
                unreadable: false,
                path,
                changed,
            });
        }
        let path = g.with_added_extension("hdf");
        if path.try_exists().unwrap_or(true) {
            let cat = attempt::inside(&path)
                .ok()
                .and_then(|_| tables::open(&path).ok());
            let changed = stamp(&g).zip(stamp(&path)).is_some_and(|(a, b)| a.1 > b.1);
            let state = if changed {
                format!("{} is newer", name(&g))
            } else {
                "no change seen".into()
            };
            let label = format!("As found — {state} (by date only).");
            let description = match &cat {
                Some(c) if c.kind != tables::Kind::Geometry || c.no_tables().is_some() => None,
                Some(_) => Some(format!("{label} The version does not identify the maker.")),
                None => Some(format!("{} cannot be read.", name(&path))),
            };
            if let Some(description) = description {
                let version = cat.as_ref().and_then(|c| c.version.clone());
                let unreadable = cat.is_none();
                let computed = cat.and_then(|c| {
                    c.computed
                        .or_else(|| c.areas.into_iter().find_map(|a| a.computed))
                });
                files.push(GeometryFile {
                    description,
                    modified_ms: crate::engine::written_ms(&path),
                    unreadable,
                    version,
                    computed,
                    changed,
                    path,
                    ..Default::default()
                });
            }
        }
        self.cache.insert(key, files.clone());
        Ok(files)
    }
}

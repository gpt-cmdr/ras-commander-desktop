//! Geometry property tables belong to a geometry, even when several plans name it.
use super::{CHANGED, DEEP, NotKept, Task, extras, geometry_number, made_dir, runs};
use crate::{attempt, engine::Status, results, tables};
use ras_commander_fast_hdf::hdf::metadata::MetadataValue;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

pub(super) fn text(plan: &Path) -> Result<PathBuf, String> {
    let n = geometry_number(plan)
        .filter(|n| n.len() == 2 && n.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| format!("{} names no geometry.", plan.display()))?;
    Ok(plan.with_extension(format!("g{n}")))
}

fn hdf(g: &Path) -> PathBuf {
    let mut p = g.as_os_str().to_owned();
    p.push(".hdf");
    p.into()
}

fn companion(g: &Path) -> PathBuf {
    g.with_extension(format!("c{}", &super::plan_number(g)[1..]))
}

fn execution(g: &Path) -> PathBuf {
    g.with_extension(format!("x{}", &super::plan_number(g)[1..]))
}

fn in_dir(dir: &Path, path: &Path) -> PathBuf {
    dir.join(path.file_name().unwrap_or_default())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Fingerprint {
    length: u64,
    modified: SystemTime,
    sha256: String,
}

fn read(p: &Path, stop: &AtomicBool) -> Result<Fingerprint, String> {
    let error = |e: std::io::Error| super::outside::unreadable(p, &e);
    let mut f = File::open(p).map_err(error)?;
    let m = f.metadata().map_err(error)?;
    let mut digest = Sha256::new();
    let mut buf = vec![0; 256 << 10];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(super::STOPPED.into());
        }
        let n = f.read(&mut buf).map_err(error)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    let sha256 = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(Fingerprint {
        length: m.len(),
        modified: m.modified().map_err(error)?,
        sha256,
    })
}

impl Fingerprint {
    fn same_date(&self, p: &Path) -> bool {
        p.metadata()
            .is_ok_and(|m| m.len() == self.length && m.modified().ok() == Some(self.modified))
    }
}

type Inputs = BTreeMap<PathBuf, Fingerprint>;

// Keep paths relative to the model. Never follow a reference that would take HEC-RAS
// back out of its working copy. This includes dependencies named by a raster itself.
fn dependencies(p: &Path) -> Result<Vec<String>, String> {
    let mut paths = Vec::new();
    let ext = super::plan_number(p);
    if ext == "rasmap" || ext == "vrt" {
        let xml = fs::read_to_string(p).map_err(|e| e.to_string())?;
        let tree = roxmltree::Document::parse(&xml).map_err(|e| e.to_string())?;
        for node in tree.descendants().filter(|n| n.is_element()) {
            let kind = node.attribute("Type").unwrap_or_default().to_lowercase();
            if node.has_tag_name("SourceFilename") {
                if node.attribute("relativeToVRT") == Some("0") {
                    return Err("A terrain picture is not relative to its VRT.".into());
                }
                paths.extend(node.text().map(String::from));
            } else if node.has_tag_name("RASProjectionFilename")
                || [
                    "terrain",
                    "landcover",
                    "land cover",
                    "soil",
                    "infiltration",
                    "impervious",
                ]
                .iter()
                .any(|k| kind.contains(k))
            {
                paths.extend(node.attribute("Filename").map(String::from));
            }
        }
    } else if ext == "hdf" {
        let s = results::open(p)?;
        let mut groups = vec![String::from("/")];
        let root = s.group_members("/").map_err(|e| e.to_string())?;
        for name in root.groups {
            if name == "Geometry" {
                groups.push(name)
            } else if name == "Terrain" {
                for group in s
                    .group_members("Terrain")
                    .map_err(|e| e.to_string())?
                    .groups
                {
                    groups.push(format!("Terrain/{group}"));
                }
            }
        }
        for group in groups {
            for a in s
                .typed_group_attributes(&group)
                .map_err(|e| e.to_string())?
            {
                let name = a.name.to_lowercase();
                if (name.ends_with("filename") && name != "project filename"
                    || name == "virtual dependencies"
                    || name == "file")
                    && let MetadataValue::Strings(names) = a.value
                {
                    paths.extend(
                        names
                            .into_iter()
                            .map(|s| s.trim().to_owned())
                            .filter(|s| !s.is_empty()),
                    );
                }
            }
        }
        for ext in ["tif", "vrt"] {
            let beside = p.with_extension(ext);
            if beside.is_file() {
                paths.push(beside.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    Ok(paths)
}

fn inputs(g: &Path, stop: &AtomicBool) -> Result<Inputs, String> {
    let root = g.parent().ok_or("The geometry has no folder.")?;
    let mut todo = vec![g.to_owned()];
    todo.extend(
        [hdf(g), companion(g), g.with_extension("rasmap")]
            .into_iter()
            .filter(|p| p.exists()),
    );
    let mut found = Inputs::new();
    while let Some(p) = todo.pop() {
        let key = p.strip_prefix(root).map_err(|e| e.to_string())?.to_owned();
        if found.contains_key(&key) {
            continue;
        }
        found.insert(key, read(&p, stop)?);
        for name in dependencies(&p).map_err(|e| format!("{}: {e}", p.display()))? {
            let relative = PathBuf::from(name.replace('\\', "/"));
            if relative.is_absolute()
                || relative.components().any(|c| {
                    matches!(
                        c,
                        std::path::Component::Prefix(_) | std::path::Component::RootDir
                    )
                })
            {
                return Err(format!(
                    "{} names an absolute path, {name}. Make a self-contained copy first.",
                    p.display()
                ));
            }
            let next = std::path::absolute(p.parent().unwrap().join(relative))
                .map_err(|e| e.to_string())?;
            if !next.starts_with(root)
                || next
                    .components()
                    .any(|c| c == std::path::Component::ParentDir)
            {
                return Err(format!(
                    "{} names a file outside the project: {name}. Make a self-contained copy first.",
                    p.display()
                ));
            }
            todo.push(next);
        }
    }
    Ok(found)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Proof {
    geometry: PathBuf,
    inputs: Inputs,
    plan_sha256: String,
    executable_sha256: String,
    output: Option<Fingerprint>,
    companion: Option<Fingerprint>,
    execution: Option<Fingerprint>,
}

impl Proof {
    pub(super) fn begin(plan: &Path, exe: &Path, stop: &AtomicBool) -> Result<Self, String> {
        let g = text(plan)?;
        Ok(Self {
            geometry: g.file_name().unwrap().into(),
            inputs: inputs(&g, stop)?,
            plan_sha256: read(plan, stop)?.sha256,
            executable_sha256: read(exe, stop)?.sha256,
            output: None,
            companion: None,
            execution: None,
        })
    }

    fn check(&self, g: &Path, stop: &AtomicBool) -> Result<bool, String> {
        if g.file_name() != Some(self.geometry.as_os_str()) {
            return Ok(false);
        }
        let now = inputs(g, stop)?;
        Ok(now.len() == self.inputs.len()
            && now
                .iter()
                .all(|(k, v)| self.inputs.get(k).is_some_and(|f| f.sha256 == v.sha256)))
    }

    pub(super) fn copied(&self, plan: &Path, copy: &Path, stop: &AtomicBool) -> Result<(), String> {
        let g = text(plan)?;
        let local = in_dir(copy, &g);
        if text(&in_dir(copy, plan))? != local
            || local.file_name() != Some(self.geometry.as_os_str())
        {
            return Err(CHANGED.into());
        }
        // The native copy normalises line endings in geometry text.
        for (name, original) in &self.inputs {
            let p = copy.join(name);
            if read(&p, stop)?.sha256 != original.sha256
                && !(p == local
                    && fs::read(&p).ok() == fs::read(&g).ok().map(super::outside::whole_lines))
            {
                return Err(format!("{CHANGED}: {}", name.display()));
            }
        }
        if !self.check(&g, stop)? {
            return Err(CHANGED.into());
        }
        Ok(())
    }
}

fn table_file(p: &Path) -> Result<tables::Catalog, String> {
    let catalog = tables::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    if catalog.kind != tables::Kind::Geometry || catalog.no_tables().is_some() {
        return Err(format!("{} has no geometry property tables.", p.display()));
    }
    Ok(catalog)
}

impl Proof {
    // Unlike .c##, which HEC-RAS can leave alone, .x## must come from this run.
    pub(super) fn clear_execution(&self, copy: &Path) -> Result<(), String> {
        let c = execution(&copy.join(&self.geometry));
        match fs::remove_file(&c) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(format!("{}: {e}", c.display()))
            }
            _ => Ok(()),
        }
    }

    pub(super) fn publish(
        mut self,
        plan: &Path,
        copy: &Path,
        to: &Path,
        stop: &AtomicBool,
    ) -> Result<Self, NotKept> {
        use NotKept::Useless;
        let later = |e| NotKept::NotYet(attempt::reason(e));
        attempt::inside(copy).map_err(later)?;
        attempt::way(to, DEEP).map_err(later)?;
        let g = text(plan).map_err(Useless)?;
        if read(plan, stop).map_err(Useless)?.sha256 != self.plan_sha256
            || !self.check(&g, stop).map_err(Useless)?
        {
            return Err(Useless(CHANGED.into()));
        }
        let local = in_dir(copy, &g);
        let source = hdf(&local);
        let save = |p: &Path| {
            let dest = in_dir(to, p);
            for file in [p, &dest, &dest.with_extension("part")] {
                if file.symlink_metadata().is_ok() {
                    attempt::inside(file).map_err(later)?;
                }
            }
            extras::take(p, &dest, true).map_err(later)?;
            read(&dest, stop).map_err(Useless)
        };
        table_file(&source).map_err(Useless)?;
        let x = execution(&local);
        if !x.metadata().is_ok_and(|m| m.is_file() && m.len() > 0) {
            return Err(Useless(format!(
                "HEC-RAS did not write a new {}.",
                x.display()
            )));
        }
        self.execution = Some(save(&x)?);
        let c = companion(&local);
        if c.is_file() {
            self.companion = Some(save(&c)?);
        }
        let output = save(&source)?;
        if self
            .inputs
            .get(&hdf(&self.geometry))
            .is_some_and(|f| f.sha256 == output.sha256 && f.same_date(&source))
        {
            return Err(Useless(
                "HEC-RAS left the old geometry file unchanged.".into(),
            ));
        }
        self.output = Some(output);
        Ok(self)
    }
}

/// One choice in the property tables panel. A date can rule out a match, never prove one.
#[derive(Clone, Debug)]
pub struct GeometryFile {
    pub path: PathBuf,
    pub description: String,
    pub messages: Option<String>,
    pub attempt: Option<String>,
    pub version: Option<String>,
    pub computed: Option<String>,
    pub changed: bool,
    proof: Option<Proof>,
}

impl GeometryFile {
    /// Full check on request. No record means no proof.
    pub fn matches(&self, plan: &Path, stop: &AtomicBool) -> Result<bool, String> {
        let Some(proof) = &self.proof else {
            return Ok(false);
        };
        let Some(out) = &proof.output else {
            return Ok(false);
        };
        let g = text(plan)?;
        if !proof.check(&g, stop)? || read(&self.path, stop)?.sha256 != out.sha256 {
            return Ok(false);
        }
        let Some(x) = &proof.execution else {
            return Ok(false);
        };
        let path = in_dir(self.path.parent().unwrap(), &execution(&g));
        if x.length == 0 || attempt::inside(&path).is_err() || read(&path, stop)?.sha256 != x.sha256
        {
            return Ok(false);
        }
        if let Some(f) = &proof.companion {
            let c = in_dir(self.path.parent().unwrap(), &companion(&g));
            return Ok(attempt::inside(&c).is_ok() && read(&c, stop)?.sha256 == f.sha256);
        }
        Ok(true)
    }
}

/// One snapshot for the list of plans. Each record is read once and each geometry opened once.
pub struct GeometryFiles {
    made: Vec<(super::NativeRun, Proof)>,
    cache: HashMap<PathBuf, Vec<GeometryFile>>,
}

impl GeometryFiles {
    pub fn new(runs_dir: &Path) -> Self {
        let folders = fs::read_dir(made_dir(runs_dir))
            .into_iter()
            .flatten()
            .flatten();
        let mut made: Vec<_> = folders
            .filter_map(|e| {
                attempt::way(&e.path(), DEEP).ok()?;
                runs::record(&e.path())
            })
            .filter(|r| r.task == Task::Geometry && r.status() == Status::Written)
            .filter_map(|mut r| {
                let proof = serde_json::from_value(r.extra.remove("geometry")?).ok()?;
                Some((r, proof))
            })
            .collect();
        made.sort_by_key(|(r, _)| std::cmp::Reverse(r.started_ms));
        Self {
            made,
            cache: HashMap::new(),
        }
    }

    /// Newest first, then the project's own file. An empty list means no tables.
    pub fn for_plan(&mut self, plan: &Path) -> Result<Vec<GeometryFile>, String> {
        let g = text(plan)?;
        if let Some(files) = self.cache.get(&g) {
            return Ok(files.clone());
        }
        let root = g.parent().unwrap();
        let mut files = Vec::new();
        for (run, proof) in &self.made {
            if g.file_name() != Some(proof.geometry.as_os_str()) {
                continue;
            }
            let path = in_dir(&run.folder, &hdf(&g));
            if !path.is_file() || attempt::inside(&path).is_err() {
                continue;
            }
            let Some(output) = &proof.output else {
                continue;
            };
            let changed = !output.same_date(&path)
                || proof
                    .execution
                    .as_ref()
                    .is_none_or(|x| !x.same_date(&in_dir(&run.folder, &execution(&g))))
                || proof
                    .companion
                    .as_ref()
                    .is_some_and(|f| !f.same_date(&in_dir(&run.folder, &companion(&g))))
                || [hdf(&g), companion(&g), g.with_extension("rasmap")]
                    .iter()
                    .any(|p| {
                        p.exists() && !proof.inputs.contains_key(Path::new(p.file_name().unwrap()))
                    })
                || proof.inputs.iter().any(|(name, f)| {
                    !name
                        .components()
                        .all(|c| matches!(c, std::path::Component::Normal(_)))
                        || !f.same_date(&root.join(name))
                });
            let state = if changed {
                "inputs or tables have changed"
            } else {
                "no change seen"
            };
            files.push(GeometryFile {
                description: format!("Made by HEC-RAS {} — {state} (by date only)", run.hec_ras),
                version: Some(run.hec_ras.clone()),
                computed: Some(crate::engine::stamp(run.started_ms / 1000)),
                attempt: run.attempt().map(String::from),
                messages: extras::messages(&path),
                proof: Some(proof.clone()),
                path,
                changed,
            });
        }
        let path = hdf(&g);
        if path.exists() {
            let cat = tables::open(&path).map_err(|e| e.to_string())?;
            if cat.no_tables().is_none() && cat.kind == tables::Kind::Geometry {
                let date = |p: &Path| p.metadata().and_then(|m| m.modified()).ok();
                let changed = date(&g).zip(date(&path)).is_some_and(|(a, b)| a > b);
                let state = if changed {
                    "geometry text is newer (by date only)"
                } else {
                    "by date only"
                };
                files.push(GeometryFile {
                    description: format!(
                        "As found — {state}. The file version does not say what made the tables."
                    ),
                    version: cat.version,
                    computed: cat
                        .computed
                        .or_else(|| cat.areas.into_iter().find_map(|a| a.computed)),
                    changed,
                    attempt: None,
                    messages: None,
                    proof: None,
                    path,
                });
            }
        }
        self.cache.insert(g, files.clone());
        Ok(files)
    }

    pub(super) fn stage(
        &mut self,
        order: &super::Order,
        plan: &Path,
        copy: &Path,
        stop: &AtomicBool,
        say: &dyn Fn(super::Said),
        native: Option<&str>,
    ) -> Result<Option<(PathBuf, serde_json::Value)>, String> {
        if self.made.is_empty() {
            return Ok(None);
        }
        let g = text(plan)?;
        if !self
            .made
            .iter()
            .any(|(_, p)| Some(p.geometry.as_os_str()) == g.file_name())
        {
            return Ok(None);
        }
        let Ok(files) = self.for_plan(plan) else {
            return Ok(None);
        };
        for file in files {
            let Some(proof) = &file.proof else { continue };
            if native.is_some_and(|version| file.version.as_deref() != Some(version))
                || !file.matches(plan, stop).unwrap_or(false)
            {
                if stop.load(Ordering::Relaxed) {
                    return Err(super::STOPPED.into());
                }
                continue;
            }
            if native.is_none() {
                let root = order.project.parent().ok_or("The project has no folder.")?;
                fs::create_dir(copy).map_err(|e| e.to_string())?;
                super::copy_project(order, root, copy, &|| stop.load(Ordering::Relaxed), say)?;
            }
            proof.copied(plan, copy, stop)?;
            let dest = in_dir(copy, &file.path);
            let install = |source: &Path, to: &Path, fingerprint: &Fingerprint| {
                fs::copy(source, to).map_err(|e| e.to_string())?;
                if read(to, stop)?.sha256 != fingerprint.sha256 {
                    return Err(CHANGED.to_owned());
                }
                Ok(())
            };
            install(&file.path, &dest, proof.output.as_ref().unwrap())?;
            for (name, fingerprint) in [
                (execution(&g), &proof.execution),
                (companion(&g), &proof.companion),
            ] {
                let Some(c) = fingerprint else {
                    if in_dir(copy, &name).exists() {
                        fs::remove_file(in_dir(copy, &name)).map_err(|e| e.to_string())?;
                    }
                    continue;
                };
                install(
                    &in_dir(file.path.parent().unwrap(), &name),
                    &in_dir(copy, &name),
                    c,
                )?;
            }
            table_file(&dest)?;
            let used = serde_json::json!({
                "attempt": file.attempt, "version": file.version, "computed": file.computed,
                "file": file.path.file_name().unwrap().to_string_lossy(),
                "output": proof.output, "companion": proof.companion, "execution": proof.execution,
            });
            return Ok(Some((in_dir(copy, plan), used)));
        }
        Ok(None)
    }
}

use super::*;
use crate::engine::recovery::{inside, replace, replace_bytes};
const LIMIT: u64 = 200_000_000;
const GONE: &str = "\nThe picture is no longer kept.";
const MANIFEST: &str = "snapshot.json";

#[derive(Serialize, Deserialize)]
struct Entry {
    number: u64,
    text: String,
    picture: Option<String>,
    facts: Value,
}
struct Size {
    text: u64,
    picture: u64,
}
pub struct Store {
    dir: PathBuf,
    writer: Option<fs::File>,
    tried: bool,
    next: u64,
    pub(super) limit: u64,
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = fs::File::create_new(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}
fn ensure(dir: &Path) -> io::Result<()> {
    match fs::create_dir(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    inside(dir)
}
#[cfg(test)]
thread_local!(pub(super) static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
fn read(path: &Path) -> io::Result<Vec<u8>> {
    #[cfg(test)]
    READS.set(READS.get() + 1);
    inside(path)?;
    if path.metadata()?.len() > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    fs::read(path)
}
fn entry(dir: &Path, n: u64) -> io::Result<Entry> {
    inside(dir)?;
    let e: Entry = serde_json::from_slice(&read(&dir.join(MANIFEST))?)?;
    if e.number != n {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(e)
}
fn paths(dir: &Path, n: u64) -> [PathBuf; 2] {
    [dir.join(format!("{n}.txt")), dir.join(format!("{n}.png"))]
}

impl Store {
    fn reader(project: &Path) -> Self {
        let key = project.file_name().unwrap_or_default().to_string_lossy();
        let root = project
            .parent()
            .unwrap_or(Path::new("."))
            .join("fast-unsteady-runs");
        let dir = root
            .join("snapshots")
            .join(digest(key.to_lowercase().as_bytes()));
        Self {
            dir,
            writer: None,
            tried: false,
            next: 1,
            limit: LIMIT,
        }
    }
    pub fn open(project: &Path) -> Self {
        let mut store = Self::reader(project);
        // Looking at a project must not leave even an empty runs directory.
        if store.dir.is_dir() {
            store.reserve();
        }
        store.next = store.state().0.unwrap_or(0).saturating_add(1);
        store
    }
    pub fn size(project: &Path) -> u64 {
        Self::reader(project)
            .index()
            .unwrap_or_default()
            .values()
            .map(|s| s.text + s.picture)
            .sum()
    }

    /// Only the listed pairs, never job records, locks or another project's history.
    pub fn copy_to(project: &Path, to: &Path) -> io::Result<()> {
        inside(to.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        inside(to)?;
        let source = Self::reader(project);
        let mut dest = Self::open(to);
        dest.reserve();
        dest.check()?;
        if !dest.index()?.is_empty() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        for n in source.index()?.keys().copied() {
            let record = source.get(n).map_err(io::Error::other)?;
            let src = source.dir.join(n.to_string());
            let folder = dest.dir.join(n.to_string());
            let [txt, png] = paths(&folder, n);
            dest.check()?;
            fs::create_dir(&folder)?;
            inside(&folder)?;
            if let Some(bytes) = record.png {
                write(&png, &bytes)?;
            }
            write(&txt, &read(&paths(&src, n)[0])?)?;
            write(&folder.join(MANIFEST), &read(&src.join(MANIFEST))?)?;
        }
        Ok(())
    }

    fn parents(&self) -> impl Iterator<Item = &Path> {
        self.dir
            .ancestors()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
    }
    fn reserve(&mut self) {
        if !self.tried {
            self.tried = true;
            self.writer = self.claim().ok();
        }
    }
    fn claim(&self) -> io::Result<fs::File> {
        for dir in self.parents() {
            ensure(dir)?;
        }
        let lock = self.dir.join("writer.lock");
        if lock.symlink_metadata().is_ok() {
            inside(&lock)?;
        }
        let f = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock)?;
        inside(&lock)?;
        f.try_lock()?;
        Ok(f)
    }
    fn check(&self) -> io::Result<()> {
        for dir in self.parents() {
            inside(dir)?;
        }
        inside(&self.dir.join("writer.lock"))?;
        self.writer
            .as_ref()
            .ok_or(io::ErrorKind::PermissionDenied)?
            .sync_all()
    }
    fn index(&self) -> io::Result<BTreeMap<u64, Size>> {
        for dir in self.parents() {
            inside(dir)?;
        }
        let mut entries = BTreeMap::new();
        for item in fs::read_dir(&self.dir)? {
            let item = item?;
            let dir = item.path();
            let Ok(n) = item.file_name().to_string_lossy().parse::<u64>() else {
                continue;
            };
            if dir != self.dir.join(n.to_string()) {
                continue;
            }
            let Ok(e) = entry(&dir, n) else { continue };
            let [text, png] = paths(&dir, n);
            if inside(&text).is_err() {
                continue;
            }
            let picture = if e.picture.is_some() {
                if inside(&png).is_err() {
                    continue;
                }
                png.metadata()?.len()
            } else {
                0
            };
            entries.insert(
                n,
                Size {
                    text: text.metadata()?.len() + dir.join(MANIFEST).metadata()?.len(),
                    picture,
                },
            );
        }
        Ok(entries)
    }
    pub fn original(&self, run: &str, plan: &str) -> Option<String> {
        for n in self.index().ok()?.keys() {
            let e = entry(&self.dir.join(n.to_string()), *n).ok()?;
            if e.facts["run"] == run
                && e.facts["plan"] == plan
                && let Some(hash) = e.facts["result_hash"].as_str()
            {
                return Some(hash.into());
            }
        }
        None
    }
    pub fn state(&self) -> (Option<u64>, usize) {
        let index = self.index().unwrap_or_default();
        (index.keys().next_back().copied(), index.len())
    }
    pub fn last_number(&self) -> u64 {
        self.next.saturating_sub(1)
    }
    pub fn problem(&self, folder: Option<&Path>, why: &str) -> io::Result<()> {
        self.check()?;
        let dir = folder.unwrap_or(&self.dir);
        let runs = self.dir.ancestors().nth(2).unwrap();
        if dir != self.dir {
            if dir.parent() != Some(runs) && dir.parent() != Some(runs.join("hec-ras").as_path()) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            inside(dir.parent().unwrap())?;
            inside(dir)?;
        }
        write(&dir.join(ERROR_FILE), format!("Snapshot: {why}").as_bytes())
    }
    pub(crate) fn problem_in(folder: &Path) -> Option<String> {
        let path = folder.join(ERROR_FILE);
        if path.metadata().ok()?.len() > 4096 {
            return None;
        }
        String::from_utf8(read(&path).ok()?)
            .ok()
            .filter(|s| s.starts_with("Snapshot: "))
    }
    pub fn number(&mut self) -> u64 {
        let n = self.next;
        self.next = self.next.saturating_add(1);
        n
    }
    pub fn list(&self, before: Option<u64>) -> Result<Reply, String> {
        let index = match self.index() {
            Ok(index) => index,
            Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            _ => return Err("The snapshot list could not be read.".into()),
        };
        let mut rows = index.range(..before.unwrap_or(u64::MAX)).rev();
        let mut items = vec![];
        for (&n, size) in rows.by_ref().take(20) {
            let e = entry(&self.dir.join(n.to_string()), n)
                .map_err(|_| "The snapshot list changed. Ask again.")?;
            items.push(json!({"number":n,"made":e.facts["made"],"plan":e.facts["plan"],"run":e.facts["run"],"outcome":e.facts["outcome"],"picture":size.picture>0}));
        }
        let left = rows.count();
        Ok(json!({"items":items,"left":left,"next_before":items.last().filter(|_|left>0).map(|v|&v["number"])}).into())
    }
    pub fn get(&self, n: u64) -> Result<Reply, String> {
        let dir = self.dir.join(n.to_string());
        let missing = "That snapshot is missing or changed.";
        for d in self.parents() {
            inside(d).map_err(|_| missing)?;
        }
        let e = entry(&dir, n).map_err(|_| missing)?;
        let [txt, png] = paths(&dir, n);
        let checked = |p: &Path, expected: String| {
            let b = read(p).map_err(|_| missing)?;
            (digest(&b) == expected).then_some(b).ok_or(missing)
        };
        let mut text = String::from_utf8(checked(&txt, e.text)?).map_err(|_| missing)?;
        let bytes = e.picture.map(|hash| checked(&png, hash)).transpose()?;
        if bytes.is_none() && !text.ends_with(GONE) {
            text.push_str(GONE);
        }
        Ok(Reply {
            value: json!({"number":n,"text":text,"facts":e.facts,"picture_file":bytes.as_ref().map(|_|png),"text_file":txt}),
            png: bytes,
        })
    }
    fn room(&self, need: u64) -> io::Result<()> {
        if need > self.limit {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let entries = self.index()?;
        let mut used = entries.values().map(|e| e.text + e.picture).sum::<u64>();
        for picture in [true, false] {
            for (&n, size) in &entries {
                if used + need <= self.limit {
                    return Ok(());
                }
                if picture && size.picture == 0 {
                    continue;
                }
                self.check()?;
                let dir = self.dir.join(n.to_string());
                let mut e = entry(&dir, n)?;
                let [txt, png] = paths(&dir, n);
                if picture {
                    if Some(digest(&read(&png)?)) != e.picture {
                        continue;
                    }
                    let mut text = read(&txt)?;
                    if digest(&text) != e.text {
                        continue;
                    }
                    text.extend_from_slice(GONE.as_bytes());
                    e.picture = None;
                    e.text = digest(&text);
                    replace_bytes(&txt, &text)?;
                    replace(&dir.join(MANIFEST), &e)?;
                    fs::remove_file(png)?;
                    used -= size.picture;
                } else {
                    if e.picture.is_some() || digest(&read(&txt)?) != e.text {
                        continue;
                    }
                    fs::remove_file(dir.join(MANIFEST))?;
                    fs::remove_file(txt)?;
                    let _ = fs::remove_dir(dir);
                    used -= size.text;
                }
            }
        }
        if used + need > self.limit {
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(())
    }
    pub fn save(&mut self, n: u64, text: &str, facts: &Value, png: &[u8]) -> Result<(), String> {
        self.reserve();
        let save = || -> io::Result<()> {
            self.check()?;
            let e = Entry {
                number: n,
                text: digest(text.as_bytes()),
                picture: Some(digest(png)),
                facts: facts.clone(),
            };
            let manifest = serde_json::to_vec_pretty(&e)?;
            self.room((manifest.len() + text.len() + png.len()) as u64)?;
            let stage = self.dir.join(format!(
                "{n}-{:016x}.part",
                getrandom::u64().map_err(|_| io::ErrorKind::Other)?
            ));
            self.check()?;
            fs::create_dir(&stage)?;
            let [txt, image] = paths(&stage, n);
            let publish = || {
                inside(&stage)?;
                write(&image, png)?;
                write(&txt, text.as_bytes())?;
                write(&stage.join(MANIFEST), &manifest)?;
                self.check()?;
                inside(&stage)?;
                fs::rename(&stage, self.dir.join(n.to_string()))
            };
            publish().inspect_err(|_| {
                if self.check().is_ok() && inside(&stage).is_ok() {
                    for p in [txt, image, stage.join(MANIFEST)] {
                        let _ = fs::remove_file(p);
                    }
                    let _ = fs::remove_dir(stage);
                }
            })
        };
        save().map_err(|e| {
            format!(
                "not saved — {}",
                clean(&self.dir, &crate::engine::recovery::reason(e))
            )
        })
    }
    pub fn load_jobs<T: serde::de::DeserializeOwned>(&self) -> Option<T> {
        for d in self.parents() {
            inside(d).ok()?;
        }
        serde_json::from_slice(&read(&self.dir.join("jobs.json")).ok()?).ok()
    }
    pub fn keep_jobs(&mut self, lists: &impl Serialize) -> io::Result<()> {
        self.reserve();
        self.check()?;
        let file = self.dir.join("jobs.json");
        if file.symlink_metadata().is_ok() {
            inside(&file)?;
            serde_json::from_slice::<Jobs>(&read(&file)?)?;
        }
        replace(&file, lists)
    }
}

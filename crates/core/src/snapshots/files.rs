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
#[derive(Clone, Copy)]
struct Size {
    text: u64,
    picture: u64,
}
pub struct Store {
    dir: PathBuf,
    writer: Option<fs::File>,
    entries: BTreeMap<u64, Size>,
    next: u64,
    reserved: Option<u64>,
    jobs_seen: Option<String>,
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
    let mut e: Entry = serde_json::from_slice(&read(&dir.join(MANIFEST))?)?;
    if e.number != n {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // Eviction replaces the text, removes the checked picture, then updates
    // the manifest. A stop between those steps must leave a readable record.
    let [txt, png] = paths(dir, n);
    if e.picture.is_some() && !png.try_exists()? {
        let bytes = read(&txt)?;
        if bytes
            .strip_suffix(GONE.as_bytes())
            .is_some_and(|original| digest(original) == e.text)
        {
            e.picture = None;
            e.text = digest(&bytes);
        }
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
            entries: BTreeMap::new(),
            next: 1,
            reserved: None,
            jobs_seen: None,
            limit: LIMIT,
        }
    }
    pub fn open(project: &Path) -> Self {
        let mut store = Self::reader(project);
        // Looking at a project must not leave even an empty runs directory.
        if store.dir.is_dir() {
            store.writer = store.claim().ok();
            let _ = store.scan();
        }
        store
    }
    pub fn size(project: &Path) -> u64 {
        let mut s = Self::reader(project);
        let _ = s.scan();
        s.used()
    }

    /// Only the listed pairs, never job records, locks or another project's history.
    pub fn copy_to(project: &Path, to: &Path) -> io::Result<()> {
        inside(to.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        inside(to)?;
        let mut source = Self::reader(project);
        source.scan()?;
        let mut dest = Self::open(to);
        let lock = dest.lock()?;
        if !dest.entries.is_empty() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        for n in source.entries.keys().copied() {
            let record = source.get(n).map_err(io::Error::other)?;
            let src = source.dir.join(n.to_string());
            let folder = dest.dir.join(n.to_string());
            let [txt, png] = paths(&folder, n);
            dest.check(&lock)?;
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
    // Holding a handle below the project prevents renaming it on Windows.
    // Reserve the local window here and take the shared file lock only for writes.
    fn claim(&self) -> io::Result<fs::File> {
        let key = digest(
            self.dir
                .canonicalize()?
                .to_string_lossy()
                .to_lowercase()
                .as_bytes(),
        );
        let path = std::env::temp_dir().join(format!("snapshot-{key}.lock"));
        let f = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        f.try_lock()?;
        Ok(f)
    }
    fn reserve(&mut self) -> io::Result<()> {
        for dir in self.parents() {
            ensure(dir)?;
        }
        if self.writer.is_none() {
            let writer = self.claim()?;
            self.scan()?;
            self.writer = Some(writer);
        }
        Ok(())
    }
    fn lock(&mut self) -> io::Result<fs::File> {
        self.reserve()?;
        for dir in self.parents() {
            inside(dir)?;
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
        f.lock()?;
        Ok(f)
    }
    fn check(&self, lock: &fs::File) -> io::Result<()> {
        for dir in self.parents() {
            inside(dir)?;
        }
        inside(&self.dir.join("writer.lock"))?;
        lock.sync_all()
    }
    fn scan(&mut self) -> io::Result<()> {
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
            self.next = self.next.max(n.saturating_add(1));
            if let Some(&size) = self.entries.get(&n) {
                entries.insert(n, size);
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
        self.entries = entries;
        Ok(())
    }
    fn used(&self) -> u64 {
        self.entries.values().map(|s| s.text + s.picture).sum()
    }
    pub fn state(&self) -> (Option<u64>, usize) {
        (self.entries.keys().next_back().copied(), self.entries.len())
    }
    pub fn last_number(&self) -> u64 {
        self.next.saturating_sub(1)
    }
    pub fn problem(&self, folder: Option<&Path>, why: &str) -> io::Result<()> {
        let dir = folder.ok_or(io::ErrorKind::NotFound)?;
        let runs = self.dir.ancestors().nth(2).unwrap();
        if dir.parent() != Some(runs) && dir.parent() != Some(runs.join("hec-ras").as_path()) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        inside(runs)?;
        inside(dir.parent().unwrap())?;
        inside(dir)?;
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
    pub fn abandon(&mut self) {
        if let Some(n) = self.reserved.take()
            && self.parents().all(|d| inside(d).is_ok())
        {
            // Only an empty reservation can be removed.
            let _ = fs::remove_dir(self.dir.join(n.to_string()));
        }
    }
    pub fn number(&mut self) -> Option<u64> {
        self.reserve().ok()?;
        loop {
            let n = self.next;
            self.next = n.checked_add(1)?;
            match fs::create_dir(self.dir.join(n.to_string())) {
                Ok(()) => {
                    self.reserved = Some(n);
                    return Some(n);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => return None,
            }
        }
    }
    pub fn list(&mut self, before: Option<u64>) -> Result<Reply, String> {
        match self.scan() {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.entries.clear(),
            Err(_) => return Err("The snapshot list could not be read.".into()),
        }
        let mut rows = self.entries.range(..before.unwrap_or(u64::MAX)).rev();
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
        let mut raw = read(&txt).map_err(|_| missing)?;
        if digest(&raw) != e.text {
            raw = raw
                .strip_suffix(GONE.as_bytes())
                .filter(|b| digest(b) == e.text)
                .ok_or(missing)?
                .to_vec();
        }
        let mut text = String::from_utf8(raw).map_err(|_| missing)?;
        let bytes = e.picture.map(|hash| checked(&png, hash)).transpose()?;
        if bytes.is_none() && !text.ends_with(GONE) {
            text.push_str(GONE);
        }
        Ok(Reply {
            value: json!({"number":n,"text":text,"facts":e.facts,"picture_file":bytes.as_ref().map(|_|png),"text_file":txt}),
            png: bytes,
        })
    }
    fn room(&mut self, lock: &fs::File, need: u64) -> io::Result<()> {
        let mut used = self.used();
        if used + need <= self.limit {
            return Ok(());
        }
        let full = || io::Error::other("There is no room in this project's snapshot history.");
        if need > self.limit {
            return Err(full());
        }
        // A folder may have been removed or another computer may have
        // made room since the last list. Recheck before deleting anything.
        self.entries.clear();
        self.scan()?;
        used = self.used();
        let numbers: Vec<_> = self.entries.keys().copied().collect();
        for picture in [true, false] {
            for &n in &numbers {
                if used + need <= self.limit {
                    return Ok(());
                }
                let size = &self.entries[&n];
                if picture && size.picture == 0 {
                    continue;
                }
                self.check(lock)?;
                let dir = self.dir.join(n.to_string());
                let mut e = entry(&dir, n)?;
                let [txt, png] = paths(&dir, n);
                let mut text = read(&txt)?;
                let interrupted = text
                    .strip_suffix(GONE.as_bytes())
                    .is_some_and(|b| digest(b) == e.text);
                if digest(&text) != e.text && !interrupted {
                    continue;
                }
                if picture {
                    if Some(digest(&read(&png)?)) != e.picture {
                        continue;
                    }
                    if !interrupted {
                        text.extend_from_slice(GONE.as_bytes());
                        replace_bytes(&txt, &text)?;
                    }
                    fs::remove_file(png)?;
                    e.picture = None;
                    e.text = digest(&text);
                    replace(&dir.join(MANIFEST), &e)?;
                    let kept = text.len() as u64 + dir.join(MANIFEST).metadata()?.len();
                    used = used - size.picture - size.text + kept;
                    self.entries.insert(
                        n,
                        Size {
                            text: kept,
                            picture: 0,
                        },
                    );
                } else if e.picture.is_none() {
                    fs::remove_file(dir.join(MANIFEST))?;
                    fs::remove_file(txt)?;
                    let _ = fs::remove_dir(dir);
                    used -= size.text;
                    self.entries.remove(&n);
                }
            }
        }
        if used + need > self.limit {
            Err(full())
        } else {
            Ok(())
        }
    }
    pub fn save(&mut self, n: u64, text: &str, facts: &Value, png: &[u8]) -> Result<(), String> {
        let mut save = || -> io::Result<()> {
            let lock = self.lock()?;
            let e = Entry {
                number: n,
                text: digest(text.as_bytes()),
                picture: Some(digest(png)),
                facts: facts.clone(),
            };
            let manifest = serde_json::to_vec_pretty(&e)?;
            let size = Size {
                text: (manifest.len() + text.len()) as u64,
                picture: png.len() as u64,
            };
            self.room(&lock, size.text + size.picture)?;
            self.check(&lock)?;
            let dir = self.dir.join(n.to_string());
            if self.reserved.take() != Some(n) {
                fs::create_dir(&dir)?;
            }
            inside(&dir)?;
            let [txt, image] = paths(&dir, n);
            // The manifest publishes the pair. Never remove a file that
            // was already in this directory when a write failed.
            let mut created = vec![];
            let publish = || {
                for (path, bytes) in [
                    (image, png),
                    (txt, text.as_bytes()),
                    (dir.join(MANIFEST), &manifest),
                ] {
                    self.check(&lock)?;
                    inside(&dir)?;
                    let mut file = fs::File::create_new(&path)?;
                    created.push(path);
                    file.write_all(bytes)?;
                    file.sync_all()?;
                }
                Ok(())
            };
            publish().inspect_err(|_: &io::Error| {
                if self.check(&lock).is_ok() && inside(&dir).is_ok() {
                    for p in created {
                        let _ = fs::remove_file(p);
                    }
                    let _ = fs::remove_dir(dir);
                }
            })?;
            self.entries.insert(n, size);
            self.next = self.next.max(n.saturating_add(1));
            Ok(())
        };
        save().map_err(|e| {
            self.abandon();
            format!(
                "not saved — {}",
                clean(&self.dir, &crate::engine::recovery::reason(e))
            )
        })
    }
    pub fn load_jobs<T: serde::de::DeserializeOwned>(&mut self) -> Option<T> {
        self.writer.as_ref()?;
        for d in self.parents() {
            inside(d).ok()?;
        }
        let bytes = read(&self.dir.join("jobs.json")).ok()?;
        let jobs = serde_json::from_slice(&bytes).ok()?;
        self.jobs_seen = Some(digest(&bytes));
        Some(jobs)
    }
    pub fn inherited_jobs(&mut self) -> Option<Jobs> {
        if self.jobs_seen.is_some() || !self.dir.is_dir() {
            return None;
        }
        self.reserve().ok()?;
        self.load_jobs()
    }
    pub fn keep_jobs(&mut self, lists: &impl Serialize) -> io::Result<()> {
        let lock = self.lock()?;
        self.check(&lock)?;
        let file = self.dir.join("jobs.json");
        if file.symlink_metadata().is_ok() {
            inside(&file)?;
            let bytes = read(&file)?;
            let other: Jobs = serde_json::from_slice(&bytes)?;
            if !other.pending().is_empty() && self.jobs_seen.as_ref() != Some(&digest(&bytes)) {
                return Err(io::Error::other("Another list of runs is still open."));
            }
        }
        let data = serde_json::to_vec_pretty(lists)?;
        replace_bytes(&file, &data)?;
        self.jobs_seen = Some(digest(&data));
        Ok(())
    }
}

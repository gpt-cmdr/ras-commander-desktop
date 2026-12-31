//! A record travels with the project. Only the local note can authorize a process check.
use super::*;
use std::fs;
#[cfg(windows)]
mod windows;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(super) struct Identity {
    pub pid: u32,
    pub created: u64,
    pub program: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Note {
    folder: PathBuf,
    project: PathBuf,
    program: PathBuf,
    partial: PathBuf,
    computer: String,
    plan: String,
    input: PathBuf,
    arguments: Vec<String>,
    identity: Option<Identity>,
}

fn lock(path: &Path) -> Result<Arc<fs::File>, std::fs::TryLockError> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .map_err(fs::TryLockError::Error)?;
    file.try_lock()?;
    Ok(Arc::new(file))
}

fn claim(r: &mut Record, path: &Path) -> Option<()> {
    match lock(path) {
        Ok(file) => {
            r.owner = Some(file);
            Some(())
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            r.other_window = true;
            r.message = Some(
                "This run is open in another window. Reload here after that window closes.".into(),
            );
            None
        }
        Err(std::fs::TryLockError::Error(e)) => {
            r.unsaved = Some(reason(e));
            None
        }
    }
}

pub(super) fn settle(r: &mut Record, notes: &Path) {
    if !r.unresolved() || r.other_window {
        return;
    }
    let mut can_write = true;
    if let Some(path) = note_path(r, notes)
        && (path.exists() || path.with_extension("lock").exists())
    {
        can_write = claim(r, &path).is_some();
        if r.other_window {
            return;
        }
    }
    let file = r.folder.join("run.json");
    let current = fs::read(file)
        .ok()
        .and_then(|data| serde_json::from_slice::<Record>(&data).ok());
    let readable = current.is_some();
    if let Some(mut current) = current {
        if current.extra.get("attempt") != r.extra.get("attempt")
            || !matches!(
                current.status,
                Status::Running | Status::Starting | Status::Unknown
            )
        {
            r.unsaved = Some("The run changed. Reload to see how it ended.".into());
            r.owner = None;
            return;
        }
        current.folder = r.folder.clone();
        current.owner = r.owner.take();
        *r = current;
    }
    unknown(r);
    r.extra.insert("ended".into(), json!(true));
    r.extra.insert(
        "settled_by_person_unix".into(),
        json!(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        ),
    );
    r.message = Some("You confirmed that this run has stopped. How it ended isn't known.".into());
    let saved = if !can_write {
        Err("The run could not be reserved in your settings.".into())
    } else if readable {
        save(r)
    } else {
        Err("The record could not be read again.".into())
    };
    if let Err(why) = saved {
        r.unsaved = Some(format!(
            "The plan is free to run for this session only. {why}"
        ));
    }
    r.owner = None;
}

#[cfg(windows)]
fn restore_log(folder: &Path) -> (String, Option<String>) {
    let source = folder.join("engine.stderr");
    let input = match fs::File::open(&source) {
        Ok(input) => input,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Default::default(),
        Err(_) => {
            return (
                String::new(),
                Some("The solver's log could not be read.".into()),
            );
        }
    };
    let temp = folder.join("engine.log.recovering");
    let file = fs::File::create_new(&temp);
    let made = file.is_ok();
    let (end, mut error) = listen(input, file, |_| {});
    if error.is_none()
        && let Err(e) = fs::rename(&temp, folder.join("engine.log"))
    {
        error = Some(format!(
            "The solver's log could not be saved. {}",
            reason(e)
        ));
    }
    if made && error.is_some() {
        let _ = fs::remove_file(temp);
    }
    (end, error)
}

pub(super) fn inside(dir: &Path) -> std::io::Result<()> {
    let real = dir.canonicalize()?;
    let parent = dir
        .parent()
        .ok_or(std::io::ErrorKind::InvalidInput)?
        .canonicalize()?;
    let entry = fs::symlink_metadata(dir)?;
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        entry.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let linked = entry.is_symlink();
    if real.parent() != Some(&parent) || linked {
        return Err(std::io::Error::other(format!(
            "{} leads to another folder",
            dir.display()
        )));
    }
    Ok(())
}

pub(super) fn reason(e: std::io::Error) -> String {
    use std::io::ErrorKind;
    match e.kind() {
        ErrorKind::PermissionDenied => {
            "Access was denied. Check that you can write to the folder.".into()
        }
        ErrorKind::StorageFull => "The drive is full.".into(),
        _ => e
            .to_string()
            .split(" (os error")
            .next()
            .unwrap_or_default()
            .to_owned(),
    }
}
pub(super) fn replace(path: &Path, data: &impl Serialize) -> std::io::Result<()> {
    let part = path.with_extension(format!(
        "{:032x}.part",
        random().map_err(|e| std::io::Error::other(e.to_string()))?
    ));
    let bytes = serde_json::to_vec_pretty(data)?;
    let mut file = fs::File::create_new(&part)?;
    let result = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    result
        .and_then(|_| fs::rename(&part, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(part);
        })
}

pub(super) fn note_path(r: &Record, notes: &Path) -> Option<PathBuf> {
    let key = r.extra.get("attempt")?.as_str()?;
    (!notes.as_os_str().is_empty() && key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| notes.join(key))
}

pub(super) fn begin(req: &Request, r: &mut Record) -> Result<PathBuf, String> {
    let program = req
        .engine
        .exe
        .canonicalize()
        .map_err(|e| format!("could not start {}: {e}", req.engine.exe.display()))?;
    #[cfg(windows)]
    let computer = windows::host().ok_or("The computer's name could not be read.")?;
    #[cfg(not(windows))]
    let computer = std::env::var("HOSTNAME").unwrap_or_default();
    r.extra.insert("computer".into(), json!(computer));
    r.extra.insert("program".into(), json!(program));
    let key = random().map_err(|e| e.to_string())?;
    r.extra
        .insert("attempt".into(), json!(format!("{key:032x}")));
    let path = note_path(r, &req.notes).ok_or("The settings folder is unavailable.")?;
    fs::create_dir_all(&req.notes).map_err(reason)?;
    r.owner =
        Some(lock(&path).map_err(|_| "The program could not reserve this run in your settings.")?);
    let write = || -> std::io::Result<()> {
        let folder = r.folder.canonicalize()?;
        let note = Note {
            project: folder
                .parent()
                .and_then(Path::parent)
                .ok_or(std::io::ErrorKind::InvalidInput)?
                .into(),
            folder,
            program,
            partial: r.folder.join(PARTIAL),
            computer,
            plan: r.plan.clone(),
            input: r.input.clone(),
            arguments: r.arguments.clone(),
            identity: None,
        };
        replace(&path, &note)
    };
    write().map_err(|e| {
        format!(
            "This run could not be noted in your settings. {}",
            reason(e)
        )
    })?;
    r.status = Status::Starting;
    save(r).inspect_err(|_| {
        let _ = fs::remove_file(&path);
    })?;
    Ok(path)
}

#[cfg(windows)]
pub(super) fn remember(r: &mut Record, path: &Path, id: Identity) -> Result<(), String> {
    let mut note: Note = fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or("The local record could not be read.")?;
    r.extra.insert("pid".into(), json!(id.pid));
    r.extra.insert("created".into(), json!(id.created));
    r.extra.insert("program".into(), json!(id.program));
    r.status = Status::Running;
    note.identity = Some(id);
    replace(path, &note).map_err(reason)?;
    save(r)
}

pub(super) fn finish(r: &mut Record, notes: &Path) {
    if let Err(e) = save(r) {
        r.unsaved = both(r.unsaved.take(), Some(e));
    } else {
        if let Some(path) = note_path(r, notes)
            && let Err(e) = fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            r.unsaved = both(
                r.unsaved.take(),
                Some(format!(
                    "The note in your settings could not be removed. {}",
                    reason(e)
                )),
            );
        }
        if let Some(path) = note_path(r, notes)
            && r.owner.is_some()
        {
            let _ = fs::remove_file(path.with_extension("lock"));
        }
        if r.status == Status::Unknown {
            return;
        }
        for name in ["report.json", "engine.stderr"] {
            if name == "engine.stderr" && r.unsaved.is_some() {
                continue;
            }
            let _ = fs::remove_file(r.folder.join(name));
        }
    }
}

const UNKNOWN: &str = "The program ended while this was running. How it ended isn't known.";
pub(super) fn unknown(r: &mut Record) {
    r.status = Status::Unknown;
    r.wall_seconds = None;
    r.message = Some(UNKNOWN.into());
    r.output = None;
    r.exit_code = None;
}

#[cfg(windows)]
enum EndState {
    Gone,
    Live,
    Exited(i32, bool),
}

#[cfg(windows)]
#[derive(Default)]
pub(super) struct Search(std::sync::OnceLock<Option<Vec<windows::Candidate>>>);

#[cfg(windows)]
impl Search {
    pub(super) fn recover(
        &self,
        r: &mut Record,
        notes: &Path,
        cancel: Option<&Control>,
    ) -> Option<()> {
        let starting = r.status == Status::Starting;
        unknown(r);
        r.message = Some(
            "The program cannot tell whether this run is still going. How it ended isn't known here.".into(),
        );
        let host = windows::host()?;
        let other = r.extra.get("computer")?.as_str()?;
        if !other.eq_ignore_ascii_case(&host) {
            r.message = Some(format!(
                "This run started on {other}. How it ended isn't known."
            ));
            return None;
        }
        let path = note_path(r, notes)?;
        let note: Note = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
        let dir = r.folder.parent()?;
        inside(dir).ok()?;
        inside(&r.folder).ok()?;
        if note.folder != r.folder.canonicalize().ok()?
            || note.project != dir.parent()?.canonicalize().ok()?
        {
            r.extra.insert("ended".into(), json!(true));
            r.message = Some(
                "This run started in another copy of this project. How it ended isn't known here."
                    .into(),
            );
            return None;
        }
        if r.owner.is_none() {
            claim(r, &path)?;
            // The first window may have finished between reading the record and acquiring the lock.
            if !path.is_file() {
                r.message = Some("This run changed. Reload to see how it ended.".into());
                return None;
            }
        }
        if note.computer != host
            || note.plan != r.plan
            || note.input != r.input
            || note.arguments != r.arguments
        {
            return None;
        }
        let id = if starting {
            if r.extra.contains_key("pid") || r.extra.get("program")? != &json!(note.program) {
                return None;
            }
            match note.identity {
                Some(id) => Some(id),
                None => windows::find(self.0.get_or_init(windows::scan).as_ref()?, &note).ok()?,
            }
        } else {
            let id = note.identity?;
            if r.extra.get("pid")? != id.pid
                || r.extra.get("created")? != id.created
                || r.extra.get("program")? != &json!(id.program)
            {
                return None;
            }
            Some(id)
        };
        let end = match &id {
            Some(id) => windows::watch(id, cancel).ok()?,
            None => EndState::Gone,
        };
        let stopped = match end {
            EndState::Live => {
                if starting && let Err(why) = remember(r, &path, id?) {
                    r.unsaved = Some(why);
                }
                r.status = Status::Running;
                r.message = None;
                return Some(());
            }
            EndState::Exited(code, stopped) => {
                r.exit_code = Some(code);
                stopped
            }
            EndState::Gone => false,
        };
        r.wall_seconds = r.exit_code.map(|_| elapsed(r).as_secs_f64());
        inside(r.folder.parent()?).ok()?;
        inside(&r.folder).ok()?;
        let (tail, problem) = restore_log(&r.folder);
        r.unsaved = both(r.unsaved.take(), problem);
        if let Err(why) = judge(r, stopped, &tail, true) {
            r.unsaved = Some(why);
            return None;
        }
        r.extra.insert("ended".into(), json!(true));
        finish(r, notes);
        Some(())
    }
}

#[cfg(windows)]
pub(super) fn elapsed(r: &Record) -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .saturating_sub(Duration::from_secs(r.started_unix))
}

pub(super) fn read_report(dir: &Path) -> Value {
    fs::read(dir.join("report.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

#[cfg(windows)]
pub(super) use windows::identify;

fn random() -> Result<u128, getrandom::Error> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)?;
    Ok(u128::from_le_bytes(bytes))
}

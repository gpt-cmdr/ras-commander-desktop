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
            r.message =
                Some("This run is in another window and will appear here when it closes.".into());
            None
        }
        Err(std::fs::TryLockError::Error(e)) => {
            r.unsaved = Some(reason(e));
            None
        }
    }
}

// Read the latest record under the lock. Never carry an old decision across attempts.
fn current(r: &mut Record) -> Option<()> {
    let Some(mut disk) = read_record(&r.folder).filter(|disk| disk.same_attempt(r)) else {
        r.unsaved = Some("The run changed. Press F5 to see how it ended.".into());
        return None;
    };
    if !matches!(disk.status, Status::Running | Status::Starting) {
        *r = disk;
        return None;
    }
    disk.owner = r.owner.take();
    *r = disk;
    Some(())
}

pub(super) fn refresh(r: &mut Record, notes: &Path, manual: bool) {
    if let Some(path) = note_path(r, notes)
        && (path.exists() || path.with_extension("lock").exists())
        && claim(r, &path).is_none()
    {
        return;
    }
    if current(r).is_some() {
        #[cfg(windows)]
        Search::default().check(r, notes, None, manual);
        #[cfg(not(windows))]
        {
            unknown(r);
            if manual {
                conclude(r, Path::new(""), false, true);
            }
        }
    }
    if r.status != Status::Running {
        r.owner = None;
    }
}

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
    let temp = folder.join(format!(
        "engine.log.{:032x}.recovering",
        random().unwrap_or_default()
    ));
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

pub(crate) fn inside(dir: &Path) -> std::io::Result<()> {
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

pub(crate) fn reason(e: std::io::Error) -> String {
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
pub(crate) fn replace(path: &Path, data: &impl Serialize) -> std::io::Result<()> {
    replace_bytes(path, &serde_json::to_vec_pretty(data)?)
}

pub(crate) fn replace_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let part = path.with_extension(format!(
        "{:032x}.part",
        random().map_err(|e| std::io::Error::other(e.to_string()))?
    ));
    let mut file = fs::File::create_new(&part)?;
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    result
        .and_then(|_| fs::rename(&part, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(part);
        })
}

// Only local recovery notes identify a solver left running when its window closed.
#[cfg(windows)]
pub(crate) fn other_solver(notes: &Path) -> bool {
    let Some(host) = windows::host() else {
        return false;
    };
    fs::read_dir(notes)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let key = entry.file_name();
            let key = key.to_string_lossy();
            key.len() == 32
                && key.bytes().all(|b| b.is_ascii_hexdigit())
                && fs::read(entry.path())
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Note>(&b).ok())
                    .filter(|note| note.computer == host)
                    .and_then(|note| note.identity)
                    .is_some_and(|id| identify(id.pid).as_ref() == Some(&id))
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
        r.owner = None;
        let _ = fs::remove_file(path.with_extension("lock"));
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
        let why = if r.extra.contains_key("settled_by_person_unix") {
            format!("The plan is free to run for this session only. {e}")
        } else {
            e
        };
        r.unsaved = both(r.unsaved.take(), Some(why));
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
            r.owner = None;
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
    clear_result(r, UNKNOWN);
}
#[cfg(windows)]
fn unconfirmed(r: &mut Record) {
    clear_result(
        r,
        "The program cannot tell whether this run is still going. How it ended isn't known here.",
    );
}
fn clear_result(r: &mut Record, message: &str) {
    r.status = Status::Unknown;
    r.wall_seconds = None;
    r.message = Some(message.into());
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
    pub(super) fn recover(&self, r: &mut Record, notes: &Path, cancel: Option<&Control>) {
        self.check(r, notes, cancel, false);
    }
    fn check(&self, r: &mut Record, notes: &Path, cancel: Option<&Control>, manual: bool) {
        if let Some(stopped) = self.observe(r, notes, cancel) {
            conclude(r, notes, stopped, manual);
        } else if manual && r.status == Status::Running {
            r.message = Some("This solver is still running.".into());
        } else if manual && r.unresolved() && !r.other_window {
            let local = r.owner.is_some()
                && note_path(r, notes)
                    .and_then(|p| fs::read(p).ok())
                    .and_then(|b| serde_json::from_slice::<Note>(&b).ok())
                    .is_some_and(|note| Some(note.folder) == r.folder.canonicalize().ok());
            conclude(r, if local { notes } else { Path::new("") }, false, true);
        }
        if r.status != Status::Running {
            r.owner = None;
        }
    }

    fn observe(&self, r: &mut Record, notes: &Path, cancel: Option<&Control>) -> Option<bool> {
        let mut starting = r.status == Status::Starting;
        unconfirmed(r);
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
            current(r)?;
            starting = r.status == Status::Starting;
            unconfirmed(r);
        }

        if !r
            .extra
            .get("computer")?
            .as_str()?
            .eq_ignore_ascii_case(&host)
            || note.computer != host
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
                return None;
            }
            EndState::Exited(code, stopped) => {
                r.exit_code = Some(code);
                stopped
            }
            EndState::Gone => false,
        };

        Some(stopped)
    }
}

fn conclude(r: &mut Record, notes: &Path, stopped: bool, manual: bool) {
    #[cfg(windows)]
    {
        r.wall_seconds = r.exit_code.map(|_| elapsed(r).as_secs_f64());
    }
    let Some(parent) = r.folder.parent() else {
        return;
    };
    if let Err(e) = inside(parent).and_then(|_| inside(&r.folder)) {
        r.unsaved = Some(reason(e));
        return;
    }
    let (tail, problem) = restore_log(&r.folder);
    r.unsaved = both(r.unsaved.take(), problem);
    if let Err(why) = judge(r, stopped, &tail, true) {
        r.unsaved = Some(why);
        return;
    }
    r.extra.insert("ended".into(), json!(true));
    if manual && r.status == Status::Unknown {
        r.extra.insert(
            "settled_by_person_unix".into(),
            json!(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
            ),
        );
        r.message =
            Some("You confirmed that this run has stopped. How it ended isn't known.".into());
    }
    finish(r, notes);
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

//! Finds a run of the solver again after its window was ended by force.
use super::*;
use crate::attempt::{self, Identity, lock, random, reason, replace, save, way};
#[cfg(windows)]
use crate::attempt::{EndState, find, watch};
use std::fs;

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

fn claim(r: &mut Record, path: &Path) -> Option<()> {
    match lock(path) {
        Ok(file) => {
            r.owner = Some(file);
            Some(())
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            r.other_window = true;
            r.message = Some(attempt::OTHER_WINDOW.into());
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

// Only local recovery notes identify a solver left running when its window closed.
#[cfg(windows)]
pub(crate) fn other_solver(notes: &Path) -> bool {
    let Some(host) = attempt::host() else {
        return false;
    };
    let read = |entry: fs::DirEntry| {
        let place = attempt::note_path(entry.file_name().to_str()?, notes)?;
        serde_json::from_slice::<Note>(&fs::read(place).ok()?).ok()
    };
    let notes = fs::read_dir(notes).into_iter().flatten().flatten();
    notes
        .filter_map(read)
        .filter(|note| note.computer == host)
        .filter_map(|note| note.identity)
        .any(|id| attempt::identify(id.pid).as_ref() == Some(&id))
}

pub(super) fn note_path(r: &Record, notes: &Path) -> Option<PathBuf> {
    attempt::note_path(r.extra.get("attempt")?.as_str()?, notes)
}

pub(super) fn begin(req: &Request, r: &mut Record) -> Result<PathBuf, String> {
    let program = req
        .engine
        .exe
        .canonicalize()
        .map_err(|e| format!("could not start {}: {e}", req.engine.exe.display()))?;
    let computer = attempt::host().ok_or(attempt::NO_HOST)?;
    r.extra.insert("computer".into(), json!(computer));
    r.extra.insert("program".into(), json!(program));
    r.extra.insert("attempt".into(), json!(attempt::new_key()?));
    let path = note_path(r, &req.notes).ok_or(attempt::NO_NOTES)?;
    fs::create_dir_all(&req.notes).map_err(reason)?;
    r.owner = Some(lock(&path).map_err(|_| attempt::NO_LOCK)?);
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
    write().map_err(attempt::not_noted)?;
    r.status = Status::Starting;
    save(&r.folder, 2, r).inspect_err(|_| {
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
    save(&r.folder, 2, r)
}

pub(super) fn finish(r: &mut Record, notes: &Path) {
    if let Err(e) = save(&r.folder, 2, r) {
        let why = if r.extra.contains_key("settled_by_person_unix") {
            attempt::this_session_only(&e)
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

pub(super) fn unknown(r: &mut Record) {
    clear_result(r, attempt::UNKNOWN);
}
#[cfg(windows)]
fn unconfirmed(r: &mut Record) {
    clear_result(r, attempt::UNCONFIRMED);
}
fn clear_result(r: &mut Record, message: &str) {
    r.status = Status::Unknown;
    r.wall_seconds = None;
    r.message = Some(message.into());
    r.output = None;
    r.exit_code = None;
}

#[cfg(windows)]
#[derive(Default)]
pub(super) struct Search(std::sync::OnceLock<Option<Vec<attempt::Candidate>>>);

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
        let host = attempt::host()?;
        let other = r.extra.get("computer")?.as_str()?;
        if !other.eq_ignore_ascii_case(&host) {
            r.message = Some(attempt::elsewhere(other));
            return None;
        }
        let path = note_path(r, notes)?;
        let note: Note = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
        let dir = r.folder.parent()?;
        way(&r.folder, 2).ok()?;
        if note.folder != r.folder.canonicalize().ok()?
            || note.project != dir.parent()?.canonicalize().ok()?
        {
            r.extra.insert("ended".into(), json!(true));
            r.message = Some(attempt::OTHER_COPY.into());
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
                None => {
                    let list = self.0.get_or_init(|| attempt::scan(PARTIAL)).as_ref()?;
                    let path = note.partial.to_str()?;
                    let marks = [format!(" --out \"{path}\" "), format!(" --out {path} ")];
                    find(list, &marks, Some(&note.program)).ok()?
                }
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
            Some(id) => watch(id, cancel).ok()?,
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
    if let Err(e) = way(&r.folder, 2) {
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
        r.message = Some(attempt::SETTLED.into());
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

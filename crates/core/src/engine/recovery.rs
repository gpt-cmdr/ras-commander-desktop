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
pub(super) fn inside(dir: &Path) -> std::io::Result<()> {
    let real = dir.canonicalize()?;
    let parent = dir
        .parent()
        .ok_or(std::io::ErrorKind::InvalidInput)?
        .canonicalize()?;
    if real.parent() != Some(&parent)
        || real.file_name() != dir.file_name()
        || fs::symlink_metadata(dir)?.is_symlink()
    {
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
    let result = file.write_all(&bytes);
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
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(&req.notes)?;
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
        if r.status == Status::Unknown {
            return;
        }
        for name in ["report.json", "engine.stderr"] {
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
        cancel: Option<&AtomicBool>,
    ) -> Option<()> {
        let starting = r.status == Status::Starting;
        unknown(r);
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
        if note.computer != host
            || note.folder != r.folder.canonicalize().ok()?
            || note.project != dir.parent()?.canonicalize().ok()?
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
        if let Err(why) = judge(r, stopped, "", true) {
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

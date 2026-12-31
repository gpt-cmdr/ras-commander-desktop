use super::*;
use winsafe::{HPROCESS, co};

pub(super) fn host() -> Option<String> {
    winsafe::GetComputerName().ok()
}

fn open(pid: u32) -> Result<winsafe::guard::CloseHandleGuard<HPROCESS>, co::ERROR> {
    HPROCESS::OpenProcess(
        co::PROCESS::QUERY_LIMITED_INFORMATION | co::PROCESS::SYNCHRONIZE,
        false,
        pid,
    )
}

fn identity(p: &HPROCESS, pid: u32) -> Result<Identity, co::ERROR> {
    Ok(Identity {
        pid,
        created: p.GetProcessTimes()?.0.into(),
        program: p.QueryFullProcessImageName(co::PROCESS_NAME::WIN32)?.into(),
    })
}

pub(in crate::engine) fn identify(pid: u32) -> Option<Identity> {
    let p = open(pid).ok()?;
    identity(&p, pid).ok()
}

#[derive(Deserialize)]
pub(super) struct Candidate {
    pid: u32,
    created: u64,
    line: String,
}

// Only the gap between spawn and saving the process number needs a search.
// No project text is passed to the shell. CIM reports creation to the microsecond.
pub(super) fn scan() -> Option<Vec<Candidate>> {
    let shell = PathBuf::from(std::env::var_os("SystemRoot")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let script = r#"
 $ErrorActionPreference='Stop'
 [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
 $items=@(Get-CimInstance Win32_Process -Filter "CommandLine LIKE '%results.partial%'" | ForEach-Object {
   if ($_.CreationDate) {
     @{pid=$_.ProcessId; created=$_.CreationDate.ToFileTimeUtc(); line=$_.CommandLine}
   }
 })
 ConvertTo-Json -InputObject $items -Compress
 "#;
    let args = ["-NoProfile", "-NonInteractive", "-Command", script].map(String::from);
    let (Some(0), rows, _) = Engine::new(shell)
        .ask(&args, Duration::from_secs(20), &|| true)
        .ok()?
    else {
        return None;
    };
    serde_json::from_value(rows).ok()
}

pub(super) fn find(list: &[Candidate], note: &Note) -> Result<Option<Identity>, ()> {
    let path = note.partial.to_str().ok_or(())?;
    let flags = [format!(" --out \"{path}\" "), format!(" --out {path} ")];
    for c in list {
        if flags.iter().any(|s| c.line.contains(s)) {
            let p = match open(c.pid) {
                Ok(p) => p,
                Err(co::ERROR::INVALID_PARAMETER | co::ERROR::ACCESS_DENIED) => continue,
                Err(_) => return Err(()),
            };
            let id = match identity(&p, c.pid) {
                Ok(id) => id,
                Err(co::ERROR::INVALID_PARAMETER | co::ERROR::ACCESS_DENIED) => continue,
                Err(_) if matches!(p.WaitForSingleObject(Some(0)), Ok(co::WAIT::OBJECT_0)) => {
                    continue;
                }
                Err(_) => return Err(()),
            };
            if id.created / 10 == c.created / 10
                && id.program.canonicalize().ok().as_ref() == Some(&note.program)
            {
                return Ok(Some(id));
            }
        }
    }
    Ok(None)
}

pub(super) fn watch(id: &Identity, cancel: Option<&Control>) -> Result<EndState, ()> {
    watch_with(id, cancel, request_stop)
}

fn watch_with(
    id: &Identity,
    cancel: Option<&Control>,
    request_stop: impl Fn(&Identity) -> Result<bool, ()>,
) -> Result<EndState, ()> {
    let p = match open(id.pid) {
        Ok(p) => p,
        Err(co::ERROR::INVALID_PARAMETER | co::ERROR::ACCESS_DENIED) => return Ok(EndState::Gone),
        Err(_) => return Err(()),
    };
    // A system process may expose its time but withhold its image path.
    let same = match p.GetProcessTimes() {
        Ok((created, ..)) if u64::from(created) == id.created => {
            match p.QueryFullProcessImageName(co::PROCESS_NAME::WIN32) {
                Ok(path) => Path::new(&path) == id.program,
                Err(_) if matches!(p.WaitForSingleObject(Some(0)), Ok(co::WAIT::OBJECT_0)) => {
                    return Ok(EndState::Gone);
                }
                Err(co::ERROR::ACCESS_DENIED) => false,
                Err(_) => return Err(()),
            }
        }
        Ok(_) | Err(co::ERROR::ACCESS_DENIED) => false,
        Err(_) => return Err(()),
    };
    if !same {
        return if cancel.is_some() {
            Err(())
        } else {
            Ok(EndState::Gone)
        };
    }
    let mut stopped = false;
    while p
        .WaitForSingleObject(Some(if cancel.is_some() { 100 } else { 0 }))
        .map_err(|_| ())?
        == co::WAIT::TIMEOUT
    {
        let Some(control) = cancel else {
            return Ok(EndState::Live);
        };
        if !stopped && control.stop.swap(false, Ordering::Relaxed) {
            // Keep the original handle open while acquiring and checking the right to stop.
            let result = request_stop(id);
            match result {
                Ok(did_stop) => stopped = did_stop,
                Err(()) => control.denied.store(true, Ordering::Relaxed),
            }
        }
        if control.denied.load(Ordering::Relaxed) && control.closing.load(Ordering::Relaxed) {
            return Err(());
        }
    }
    Ok(EndState::Exited(
        p.GetExitCodeProcess().map_err(|_| ())? as i32,
        stopped,
    ))
}

fn request_stop(id: &Identity) -> Result<bool, ()> {
    HPROCESS::OpenProcess(
        co::PROCESS::QUERY_LIMITED_INFORMATION | co::PROCESS::SYNCHRONIZE | co::PROCESS::TERMINATE,
        false,
        id.pid,
    )
    .map_err(|_| ())
    .and_then(|target| {
        if identity(&target, id.pid).map_err(|_| ())? != *id {
            return Err(());
        }
        stop(&target)
    })
}

fn stop(p: &HPROCESS) -> Result<bool, ()> {
    match p.TerminateProcess(1) {
        Ok(()) => Ok(true),
        Err(co::ERROR::ACCESS_DENIED)
            if matches!(p.WaitForSingleObject(Some(0)), Ok(co::WAIT::OBJECT_0)) =>
        {
            Ok(false)
        }
        Err(_) => Err(()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denied_stop_keeps_watching() {
        let req = crash_tests::interrupted("working-denied");
        let dir = crash_tests::folder(&req);
        let record = reopen(&req.runs_dir, &req.notes).pop().unwrap();
        let id = identify(record.extra["pid"].as_u64().unwrap() as u32).unwrap();
        let control = Control::default();
        control.stop.store(true, Ordering::Relaxed);
        let result = watch_with(&id, Some(&control), |_| {
            fs::write(dir.join("go"), "").unwrap();
            Err(())
        });
        assert!(control.denied.load(Ordering::Relaxed));
        assert!(matches!(result, Ok(EndState::Exited(0, false))));
    }

    #[test]
    fn stop_at_the_instant_of_exit() {
        let mut child = Command::new("cmd")
            .args(["/d", "/c", "exit", "0"])
            .spawn()
            .unwrap();
        let handle = HPROCESS::OpenProcess(
            co::PROCESS::SYNCHRONIZE | co::PROCESS::TERMINATE,
            false,
            child.id(),
        )
        .unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(stop(&handle), Ok(false));
    }

    #[test]
    fn exited_after_scan() {
        let mut child = Command::new("cmd")
            .args(["/d", "/c", "exit", "0"])
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        drop(child);
        let note = Note {
            folder: Default::default(),
            project: Default::default(),
            program: Default::default(),
            partial: "results.partial".into(),
            computer: String::new(),
            plan: String::new(),
            input: Default::default(),
            arguments: vec![],
            identity: None,
        };
        let c = Candidate {
            pid,
            created: 0,
            line: "solve --out results.partial --threads 1".into(),
        };
        assert!(matches!(find(&[c], &note), Ok(None)));
    }
}

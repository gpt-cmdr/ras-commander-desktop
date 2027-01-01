use super::{Control, EndState, Identity};
use crate::engine::Engine;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;
use winsafe::{HPROCESS, co};

pub(crate) fn host() -> Option<String> {
    winsafe::GetComputerName().ok()
}

/// Moves a file to a name that nothing has yet.
pub(crate) fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind::InvalidInput};
    // With the real folder in this form, a path can be longer than 260 characters.
    let real = |p: &Path| {
        let folder = p.parent().ok_or(InvalidInput)?.canonicalize()?;
        let p = folder.join(p.file_name().ok_or(InvalidInput)?);
        let p = p.into_os_string().into_string();
        p.map_err(|_| Error::from(InvalidInput))
    };
    winsafe::MoveFile(&real(from)?, &real(to)?)
        .map_err(|e| Error::from_raw_os_error(e.raw() as i32))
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

pub(crate) fn identify(pid: u32) -> Option<Identity> {
    let p = open(pid).ok()?;
    identity(&p, pid).ok()
}

#[derive(Deserialize)]
pub(crate) struct Candidate {
    pid: u32,
    created: u64,
    line: String,
}

/// The programs with this in their command line. Only the gap between the start of a program and
/// saving its number needs this.
// The text goes into a script, so it is never one of a project. CIM reports creation to the
// microsecond.
pub(crate) fn scan(text: &str) -> Option<Vec<Candidate>> {
    let shell = PathBuf::from(std::env::var_os("SystemRoot")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let script = r#"
 $ErrorActionPreference='Stop'
 [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
 $items=@(Get-CimInstance Win32_Process -Filter "CommandLine LIKE '%TEXT%'" | ForEach-Object {
   if ($_.CreationDate) {
     @{pid=$_.ProcessId; created=$_.CreationDate.ToFileTimeUtc(); line=$_.CommandLine}
   }
 })
 ConvertTo-Json -InputObject $items -Compress
 "#
    .replace("TEXT", text);
    let args = ["-NoProfile", "-NonInteractive", "-Command", &script].map(String::from);
    let (Some(0), rows, _) = Engine::new(shell)
        .ask(&args, Duration::from_secs(20), &|| true)
        .ok()?
    else {
        return None;
    };
    serde_json::from_value(rows).ok()
}

/// The first of them that has one of `marks` in its command line, and is `program` if that is known.
pub(crate) fn find(
    list: &[Candidate],
    marks: &[String],
    program: Option<&Path>,
) -> Result<Option<Identity>, ()> {
    let mut found: Option<Identity> = None;
    let marked = |c: &&Candidate| marks.iter().any(|m| c.line.contains(m));
    for c in list.iter().filter(marked) {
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
        let same = |program| id.program.canonicalize().ok().as_deref() == Some(program);
        if id.created / 10 == c.created / 10
            && program.is_none_or(same)
            && found.as_ref().is_none_or(|f| id.created < f.created)
        {
            found = Some(id);
        }
    }
    Ok(found)
}

pub(crate) fn watch(id: &Identity, cancel: Option<&Control>) -> Result<EndState, ()> {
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
                // Windows denies the name of one that ends, a moment before it is over. On a busy computer
                // the moment is longer.
                Err(_) if matches!(p.WaitForSingleObject(Some(10_000)), Ok(co::WAIT::OBJECT_0)) => {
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
    use crate::engine::crash_tests;
    use std::process::Command;

    #[test]
    fn denied_stop_keeps_watching() {
        let (id, go) = crash_tests::without_window("working-denied");
        let control = Control::default();
        control.stop.store(true, Ordering::Relaxed);
        let result = watch_with(&id, Some(&control), |_| {
            std::fs::write(&go, "").unwrap();
            Err(())
        });
        assert!(control.denied.load(Ordering::Relaxed));
        assert!(matches!(result, Ok(EndState::Exited(0, false))));
    }

    #[test]
    fn caught_while_it_ends() {
        for _ in 0..20 {
            let mut child = Command::new("cmd")
                .args(["/d", "/c", "set /p x="])
                .stdin(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let p = open(child.id()).unwrap();
            let id = identity(&p, child.id()).unwrap();
            drop(child.stdin.take());
            while identity(&p, id.pid).is_ok() {}
            let end = watch(&id, Some(&Control::default()));
            assert!(matches!(end, Ok(EndState::Gone | EndState::Exited(..))));
            child.wait().unwrap();
        }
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
        let c = Candidate {
            pid,
            created: 0,
            line: "solve --out results.partial --threads 1".into(),
        };
        assert!(matches!(
            find(&[c], &["results.partial".into()], None),
            Ok(None)
        ));
    }
}

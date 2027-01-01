use super::{Control, EndState, Identity};
use std::ffi::{OsStr, OsString};
use std::io::{Error, ErrorKind::InvalidInput};
use std::path::Path;
use std::sync::atomic::Ordering;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use winsafe::{HFILE, HPROCESS, co};

pub(crate) fn host() -> Option<String> {
    winsafe::GetComputerName().ok()
}

/// The user and the computer, as far as the system says it.
pub(crate) fn names() -> [Option<String>; 2] {
    [winsafe::GetUserName().ok(), host()]
}

/// With the real folder in this form, a path can be longer than 260 characters.
fn real(p: &Path) -> std::io::Result<String> {
    let folder = p.parent().ok_or(InvalidInput)?.canonicalize()?;
    let p = folder.join(p.file_name().ok_or(InvalidInput)?);
    let p = p.into_os_string().into_string();
    p.map_err(|_| Error::from(InvalidInput))
}

fn said(e: co::ERROR) -> Error {
    Error::from_raw_os_error(e.raw() as i32)
}

/// Moves a file to a name that nothing has yet.
pub(crate) fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    winsafe::MoveFile(&real(from)?, &real(to)?).map_err(said)
}

pub(crate) fn mark(path: &Path) -> std::io::Result<super::Mark> {
    let share = co::FILE_SHARE::READ | co::FILE_SHARE::WRITE | co::FILE_SHARE::DELETE;
    // Nothing of it is read, so this works while another program has the file for itself.
    let (file, _) = HFILE::CreateFile(
        &real(path)?,
        Default::default(),
        Some(share),
        None,
        co::DISPOSITION::OPEN_EXISTING,
        co::FILE_ATTRIBUTE::NORMAL,
        None,
        None,
        None,
    )
    .map_err(said)?;
    let f = file.GetFileInformationByHandle().map_err(said)?;
    let (drive, time) = (f.dwVolumeSerialNumber.into(), f.ftLastWriteTime.into());
    Ok([drive, f.nFileIndex(), f.nFileSize(), time])
}

/// A turn in a folder. One window has it at a time, on any computer, until it lets go or ends.
pub(crate) fn alone(folder: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt as _;
    let name = folder.join("RAS Commander Desktop is saving here.tmp");
    let mut file = std::fs::File::options();
    let file = file.write(true).create(true).share_mode(0);
    file.custom_flags(co::FILE_FLAG::DELETE_ON_CLOSE.raw())
        .open(name)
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

/// The earliest live process whose arguments contain `args` in order, and whose image is `program`
/// if that is known. Only the gap between the start of a program and saving its number needs this.
pub(crate) fn find(args: &[&OsStr], program: Option<&Path>) -> Result<Option<Identity>, ()> {
    find_with(args, program, current_pids, read_commands)
}

fn current_pids() -> Result<Vec<u32>, ()> {
    let mut sys = System::new().map_err(|_| ())?;
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let procs = sys.processes();
    if !procs.contains_key(&Pid::from_u32(std::process::id())) {
        return Err(());
    }
    Ok(procs.keys().map(|p| p.as_u32()).collect())
}

fn read_commands(pids: &[u32]) -> Result<Vec<Vec<OsString>>, ()> {
    let me = Pid::from_u32(std::process::id());
    let mut query: Vec<_> = pids.iter().map(|&p| Pid::from_u32(p)).collect();
    query.push(me);
    let mut sys = System::new().map_err(|_| ())?;
    let kind = ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&query), true, kind);
    if sys.process(me).is_none_or(|p| p.cmd().is_empty()) {
        return Err(());
    }
    let of = |&pid| sys.process(Pid::from_u32(pid)).map(|p| p.cmd().to_vec());
    Ok(pids.iter().map(|p| of(p).unwrap_or_default()).collect())
}

fn find_with(
    args: &[&OsStr],
    program: Option<&Path>,
    list_pids: impl FnOnce() -> Result<Vec<u32>, ()>,
    read_cmds: impl FnOnce(&[u32]) -> Result<Vec<Vec<OsString>>, ()>,
) -> Result<Option<Identity>, ()> {
    let wanted = program.map(|p| p.canonicalize().unwrap_or_else(|_| p.to_owned()));
    // Hold each candidate open while its command line is read so its number cannot be reused.
    let mut held = Vec::new();
    for pid in list_pids()? {
        let p = match open(pid) {
            Ok(p) => p,
            Err(co::ERROR::INVALID_PARAMETER | co::ERROR::ACCESS_DENIED) => continue,
            Err(_) => return Err(()),
        };
        let id = match identity(&p, pid) {
            Ok(id) => id,
            // Kernel, minimal, protected, and exiting processes have no readable Win32 image path.
            Err(
                co::ERROR::INVALID_PARAMETER
                | co::ERROR::ACCESS_DENIED
                | co::ERROR::GEN_FAILURE
                | co::ERROR::PARTIAL_COPY,
            ) => continue,
            Err(co::ERROR::INSUFFICIENT_BUFFER)
                if wanted.as_deref().is_none_or(|w| w.as_os_str().len() <= 263) =>
            {
                continue;
            }
            Err(_) if matches!(p.WaitForSingleObject(Some(1_000)), Ok(co::WAIT::OBJECT_0)) => {
                continue;
            }
            Err(_) => return Err(()),
        };
        let same = |w: &Path| {
            id.program
                .canonicalize()
                .map_or(id.program == w, |p| p == w)
        };
        if wanted.as_deref().is_none_or(same) {
            held.push((p, id));
        }
    }
    if held.is_empty() {
        return Ok(None);
    }
    let query: Vec<u32> = held.iter().map(|(_, id)| id.pid).collect();
    let cmds = read_cmds(&query)?;
    if cmds.len() != held.len() {
        return Err(());
    }
    let mut found: Option<Identity> = None;
    let mut unreadable = false;
    let has_args = |cmd: &[OsString]| {
        cmd.get(1..).is_some_and(|rest| {
            rest.windows(args.len())
                .any(|w| w.iter().zip(args).all(|(a, b)| a.as_os_str() == *b))
        })
    };
    for ((p, id), cmd) in held.into_iter().zip(cmds) {
        if p.WaitForSingleObject(Some(0)).map_err(|_| ())? == co::WAIT::OBJECT_0 {
            continue;
        }
        if cmd.is_empty() {
            unreadable |= wanted.is_some();
        } else if has_args(&cmd) && found.as_ref().is_none_or(|f| id.created < f.created) {
            found = Some(id);
        }
    }
    if found.is_none() && unreadable {
        return Err(());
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
        assert!(matches!(
            find_with(
                &[OsStr::new("results.partial")],
                None,
                || Ok(vec![pid]),
                read_commands,
            ),
            Ok(None)
        ));
    }

    fn stand_in(extra: &[&str]) -> std::process::Child {
        use std::os::windows::process::CommandExt as _;
        Command::new("cmd")
            .args(["/d", "/c", "set /p x="])
            .args(extra)
            .creation_flags(0x0800_0000)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn finds_exact_arguments_with_spaces_quotes_and_accents() {
        let tag = format!("rcd-find-{}", std::process::id());
        let path = format!(r"C:\café naïve\Δέλτα 河川\{tag}\results.partial");
        let longer = format!("{path}.longer");
        let deeper = format!(r"{path}\child");
        let quoted = format!(r#"arg with "quotes" and {tag}"#);
        let mut target = stand_in(&["--out", &path, &quoted]);
        let mut with_longer = stand_in(&["--out", &longer]);
        let mut with_deeper = stand_in(&["--out", &deeper]);
        let cmd_exe = identify(target.id()).unwrap().program;

        let start = std::time::Instant::now();
        let pair = find(&[OsStr::new("--out"), OsStr::new(&path)], Some(&cmd_exe));
        let elapsed = start.elapsed();
        assert!(
            elapsed < std::time::Duration::from_secs(10),
            "took {elapsed:?}"
        );
        assert_eq!(pair.unwrap().unwrap().pid, target.id());

        let single = find(&[OsStr::new(&path)], None);
        assert_eq!(single.unwrap().unwrap().pid, target.id());

        let by_quote = find(&[OsStr::new(&quoted)], Some(&cmd_exe));
        assert_eq!(by_quote.unwrap().unwrap().pid, target.id());

        let prefix = format!(r"C:\café naïve\Δέλτα 河川\{tag}\results");
        assert_eq!(find(&[OsStr::new(&prefix)], Some(&cmd_exe)), Ok(None));
        assert_eq!(
            find(&[OsStr::new("--out"), OsStr::new(&prefix)], Some(&cmd_exe)),
            Ok(None)
        );
        let wrong_exe = std::env::current_exe().unwrap();
        assert_eq!(
            find(&[OsStr::new("--out"), OsStr::new(&path)], Some(&wrong_exe)),
            Ok(None)
        );

        let _ = target.kill();
        let _ = target.wait();
        // Only the longer/deeper paths remain: searching for the shorter path must not take them.
        assert_eq!(find(&[OsStr::new(&path)], Some(&cmd_exe)), Ok(None));
        assert_eq!(
            find(&[OsStr::new("--out"), OsStr::new(&path)], Some(&cmd_exe)),
            Ok(None)
        );
        let _ = with_longer.kill();
        let _ = with_longer.wait();
        let _ = with_deeper.kill();
        let _ = with_deeper.wait();
    }

    #[test]
    fn ends_while_looked_at_and_holds_handle_during_read() {
        let tag = format!("rcd-end-{}", std::process::id());
        let mut child = Some(stand_in(&["--out", &tag]));
        let pid = child.as_ref().unwrap().id();
        let exe = identify(pid).unwrap().program;
        let result = find_with(
            &[OsStr::new("--out"), OsStr::new(&tag)],
            Some(&exe),
            || Ok(vec![pid]),
            |pids| {
                assert_eq!(pids, &[pid]);
                let mut child = child.take().unwrap();
                child.kill().unwrap();
                child.wait().unwrap();
                drop(child);
                // Only `find_with`'s own handle still keeps the process number taken.
                std::thread::sleep(std::time::Duration::from_millis(50));
                assert!(
                    open(pid).is_ok(),
                    "handle was not held: {:?}",
                    open(pid).err()
                );
                read_commands(pids)
            },
        );
        assert_eq!(result, Ok(None));
    }

    #[test]
    fn unreadable_target_program_is_error_not_gone() {
        let tag = format!("rcd-unread-{}", std::process::id());
        let mut child = stand_in(&["--out", &tag]);
        let pid = child.id();
        let exe = identify(pid).unwrap().program;
        let other_exe = std::env::current_exe().unwrap();

        // Enumeration or command-reading failure is an error, never "nothing found".
        assert_eq!(
            find_with(&[OsStr::new(&tag)], Some(&exe), || Err(()), read_commands),
            Err(())
        );
        assert_eq!(
            find_with(
                &[OsStr::new(&tag)],
                Some(&exe),
                || Ok(vec![pid]),
                |_| Err(()),
            ),
            Err(())
        );
        // Live process of the very program we look for whose command line cannot be read: error.
        assert_eq!(
            find_with(
                &[OsStr::new(&tag)],
                Some(&exe),
                || Ok(vec![pid]),
                |pids| Ok(vec![Vec::new(); pids.len()]),
            ),
            Err(())
        );
        // Live process of another program whose command line cannot be read: passed over.
        assert_eq!(
            find_with(
                &[OsStr::new(&tag)],
                Some(&other_exe),
                || Ok(vec![pid]),
                |pids| Ok(vec![Vec::new(); pids.len()]),
            ),
            Ok(None)
        );
        // Without a known program, unreadable processes are passed over.
        assert_eq!(
            find_with(
                &[OsStr::new(&tag)],
                None,
                || Ok(vec![pid]),
                |pids| Ok(vec![Vec::new(); pids.len()]),
            ),
            Ok(None)
        );
        // If another instance of the same program IS readable and matches, it is still found.
        let mut matching = stand_in(&["--out", &tag]);
        let matching_pid = matching.id();
        let found = find_with(
            &[OsStr::new("--out"), OsStr::new(&tag)],
            Some(&exe),
            || Ok(vec![pid, matching_pid]),
            |pids| {
                let mut cmds = read_commands(pids)?;
                cmds[0].clear();
                Ok(cmds)
            },
        );
        assert_eq!(found.unwrap().unwrap().pid, matching_pid);

        let _ = child.kill();
        let _ = child.wait();
        let _ = matching.kill();
        let _ = matching.wait();
    }
}

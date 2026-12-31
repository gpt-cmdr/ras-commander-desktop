use super::*;
use winsafe::{HPROCESS, co};

pub(super) fn host() -> Option<String> {
    winsafe::GetComputerName().ok()
}

fn open(pid: u32) -> Result<winsafe::guard::CloseHandleGuard<HPROCESS>, co::ERROR> {
    HPROCESS::OpenProcess(
        co::PROCESS::QUERY_LIMITED_INFORMATION | co::PROCESS::SYNCHRONIZE | co::PROCESS::TERMINATE,
        false,
        pid,
    )
}
fn identity(p: &HPROCESS, pid: u32) -> Result<Identity, co::ERROR> {
    let program = p.QueryFullProcessImageName(co::PROCESS_NAME::WIN32)?;
    Ok(Identity {
        pid,
        created: p.GetProcessTimes()?.0.into(),
        program: PathBuf::from(program),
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

// Only the short gap between spawn and saving its identity needs a system-wide search.
// No project text is passed to the shell. CIM reports creation to the microsecond.
pub(super) fn scan() -> Option<Vec<Candidate>> {
    use std::os::windows::process::CommandExt;
    let shell = PathBuf::from(std::env::var_os("SystemRoot")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let output=Command::new(shell).creation_flags(0x0800_0000).args(["-NoProfile","-NonInteractive","-Command",r#"
 $ErrorActionPreference='Stop'
 [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
 $items=@(Get-CimInstance Win32_Process -Filter "CommandLine LIKE '%results.partial%'" | ForEach-Object {
   @{pid=$_.ProcessId; created=$_.CreationDate.ToFileTimeUtc(); line=$_.CommandLine}
 })
 ConvertTo-Json -InputObject $items -Compress
 "#]).output().ok()?;
    output
        .status
        .success()
        .then(|| serde_json::from_slice(&output.stdout).ok())?
}
pub(super) fn find(list: &[Candidate], note: &Note) -> Result<Option<Identity>, ()> {
    let path = note.partial.to_str().ok_or(())?;
    let flags = [format!(" --out \"{path}\" "), format!(" --out {path} ")];
    for c in list {
        if flags.iter().any(|s| c.line.contains(s)) {
            let id = identify(c.pid).ok_or(())?;
            if id.created / 10 == c.created / 10
                && id.program.canonicalize().ok().as_ref() == Some(&note.program)
            {
                return Ok(Some(id));
            }
        }
    }
    Ok(None)
}
pub(super) fn watch(id: &Identity, cancel: Option<&AtomicBool>) -> Result<EndState, ()> {
    let p = match open(id.pid) {
        Ok(p) => p,
        Err(co::ERROR::INVALID_PARAMETER) => return Ok(EndState::Gone),
        Err(_) => return Err(()),
    };
    if identity(&p, id.pid).map_err(|_| ())? != *id {
        if cancel.is_some() {
            return Err(());
        }
        return Ok(EndState::Gone);
    }
    let mut stopped = false;
    while p
        .WaitForSingleObject(Some(if cancel.is_some() { 100 } else { 0 }))
        .map_err(|_| ())?
        == co::WAIT::TIMEOUT
    {
        let Some(flag) = cancel else {
            return Ok(EndState::Live);
        };
        if !stopped && flag.load(Ordering::Relaxed) {
            p.TerminateProcess(1).map_err(|_| ())?;
            stopped = true;
        }
    }
    Ok(EndState::Exited(
        p.GetExitCodeProcess().map_err(|_| ())? as i32,
        stopped,
    ))
}

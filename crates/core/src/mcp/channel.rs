//! One local pipe per window. A fresh connection carries at most one call.
use super::{MAX_AT_ONCE, MAX_BODY, Message, Server, dispatch, respond};
use interprocess::os::windows::{
    ToWtf16,
    named_pipe::{PipeListener, PipeListenerOptions, PipeStream, pipe_mode::Bytes},
    security_descriptor::SecurityDescriptor,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufRead, Read, Write},
    os::windows::{fs::OpenOptionsExt, io::OwnedHandle},
    process,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use winsafe::{HPROCESS, TokenInfo, co};

#[cfg(test)]
mod tests;
type Pipe = PipeStream<Bytes, Bytes>;
type Listener = PipeListener<Bytes, Bytes>;
const OFF: &str = "The person hasn't allowed agents yet";
const LOST: &str =
    "Connection to the window lost. The call may have reached it. Check before asking again.";
const QUICK: Duration = Duration::from_millis(1600);
const PAUSE: Duration = Duration::from_millis(5);
const NAME: &str = "ras-commander-desktop-v1";
const MAX_REPLY: usize = 64 << 20;

fn login(p: &HPROCESS) -> Option<String> {
    let t = p.OpenProcessToken(co::TOKEN::QUERY).ok()?;
    let TokenInfo::Groups(groups) = t
        .GetTokenInformation(co::TOKEN_INFORMATION_CLASS::Groups)
        .ok()?
    else {
        return None;
    };
    // SE_GROUP_LOGON_ID identifies the interactive logon, even for two sessions of one account.
    let group = groups
        .Groups()
        .iter()
        .find(|g| g.Attributes & 0xc0000000 == 0xc0000000)?;
    winsafe::ConvertSidToStringSid(group.Sid()?).ok()
}

#[derive(Clone)]
struct Scope {
    login: String,
    prefix: String,
    image: String,
}
impl Scope {
    fn new(key: &str) -> io::Result<Self> {
        let this = HPROCESS::GetCurrentProcess();
        let login =
            login(&this).ok_or_else(|| io::Error::other("Cannot identify the Windows logon"))?;
        let image = this
            .QueryFullProcessImageName(co::PROCESS_NAME::WIN32)
            .map_err(io::Error::other)?;
        Ok(Self {
            prefix: format!("{key}-{login}-"),
            login,
            image,
        })
    }
    fn verify(&self, pid: u32) -> io::Result<()> {
        if let Ok(peer) = HPROCESS::OpenProcess(co::PROCESS::QUERY_LIMITED_INFORMATION, false, pid)
            && peer
                .QueryFullProcessImageName(co::PROCESS_NAME::WIN32)
                .as_ref()
                == Ok(&self.image)
            && login(&peer).as_ref() == Some(&self.login)
        {
            return Ok(());
        }
        Err(io::ErrorKind::PermissionDenied.into())
    }
    fn path(&self, suffix: impl std::fmt::Display) -> String {
        format!(r"\\.\pipe\{}{suffix}", self.prefix)
    }
    fn bind(&self, path: String) -> io::Result<Listener> {
        let acl = format!("D:P(A;;GRGW;;;{})", self.login)
            .to_wtf_16()
            .map_err(io::Error::other)?;
        // Creating a listener sets FILE_FLAG_FIRST_PIPE_INSTANCE.
        PipeListenerOptions::new()
            .path(path)
            .accept_remote(false)
            .security_descriptor(Some(SecurityDescriptor::deserialize(&acl)?))
            .input_buffer_size_hint(65536)
            .output_buffer_size_hint(256 << 10)
            .create_duplex()
    }
    fn windows(&self) -> io::Result<(Vec<u32>, bool)> {
        let mut starting = false;
        let mut found = Vec::new();
        for item in fs::read_dir(r"\\.\pipe\")? {
            let name = item?.file_name();
            if let Some(s) = name.to_string_lossy().strip_prefix(&self.prefix) {
                starting |= s == "starting";
                if let Ok(pid) = s.parse() {
                    found.push(pid);
                }
            }
        }
        Ok((found, starting))
    }
    fn has_window(&self) -> io::Result<bool> {
        Ok(self
            .windows()?
            .0
            .into_iter()
            .any(|pid| self.verify(pid).is_ok()))
    }
    fn connect(&self, pid: u32, end: Instant) -> io::Result<Pipe> {
        // Never let a process which claimed this name impersonate the helper.
        let file = loop {
            match fs::OpenOptions::new()
                .read(true)
                .write(true)
                .security_qos_flags(0)
                .custom_flags(0x40000000) // FILE_FLAG_OVERLAPPED, required by PipeStream
                .open(self.path(pid))
            {
                Err(e) if e.raw_os_error() == Some(231) && Instant::now() < end => {
                    self.verify(pid)?;
                    thread::sleep(PAUSE)
                }
                other => break other?,
            }
        };
        let pipe =
            Pipe::try_from(OwnedHandle::from(file)).map_err(|_| io::ErrorKind::InvalidData)?;
        if pipe.server_process_id()? != pid {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.verify(pid)?;
        pipe.set_nonblocking(true)?;
        Ok(pipe)
    }
}

// A stalled peer cannot keep a worker forever. Read exactly one bounded frame.
fn read(mut pipe: &Pipe, mut buf: &mut [u8], end: Instant) -> io::Result<()> {
    while !buf.is_empty() {
        if Instant::now() >= end {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match pipe.read(buf) {
            // On Windows interprocess maps both NO_DATA and a closed pipe to EOF.
            // A zero-byte write distinguishes a closed peer without adding frame bytes.
            Ok(0) => {
                let _ = pipe.write(&[])?;
                thread::sleep(PAUSE);
            }
            Ok(n) => buf = &mut buf[n..],
            Err(e) if e.raw_os_error() == Some(232) || e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(PAUSE)
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
fn receive(pipe: &Pipe, limit: usize, end: Instant) -> io::Result<Vec<u8>> {
    let mut size = [0; 4];
    read(pipe, &mut size, end)?;
    let size = u32::from_le_bytes(size) as usize;
    if size > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; size];
    read(pipe, &mut data, end)?;
    Ok(data)
}
fn send(mut pipe: &Pipe, data: &[u8], end: Instant) -> io::Result<()> {
    if data.len() > MAX_REPLY {
        return Err(io::ErrorKind::InvalidData.into());
    }
    pipe.write_all(&(data.len() as u32).to_le_bytes())?;
    let mut left = data;
    while !left.is_empty() {
        if Instant::now() >= end {
            return Err(io::ErrorKind::TimedOut.into());
        }
        // A nonblocking Windows write larger than the pipe buffer makes no progress.
        match pipe.write(&left[..left.len().min(32 << 10)])? {
            0 => thread::sleep(PAUSE),
            n => left = &left[n..],
        }
    }
    Ok(())
}

#[derive(Clone)]
struct Access {
    window: Arc<dyn Fn(Message) + Send + Sync>,
    stopped: Arc<AtomicBool>,
}
#[derive(Default)]
struct State {
    access: Option<Access>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    asked: bool,
}

/// Kept by the window even when the person has not enabled access.
#[derive(Default)]
pub struct Channel(Arc<Mutex<State>>);
impl Channel {
    /// Explorer passes no arguments. Only a plain launch while the helper holds
    /// "starting" can be its window. Never discard a project opened by hand.
    pub fn open(plain: bool) -> io::Result<Option<Self>> {
        Self::listen(NAME, plain)
    }
    fn listen(key: &str, plain: bool) -> io::Result<Option<Self>> {
        let scope = Scope::new(key)?;
        let auto = plain && scope.windows()?.1;
        let _opening = if auto {
            let Ok(lock) = scope.bind(scope.path("opening")) else {
                return Ok(None);
            };
            if scope.has_window()? {
                return Ok(None);
            }
            Some(lock)
        } else {
            None
        };
        let listener = scope.bind(scope.path(process::id()))?;
        let channel = Self::default();
        channel.0.lock().unwrap().asked = auto;
        let access = Arc::downgrade(&channel.0);
        thread::spawn(move || {
            let busy = Arc::new(AtomicUsize::new(0));
            while let Ok(mut pipe) = listener.accept() {
                let Some(state) = access.upgrade() else { break };
                if pipe
                    .client_process_id()
                    .and_then(|pid| scope.verify(pid))
                    .is_err()
                    || pipe.set_nonblocking(true).is_err()
                {
                    continue;
                }
                let mut state = state.lock().unwrap();
                let Some(current) = state.access.clone() else {
                    let status = if state.wake.is_some() { 0 } else { 3 };
                    let wake = state.wake.clone().filter(|_| !state.asked);
                    state.asked = true;
                    drop(state);
                    if let Some(wake) = wake {
                        wake();
                    }
                    let _ = pipe.write_all(&[status]);
                    continue;
                };
                drop(state);
                if busy.load(Ordering::Relaxed) >= MAX_AT_ONCE {
                    let _ = pipe.write_all(&[2]);
                    continue;
                }
                let active = busy.clone();
                active.fetch_add(1, Ordering::Relaxed);
                thread::spawn(move || {
                    let _ = serve(&pipe, current);
                    active.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        Ok(Some(channel))
    }
    pub fn ready(&self, wake: impl Fn() + Send + Sync + 'static) {
        self.0.lock().unwrap().wake = Some(Arc::new(wake));
    }
    pub fn asked(&self) -> bool {
        self.0.lock().unwrap().asked
    }
    pub fn deny(&self) {
        self.0.lock().unwrap().access = None;
    }
    pub fn allow(&self, server: &Server) {
        let mut state = self.0.lock().unwrap();
        state.asked = false;
        state.access = Some(Access {
            window: server.window.clone(),
            stopped: server.stop.clone(),
        });
    }
}
fn serve(mut pipe: &Pipe, access: Access) -> io::Result<()> {
    pipe.write_all(&[1])?;
    let body = receive(pipe, MAX_BODY as usize, Instant::now() + QUICK)?;
    let mut answer = None;
    if !access.stopped.load(Ordering::Acquire) {
        answer = dispatch(&body, &*access.window, Duration::from_secs(40));
    }
    if access.stopped.load(Ordering::Acquire) {
        answer = respond(&body, |_, _| {
            Err("Agent access was switched off during this call.".into())
        });
    }
    if let Some(value) = answer {
        let data = serde_json::to_vec(&value)?;
        send(pipe, &data, Instant::now() + Duration::from_secs(3))?;
    }
    Ok(())
}

const STARTING: &str = "The window is still starting. Nothing was sent. Try again shortly.";
const BUSY: &str = "The window is busy. Nothing was sent. Try again shortly.";
const UNAVAILABLE: &str = "Cannot reach the window. Nothing was sent. Open it and try again.";

// One status byte before any call data: 0 off, 1 ready, 2 busy, 3 loading settings.
fn choose(
    scope: &Scope,
    end: Instant,
    launched: &AtomicBool,
    launch: &dyn Fn(&str) -> io::Result<()>,
) -> Result<Pipe, &'static str> {
    'find: while Instant::now() < end {
        let (windows, starting) = scope.windows().map_err(|_| UNAVAILABLE)?;
        if windows.is_empty() {
            if !starting && let Ok(lock) = scope.bind(scope.path("starting")) {
                if !scope.windows().map_err(|_| UNAVAILABLE)?.0.is_empty() {
                    continue;
                }
                if launched.swap(true, Ordering::Relaxed) {
                    return Err("The window was closed. Nothing was sent. Open it to continue.");
                }
                launch(&scope.image).map_err(|_| UNAVAILABLE)?;
                let scope = scope.clone();
                thread::spawn(move || {
                    let until = Instant::now() + Duration::from_secs(60);
                    while Instant::now() < until && !scope.has_window().unwrap_or(false) {
                        thread::sleep(Duration::from_millis(30));
                    }
                    drop(lock);
                });
            }
        } else {
            let mut chosen = None;
            let mut reason = "Only another copy of the program is open. Nothing was sent. \
                              Open the copy in your MCP entry.";
            for pid in windows {
                let pipe = match scope.connect(pid, end) {
                    Ok(p) => p,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        if reason != OFF {
                            reason = UNAVAILABLE;
                        }
                        continue;
                    }
                    Err(e) if e.kind() == io::ErrorKind::PermissionDenied => continue,
                    Err(_) => return Err(UNAVAILABLE),
                };
                let mut status = [0];
                read(&pipe, &mut status, end).map_err(|_| UNAVAILABLE)?;
                match status[0] {
                    0 => reason = OFF,
                    1 => {
                        if chosen.replace(pipe).is_some() {
                            return Err("Allow agent access in just one window. Nothing was sent.");
                        }
                    }
                    2 => return Err(BUSY),
                    3 => {
                        thread::sleep(Duration::from_millis(30));
                        continue 'find;
                    }
                    _ => return Err(UNAVAILABLE),
                }
            }
            return chosen.ok_or(reason);
        }
        thread::sleep(Duration::from_millis(30));
    }
    Err(STARTING)
}

// Ask the desktop to start the window outside the helper's job, with no inherited handles.
pub fn stdio() {
    stdio_for(NAME, |image| {
        let system = winsafe::GetSystemDirectory().map_err(io::Error::other)?;
        let exe = std::path::Path::new(&system).with_file_name("explorer.exe");
        let exe = exe.to_str().ok_or(io::ErrorKind::InvalidData)?;
        winsafe::CreateProcess(
            Some(exe),
            Some(&format!(r#""{exe}" "{image}""#)),
            None,
            None,
            false,
            co::CREATE::NoValue,
            &[],
            Some(&system),
            &mut Default::default(),
        )
        .map_err(io::Error::other)?;
        Ok(())
    })
}
fn stdio_for(key: &str, launch: impl Fn(&str) -> io::Result<()> + Send + Sync + 'static) {
    let scope = Arc::new(Scope::new(key));
    let launch = Arc::new(launch);
    let launched = Arc::new(AtomicBool::new(false));
    let busy = Arc::new(AtomicUsize::new(0));
    let mut input = io::stdin().lock();
    let output = |value: Value| {
        let mut out = io::stdout().lock();
        let _ = writeln!(out, "{value}").and_then(|_| out.flush());
    };
    loop {
        let mut line = Vec::new();
        let Ok(n) = (&mut input).take(MAX_BODY + 2).read_until(b'\n', &mut line) else {
            break;
        };
        if n == 0 {
            break;
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        } else if n as u64 > MAX_BODY && input.skip_until(b'\n').is_err() {
            break;
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        if line.len() as u64 > MAX_BODY {
            output(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Message too long"}}),
            );
            continue;
        }
        let call = serde_json::from_slice::<Value>(&line).is_ok_and(|v| {
            v["method"] == "tools/call"
                && v.get("id").is_some()
                && super::COMMANDS
                    .iter()
                    .any(|c| v["params"]["name"] == c.name)
        });
        if !call || busy.load(Ordering::Relaxed) >= MAX_AT_ONCE {
            if let Some(value) = respond(&line, |_, _| {
                Err("The helper is busy. Nothing was sent. Try again shortly.".into())
            }) {
                output(value)
            }
            continue;
        }
        let (scope, launch, busy) = (scope.clone(), launch.clone(), busy.clone());
        let launched = launched.clone();
        busy.fetch_add(1, Ordering::Relaxed);
        thread::spawn(move || {
            let now = Instant::now();
            let answer = scope
                .as_ref()
                .as_ref()
                .map_err(|_| UNAVAILABLE)
                .and_then(|s| choose(s, now + QUICK, &launched, &*launch))
                .and_then(|pipe| {
                    // No discovery, restart or retry after this point.
                    send(&pipe, &line, Instant::now() + QUICK).map_err(|_| LOST)?;
                    let data = receive(&pipe, MAX_REPLY, now + Duration::from_secs(44))
                        .map_err(|_| LOST)?;
                    serde_json::from_slice(&data).map_err(|_| LOST)
                });
            let reply = match answer {
                Ok(value) => Some(value),
                Err(why) => respond(&line, |_, _| Err(why.into())),
            };
            if let Some(value) = reply {
                output(value)
            }
            busy.fetch_sub(1, Ordering::Relaxed);
        });
    }
    // Let an immediate answer through on EOF without waiting for a run approval.
    let until = Instant::now() + Duration::from_millis(400);
    while busy.load(Ordering::Relaxed) != 0 && Instant::now() < until {
        thread::sleep(PAUSE)
    }
}

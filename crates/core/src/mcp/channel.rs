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
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime},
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
    focused: u64,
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
                if busy.load(Ordering::Relaxed) >= MAX_AT_ONCE {
                    let _ = pipe.write_all(&[2; 9]);
                    continue;
                }
                let active = busy.clone();
                active.fetch_add(1, Ordering::Relaxed);
                thread::spawn(move || {
                    let _ = serve(&pipe, &state);
                    active.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        Ok(Some(channel))
    }
    pub fn ready(&self, wake: impl Fn() + Send + Sync + 'static) {
        self.0.lock().unwrap().wake = Some(Arc::new(wake));
    }
    pub fn focused(&self) {
        self.0.lock().unwrap().focused = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;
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
// Discovery is quiet. Only the chosen window gets a call or an explicit knock.
fn serve(mut pipe: &Pipe, state: &Mutex<State>) -> io::Result<()> {
    // Sort by access first, then by last focus (most significant byte first).
    let mut hello = [0; 9];
    let access = {
        let s = state.lock().unwrap();
        hello[0] = if s.access.is_some() {
            1
        } else if s.wake.is_some() {
            0
        } else {
            3
        };
        hello[1..].copy_from_slice(&s.focused.to_be_bytes());
        s.access.clone()
    };
    pipe.write_all(&hello)?;
    let Some(access) = access else {
        if hello[0] == 0 {
            let mut knock = [0];
            read(pipe, &mut knock, Instant::now() + QUICK)?;
            let wake = {
                let mut s = state.lock().unwrap();
                if knock == [1] && s.access.is_none() && !s.asked {
                    s.asked = true;
                    s.wake.clone()
                } else {
                    None
                }
            };
            if let Some(wake) = wake {
                wake();
            }
            pipe.write_all(&[1])?;
        }
        return Ok(());
    };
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

const CLOSED: &str = "The window was closed. Nothing was sent. Open it to continue.";
const CHANGED: &str = "The previous window closed or access was switched off. Nothing was sent. \
                       Call project_state and wait for its answer before using the other window.";

// One per helper. Serialize discovery, not calls waiting for an answer.
#[derive(Default)]
struct Route {
    seen: bool,
    used: Option<u32>,
    changes: usize,
}
const OTHER: &str = "Only another copy of the program is open. Nothing was sent. \
                     Open the copy in your MCP entry.";
impl Route {
    fn probe(
        &mut self,
        scope: &Scope,
        pid: u32,
        end: Instant,
    ) -> Result<([u8; 9], Pipe), &'static str> {
        let pipe = match scope.connect(pid, end) {
            Ok(p) => p,
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Err(OTHER),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(CLOSED),
            Err(_) => return Err(UNAVAILABLE),
        };
        self.seen = true;
        let mut hello = [0; 9];
        read(&pipe, &mut hello, end).map_err(|_| UNAVAILABLE)?;
        match hello[0] {
            0 | 1 => Ok((hello, pipe)),
            2 => Err(BUSY),
            3 => Err(STARTING),
            _ => Err(UNAVAILABLE),
        }
    }
}
fn choose(
    scope: &Scope,
    end: Instant,
    route: &mut Route,
    launch: &dyn Fn(&str) -> io::Result<()>,
) -> Result<Pipe, &'static str> {
    let mut loading = false;
    while Instant::now() < end {
        let (mut windows, starting) = scope.windows().map_err(|_| UNAVAILABLE)?;
        if windows.is_empty() {
            loading = true;
            if !starting && let Ok(lock) = scope.bind(scope.path("starting")) {
                if !scope.windows().map_err(|_| UNAVAILABLE)?.0.is_empty() {
                    continue;
                }
                if route.seen {
                    return Err(CLOSED);
                }
                route.seen = true;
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
            let mut best = None;
            let mut rank = [0; 9];
            let mut reason = OTHER;
            let mut waiting = starting;
            windows.sort_unstable_by_key(|&pid| Some(pid) != route.used);
            let several = windows.len() > 1;
            for pid in windows {
                let pinned = route.used == Some(pid);
                let until = if several && !pinned {
                    end.min(Instant::now() + Duration::from_millis(200))
                } else {
                    end
                };
                match route.probe(scope, pid, until) {
                    Ok((hello, pipe)) if pinned && hello[0] == 1 => return Ok(pipe),
                    Ok((hello, pipe)) if best.is_none() || hello > rank => {
                        rank = hello;
                        best = Some((pid, pipe));
                    }
                    Ok(_) | Err(OTHER) => (),
                    Err(STARTING) => waiting = true,
                    Err(CLOSED) => {
                        if reason == OTHER {
                            reason = CLOSED;
                        }
                    }
                    Err(e) => {
                        reason = e;
                        if pinned {
                            break;
                        }
                    }
                }
            }
            if let Some((pid, mut pipe)) = best {
                if rank[0] == 1 {
                    if route.used.replace(pid).is_some() {
                        route.changes += 1;
                        return Err(CHANGED);
                    }
                    return Ok(pipe);
                }
                if !waiting && matches!(reason, OTHER | CLOSED) {
                    pipe.write_all(&[1])
                        .and_then(|_| read(&pipe, &mut [0], end))
                        .map_err(|_| UNAVAILABLE)?;
                    return Err(OFF);
                }
            }
            if !waiting {
                return Err(if loading && reason == UNAVAILABLE {
                    STARTING
                } else {
                    reason
                });
            }
            loading = true;
        }
        thread::sleep(Duration::from_millis(30));
    }
    Err(STARTING)
}

/// Keep each window test and its helper separate from other tests and real windows.
#[cfg(feature = "window-tests")]
pub fn test_pair() -> io::Result<(Channel, impl FnOnce())> {
    let key = format!("channel-test-{}", process::id());
    let window = Channel::listen(&key, false)?.unwrap();
    Ok((window, move || {
        stdio_for(&key, |_| panic!("test window missing"))
    }))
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
    let (first, mut turn) = mpsc::channel();
    first.send(Route::default()).unwrap();
    let checked = Arc::new(Mutex::new(0));
    let (mut buffered, mut known) = (0, 0);
    let busy = Arc::new(AtomicUsize::new(0));
    let mut input = io::stdin().lock();
    let output = |value: Value| {
        let mut out = io::stdout().lock();
        let _ = writeln!(out, "{value}").and_then(|_| out.flush());
    };
    loop {
        // Calls read together precede any reply to one of them.
        if buffered == 0 {
            let Ok(bytes) = input.fill_buf() else { break };
            buffered = bytes.len();
            known = *checked.lock().unwrap();
        }
        let mut line = Vec::new();
        let Ok(n) = (&mut input).take(MAX_BODY + 2).read_until(b'\n', &mut line) else {
            break;
        };
        if n == 0 {
            break;
        }
        buffered = buffered.saturating_sub(n);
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
        let tool = serde_json::from_slice::<Value>(&line).ok().and_then(|v| {
            if v["method"] != "tools/call" || v.get("id").is_none() {
                return None;
            }
            super::COMMANDS
                .iter()
                .find(|c| v["params"]["name"] == c.name)
        });
        if tool.is_none() || busy.load(Ordering::Relaxed) >= MAX_AT_ONCE {
            if let Some(value) = respond(&line, |_, _| {
                Err("The helper is busy. Nothing was sent. Try again shortly.".into())
            }) {
                output(value);
            }
            continue;
        }
        let (scope, launch, busy) = (scope.clone(), launch.clone(), busy.clone());
        // Pass the route in input order. Only discovery waits for the preceding call.
        let (pass, next) = mpsc::channel();
        let before = std::mem::replace(&mut turn, next);
        let checked = checked.clone();
        let project = tool.is_some_and(|c| c.name == "project_state");
        busy.fetch_add(1, Ordering::Relaxed);
        thread::spawn(move || {
            let now = Instant::now();
            let mut route = before.recv().unwrap();
            let pipe = if !project && known != route.changes {
                Err(CHANGED)
            } else {
                scope
                    .as_ref()
                    .as_ref()
                    .map_err(|_| UNAVAILABLE)
                    .and_then(|s| choose(s, now + QUICK, &mut route, &*launch))
            };
            let changes = route.changes;
            let _ = pass.send(route);
            let answer = pipe.and_then(|pipe| {
                // No discovery, restart or retry after this point.
                send(&pipe, &line, Instant::now() + QUICK).map_err(|_| LOST)?;
                let data =
                    receive(&pipe, MAX_REPLY, now + Duration::from_secs(44)).map_err(|_| LOST)?;
                serde_json::from_slice(&data).map_err(|_| LOST)
            });
            let reply = match answer {
                Ok(value) => Some(value),
                Err(why) => respond(&line, |_, _| Err(why.into())),
            };
            if let Some(value) = reply {
                if project && known != changes && value["result"]["isError"] == false {
                    // Keep reading calls while a large reply drains. Only the newline
                    // and the change it confirms must be seen together by the reader.
                    let mut out = io::stdout().lock();
                    if write!(out, "{value}").and_then(|_| out.flush()).is_ok() {
                        let mut done = checked.lock().unwrap();
                        if writeln!(out).and_then(|_| out.flush()).is_ok() {
                            *done = changes.max(*done);
                        }
                    }
                } else {
                    output(value);
                }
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

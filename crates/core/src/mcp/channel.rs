//! One local pipe per window. A fresh connection carries at most one call.
use super::{MAX_AT_ONCE, MAX_BODY, Message, Server, dispatch, respond};
use interprocess::os::windows::{
    ToWtf16,
    named_pipe::{PipeListener, PipeListenerOptions, PipeStream, pipe_mode::Bytes},
    security_descriptor::SecurityDescriptor,
};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, Read, Write},
    os::windows::{fs::OpenOptionsExt, io::OwnedHandle},
    process::{self, Command, Stdio},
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

#[derive(PartialEq)]
struct Login {
    user: String,
    session: u32,
    logon: String,
}
fn login(p: &HPROCESS) -> Option<Login> {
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
    let TokenInfo::SessionId(session) = t
        .GetTokenInformation(co::TOKEN_INFORMATION_CLASS::SessionId)
        .ok()?
    else {
        return None;
    };
    let TokenInfo::User(user) = t
        .GetTokenInformation(co::TOKEN_INFORMATION_CLASS::User)
        .ok()?
    else {
        return None;
    };
    Some(Login {
        user: winsafe::ConvertSidToStringSid(user.User.Sid()?).ok()?,
        session: *session,
        logon: winsafe::ConvertSidToStringSid(group.Sid()?).ok()?,
    })
}

struct Scope {
    login: Login,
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
            prefix: format!("{key}-{}-{}-", login.logon, login.session),
            login,
            image,
        })
    }
    fn verify(&self, pid: u32, session: u32) -> io::Result<()> {
        if session == self.login.session
            && let Ok(peer) =
                HPROCESS::OpenProcess(co::PROCESS::QUERY_LIMITED_INFORMATION, false, pid)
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
        let acl = format!("D:P(A;;GRGW;;;{})", self.login.logon)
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
    fn windows(&self) -> io::Result<Vec<u32>> {
        let mut found = Vec::new();
        for item in fs::read_dir(r"\\.\pipe\")? {
            let name = item?.file_name();
            if let Some(s) = name.to_string_lossy().strip_prefix(&self.prefix)
                && let Ok(pid) = s.parse()
            {
                found.push(pid);
            }
        }
        Ok(found)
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
        self.verify(pid, pipe.server_session_id()?)?;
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
/// Kept by the window even when the person has not enabled access.
#[derive(Clone, Default)]
pub struct Channel(Arc<Mutex<Option<Access>>>);
impl Channel {
    pub fn open() -> io::Result<Self> {
        Self::listen(NAME)
    }
    fn listen(key: &str) -> io::Result<Self> {
        let scope = Scope::new(key)?;
        let listener = scope.bind(scope.path(process::id()))?;
        let channel = Self::default();
        let access = Arc::downgrade(&channel.0);
        thread::spawn(move || {
            let busy = Arc::new(AtomicUsize::new(0));
            while let Ok(pipe) = listener.accept() {
                let Some(state) = access.upgrade() else { break };
                if busy.load(Ordering::Relaxed) >= MAX_AT_ONCE
                    || pipe
                        .client_process_id()
                        .and_then(|pid| scope.verify(pid, pipe.client_session_id()?))
                        .is_err()
                {
                    continue;
                }
                let current = state.lock().unwrap().clone();
                let active = busy.clone();
                active.fetch_add(1, Ordering::Relaxed);
                thread::spawn(move || {
                    let _ = serve(&pipe, current);
                    active.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        Ok(channel)
    }
    pub fn allow(&self, server: &Server) {
        *self.0.lock().unwrap() = Some(Access {
            window: server.window.clone(),
            stopped: server.stop.clone(),
        });
    }
}
fn serve(mut pipe: &Pipe, current: Option<Access>) -> io::Result<()> {
    pipe.set_nonblocking(true)?;
    let Some(access) = current.filter(|a| !a.stopped.load(Ordering::Acquire)) else {
        return pipe.write_all(&[0]);
    };
    pipe.write_all(&[1])?;
    let body = receive(pipe, MAX_BODY as usize, Instant::now() + QUICK)?;
    let denied = || respond(&body, |_, _| Err(OFF.into()));
    let mut answer = if access.stopped.load(Ordering::Acquire) {
        denied()
    } else {
        dispatch(&body, &*access.window, Duration::from_secs(40))
    };
    if access.stopped.load(Ordering::Acquire) {
        answer = denied();
    }
    if let Some(value) = answer {
        let data = serde_json::to_vec(&value)?;
        if data.len() > MAX_REPLY {
            return Err(io::ErrorKind::InvalidData.into());
        }
        send(pipe, &data, Instant::now() + Duration::from_secs(3))?;
    }
    Ok(())
}

fn forward(scope: &Scope, body: &[u8], launch: &dyn Fn() -> Command) -> io::Result<Value> {
    let now = Instant::now();
    let end = now + QUICK;
    let mut gate = None;
    let windows = loop {
        let found = scope.windows()?;
        if !found.is_empty() {
            break found;
        }
        if now.elapsed() >= QUICK {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if gate.is_none()
            && let Ok(lock) = scope.bind(scope.path("starting"))
        {
            gate = Some(lock);
            if scope.windows()?.is_empty() {
                launch()
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?;
            }
        }
        thread::sleep(PAUSE);
    };
    drop(gate);
    let mut chosen = None;
    for pid in windows {
        let pipe = scope.connect(pid, end)?;
        let mut ready = [0];
        read(&pipe, &mut ready, end)?;
        if ready == [1] && chosen.replace(pipe).is_some() {
            return Err(io::Error::other("Allow agent access in just one window."));
        }
    }
    let Some(pipe) = chosen else {
        return Err(io::Error::other(OFF));
    };
    // No discovery, restart or retry after this point.
    send(&pipe, body, end)?;
    let data = receive(&pipe, MAX_REPLY, now + Duration::from_secs(44))?;
    Ok(serde_json::from_slice(&data)?)
}

pub fn stdio() {
    let Ok(exe) = env::current_exe() else { return };
    stdio_for(NAME, move || Command::new(&exe))
}
fn stdio_for(key: &str, launch: impl Fn() -> Command + Send + Sync + 'static) {
    let scope = Arc::new(Scope::new(key));
    let launch = Arc::new(launch);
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
        let complete = line.pop() == Some(b'\n');
        if !complete && input.skip_until(b'\n').is_err() {
            break;
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        if !complete || line.len() as u64 > MAX_BODY {
            output(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Message too long"}}),
            );
            continue;
        }
        let call = serde_json::from_slice::<Value>(&line)
            .is_ok_and(|v| v["method"] == "tools/call" && v.get("id").is_some());
        if !call || busy.load(Ordering::Relaxed) >= MAX_AT_ONCE {
            if let Some(value) = respond(&line, |_, _| Err("The helper is busy.".into())) {
                output(value)
            }
            continue;
        }
        let (scope, launch, busy) = (scope.clone(), launch.clone(), busy.clone());
        busy.fetch_add(1, Ordering::Relaxed);
        thread::spawn(move || {
            let reply = match scope
                .as_ref()
                .as_ref()
                .map_err(|_| io::Error::other("Cannot identify this Windows session."))
                .and_then(|s| forward(s, &line, &*launch))
            {
                Ok(value) => Some(value),
                Err(e) => {
                    let why = if e.kind() == io::ErrorKind::Other {
                        e.to_string()
                    } else {
                        LOST.into()
                    };
                    respond(&line, |_, _| Err(why.clone()))
                }
            };
            if let Some(value) = reply {
                output(value)
            }
            busy.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

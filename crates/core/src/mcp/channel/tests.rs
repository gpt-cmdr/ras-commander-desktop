use super::super::{Message, Reply, Server};
use super::*;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn command(role: &str, dir: &std::path::Path) -> Command {
    let mut c = Command::new(if role == "copy" || role == "client" {
        dir.join("copy.exe")
    } else {
        env::current_exe().unwrap()
    });
    c.args(["--exact", "mcp::channel::tests::child", "--nocapture"])
        .env("CHANNEL_ROLE", role)
        .env("CHANNEL_DIR", dir);
    c
}

#[test]
fn child() {
    let Some(role) = env::var_os("CHANNEL_ROLE") else {
        return;
    };
    let dir = PathBuf::from(env::var_os("CHANNEL_DIR").unwrap());
    let key = dir.file_name().unwrap().to_str().unwrap().to_owned();
    if role == "helper" {
        stdio_for(&key, move |_| {
            // Count launch attempts even if one window appears before the other.
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("starts"))
                .unwrap()
                .write_all(b"x")
                .unwrap();
            thread::sleep(Duration::from_millis(200));
            command("auto", &dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            Ok(())
        });
        std::process::exit(0)
    }
    if role == "client" {
        let scope = Scope::new(&key).unwrap();
        let mut pipe =
            Pipe::connect_by_path(scope.path(env::var("CHANNEL_CLAIM").unwrap())).unwrap();
        assert!(!matches!(pipe.read(&mut [0]), Ok(1)));
        return;
    }
    if role == "auto" && dir.join("slow").exists() {
        thread::sleep(Duration::from_secs(3));
    }
    if let Some(pid) = env::var_os("CHANNEL_CLAIM") {
        let scope = Scope::new(&key).unwrap();
        let _claimed = scope.bind(scope.path(pid.to_str().unwrap())).unwrap();
        fs::write(dir.join("claimed"), []).unwrap();
        until(|| !dir.exists());
        return;
    }
    let Some(channel) = Channel::listen(&key, role == "auto").unwrap() else {
        return;
    };
    if role == "loading" {
        until(|| dir.join("loaded").exists());
    }
    let server = Server::start(|| {}).unwrap();
    if role != "off" && role != "auto" {
        channel.allow(&server);
    }
    let wake = dir.join("knock");
    channel.ready(move || fs::write(&wake, []).unwrap());
    let name = role.to_str().unwrap();
    let record = dir.join(format!("{}-{name}", std::process::id()));
    fs::write(&record, []).unwrap();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(25) && dir.exists() && !dir.join("close").exists() {
        for msg in server.messages() {
            if let Message::Call {
                reply, name: tool, ..
            } = msg
            {
                fs::OpenOptions::new()
                    .append(true)
                    .open(&record)
                    .unwrap()
                    .write_all(b"x")
                    .unwrap();
                if tool == "start_run" {
                    while !dir.join("resume").is_file()
                        && dir.exists()
                        && start.elapsed() < Duration::from_secs(25)
                    {
                        if dir.join("off").exists() {
                            server.stop();
                            channel.deny();
                            fs::write(dir.join("stopped"), []).unwrap();
                        }
                        thread::sleep(Duration::from_millis(5))
                    }
                }
                let _ = reply.send(Ok(Reply {
                    value: json!({"project":name}),
                    png: Some(vec![1; if tool == "snapshot" { 1 << 20 } else { 3 }]),
                }));
            }
        }
        thread::sleep(Duration::from_millis(5))
    }
}

struct Client(Child, BufReader<ChildStdout>);
impl Client {
    fn send(&mut self, body: &str) {
        writeln!(self.0.stdin.as_mut().unwrap(), "{body}").unwrap();
    }
    fn read(&mut self) -> Value {
        loop {
            let mut s = String::new();
            assert_ne!(
                self.1.read_line(&mut s).unwrap(),
                0,
                "helper exited without answering"
            );
            if let Some(i) = s.find('{') {
                return serde_json::from_str(&s[i..]).unwrap();
            }
        }
    }
    fn call(&mut self) -> Value {
        self.send(STATE);
        self.read()
    }
    fn close(mut self) {
        let before = Instant::now();
        self.0.stdin.take();
        until(|| self.0.try_wait().unwrap().is_some());
        assert!(before.elapsed() < Duration::from_secs(2));
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn until(mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out");
        thread::sleep(Duration::from_millis(10))
    }
}
struct Trial(PathBuf);
impl Trial {
    fn new() -> Self {
        let path = env::temp_dir().join(format!("channel-{}", getrandom::u64().unwrap()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn scope(&self) -> Scope {
        Scope::new(self.0.file_name().unwrap().to_str().unwrap()).unwrap()
    }
    fn helper(&self) -> Client {
        let mut c = command("helper", &self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = c.stdout.take().unwrap();
        Client(c, BufReader::new(out))
    }
    fn window(&self, name: &str) -> (Child, PathBuf) {
        let c = command(name, &self.0)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let file = self.0.join(format!("{}-{name}", c.id()));
        until(|| file.exists());
        (c, file)
    }
}
impl Drop for Trial {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const STATE: &str = r#"{"id":7,"method":"tools/call","params":{"name":"project_state"}}"#;
const ASK: &str = r#"{"id":8,"method":"tools/call","params":{"name":"start_run"}}"#;

#[test]
fn two_helpers_start_one_window() {
    let t = Trial::new();
    let (mut a, mut b) = (t.helper(), t.helper());
    a.send(STATE);
    b.send(STATE);
    for reply in [a.read(), b.read()] {
        assert_eq!(reply["result"]["content"][0]["text"], OFF, "{reply}");
    }
    assert_eq!(fs::read(t.0.join("starts")).unwrap(), b"x");
    a.close();
    b.close();
}
#[test]
fn only_the_allowed_window_and_never_a_guess() {
    let t = Trial::new();
    let (mut off, file) = t.window("off");
    let mut h = t.helper();
    let denied = h.call();
    assert_eq!(
        denied["result"]["content"][0]["text"],
        "The person hasn't allowed agents yet"
    );
    assert!(!denied.to_string().contains("project"));
    assert!(t.0.join("knock").is_file());
    let (mut a, _) = t.window("first");
    assert!(h.call().to_string().contains("first"));
    let (mut b, path) = t.window("second");
    assert_eq!(h.call()["result"]["isError"], true);
    assert!(fs::read(path).unwrap().is_empty() && fs::read(file).unwrap().is_empty());
    a.kill().unwrap();
    a.wait().unwrap();
    assert!(h.call().to_string().contains("second"));
    for c in [&mut off, &mut b] {
        c.kill().unwrap();
        c.wait().unwrap();
    }
    h.close();
}
#[test]
fn no_replay_after_a_kill_and_no_wait_on_eof() {
    let t = Trial::new();
    let (mut a, file) = t.window("first");
    let mut h = t.helper();
    h.send(ASK);
    until(|| fs::read(&file).unwrap() == b"x");
    a.kill().unwrap();
    a.wait().unwrap();
    let (mut b, file) = t.window("second");
    fs::write(t.0.join("resume"), []).unwrap();
    let error = h.read();
    fs::remove_file(t.0.join("resume")).unwrap();
    assert_eq!(error["id"], 8);
    assert!(error.to_string().contains("lost"), "{error}");
    assert!(h.call().to_string().contains("second"));
    assert_eq!(fs::read(&file).unwrap(), b"x");
    h.send(ASK);
    until(|| fs::read(&file).unwrap() == b"xx");
    h.close();
    b.kill().unwrap();
    b.wait().unwrap();
}
#[test]
fn malformed_and_oversize_lines_are_not_dispatched() {
    let t = Trial::new();
    let mut h = t.helper();
    let start = Instant::now();
    h.send(r#"{"id":1,"method":"initialize"}"#);
    assert!(h.read()["result"]["protocolVersion"].is_string());
    assert!(start.elapsed() < Duration::from_secs(2));
    h.send("{");
    assert_eq!(h.read()["error"]["code"], -32700);
    h.send(&format!("{STATE}{}", " ".repeat(90000)));
    assert_eq!(h.read()["error"]["code"], -32600);
    assert_eq!(fs::read_dir(&t.0).unwrap().count(), 0);
    h.send(r#"{"id":2,"method":"tools/list"}"#);
    assert_eq!(h.read()["result"]["tools"].as_array().unwrap().len(), 6);
    h.close();
}

#[test]
fn another_listener_cannot_share_the_name() {
    let t = Trial::new();
    let key = t.0.file_name().unwrap().to_str().unwrap();
    let mut other = command("other", &t.0)
        .env("CHANNEL_CLAIM", process::id().to_string())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    until(|| t.0.join("claimed").exists());
    let scope = Scope::new(key).unwrap();
    let refused = scope.connect(process::id(), Instant::now() + QUICK);
    assert!(matches!(refused,Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
    assert!(Channel::listen(key, false).is_err());
    other.kill().unwrap();
    other.wait().unwrap();
}
#[test]
fn turning_off_withholds_a_pending_answer() {
    let t = Trial::new();
    let (mut a, file) = t.window("first");
    let mut h = t.helper();
    h.send(ASK);
    until(|| fs::read(&file).unwrap() == b"x");
    fs::write(t.0.join("off"), []).unwrap();
    until(|| t.0.join("stopped").is_file());
    fs::write(t.0.join("resume"), []).unwrap();
    let reply = h.read();
    assert_eq!(reply["result"]["isError"], true);
    assert_eq!(
        reply["result"]["content"][0]["text"],
        "Agent access was switched off during this call."
    );
    h.close();
    a.kill().unwrap();
    a.wait().unwrap();
}

#[test]
fn verify_both_ends_even_if_the_pipe_name_matches() {
    let mut scope = Scope::new("test").unwrap();
    let pid = process::id();
    scope.verify(pid).unwrap();
    scope.image.push('x');
    assert!(scope.verify(pid).is_err());
    scope.image.pop();
    scope.login.push('x');
    assert!(scope.verify(pid).is_err());
}
#[test]
fn all_six_tools_and_an_image_larger_than_the_pipe_buffer() {
    let t = Trial::new();
    let (mut a, file) = t.window("first");
    fs::write(t.0.join("resume"), []).unwrap();
    let mut h = t.helper();
    for spec in crate::commands::COMMANDS {
        h.send(&json!({"id":2,"method":"tools/call","params":{"name":spec.name}}).to_string());
        let answer = h.read();
        assert_eq!(answer["result"]["isError"], false, "{}", spec.name);
        if spec.name == "snapshot" {
            assert_eq!(
                answer["result"]["content"][1]["data"]
                    .as_str()
                    .unwrap()
                    .len(),
                1398104
            );
        }
    }
    assert_eq!(fs::read(file).unwrap(), b"xxxxxx");
    h.close();
    a.kill().unwrap();
    a.wait().unwrap();
}

#[test]
fn other_program_at_either_end() {
    let t = Trial::new();
    fs::copy(env::current_exe().unwrap(), t.0.join("copy.exe")).unwrap();
    let (mut copy, _) = t.window("copy");
    let scope = t.scope();
    assert!(scope.connect(copy.id(), Instant::now() + QUICK).is_err());
    let mut h = t.helper();
    let only = h.call();
    let (mut ours, _) = t.window("ours");
    let both = h.call();
    let client = command("client", &t.0)
        .env("CHANNEL_CLAIM", ours.id().to_string())
        .status()
        .unwrap();
    for c in [&mut copy, &mut ours] {
        c.kill().unwrap();
        c.wait().unwrap();
    }
    assert!(client.success());
    assert!(only.to_string().contains("another copy"), "{only}");
    assert!(!t.0.join("starts").exists());
    assert!(both.to_string().contains("ours"), "{both}");
}

#[test]
fn slow_start_and_a_deliberate_close() {
    let t = Trial::new();
    fs::write(t.0.join("slow"), []).unwrap();
    let (mut a, mut b) = (t.helper(), t.helper());
    a.send(STATE);
    until(|| t.0.join("starts").exists());
    b.send(STATE);
    let first = a.read();
    let second = b.read();
    let third = b.call();
    assert_eq!(fs::read(t.0.join("starts")).unwrap(), b"x");
    for answer in [first, second] {
        assert!(
            answer.to_string().contains("starting")
                && answer.to_string().contains("Nothing was sent"),
            "{answer}"
        );
    }
    assert!(!third.to_string().contains("lost"));
    until(|| a.call().to_string().contains(OFF));
    fs::write(t.0.join("close"), []).unwrap();
    until(|| t.scope().windows().unwrap().0.is_empty());
    assert!(a.call().to_string().contains("closed"));
    assert_eq!(fs::read(t.0.join("starts")).unwrap(), b"x");
}

#[test]
fn wait_until_the_choice_is_known() {
    let t = Trial::new();
    let mut h = t.helper();
    let mut window = command("loading", &t.0).spawn().unwrap();
    let scope = t.scope();
    until(|| !scope.windows().unwrap().0.is_empty());
    let reply = h.call();
    fs::write(t.0.join("loaded"), []).unwrap();
    assert!(reply.to_string().contains("starting"), "{reply}");
    assert!(h.call().to_string().contains("loading"));
    window.kill().unwrap();
    window.wait().unwrap();
}

#[test]
fn unknown_tool_never_opens_a_window() {
    let t = Trial::new();
    let mut h = t.helper();
    h.send(&STATE.replace("project_state", "unknown"));
    assert_eq!(h.read()["error"]["code"], -32602);
    assert!(!t.0.join("starts").exists());
}

#[test]
fn eof_completes_the_last_line() {
    let t = Trial::new();
    let (mut w, _) = t.window("first");
    let mut h = t.helper();
    h.0.stdin
        .take()
        .unwrap()
        .write_all(STATE.as_bytes())
        .unwrap();
    let last = h.read();
    w.kill().unwrap();
    w.wait().unwrap();
    assert!(last.to_string().contains("first"), "{last}");
    h.close();
}

#[test]
fn a_late_automatic_start_steps_aside() {
    let t = Trial::new();
    let scope = t.scope();
    let _gate = scope.bind(scope.path("starting")).unwrap();
    let (mut window, _) = t.window("first");
    assert!(
        Channel::listen(t.0.file_name().unwrap().to_str().unwrap(), true)
            .unwrap()
            .is_none()
    );
    window.kill().unwrap();
    window.wait().unwrap();
}

#[test]
fn busy_at_each_end_before_sending() {
    let t = Trial::new();
    let (mut w, _) = t.window("first");
    let (mut a, mut b) = (t.helper(), t.helper());
    let scope = t.scope();
    let mut held = Vec::new();
    for _ in 0..MAX_AT_ONCE {
        let pipe = scope.connect(w.id(), Instant::now() + QUICK).unwrap();
        let mut status = [0];
        read(&pipe, &mut status, Instant::now() + QUICK).unwrap();
        assert_eq!(status, [1]);
        held.push(pipe);
    }
    assert!(b.call().to_string().contains("window is busy"));
    drop(held);
    until(|| b.call().to_string().contains("first"));
    for _ in 0..=MAX_AT_ONCE {
        a.send(ASK);
    }
    assert!(a.read().to_string().contains("helper is busy"));
    w.kill().unwrap();
    w.wait().unwrap();
}

#[test]
fn limits_and_switch_off_before_sending() {
    let t = Trial::new();
    let scope = t.scope();
    let (mut w, file) = t.window("first");
    let pipe = scope.connect(w.id(), Instant::now() + QUICK).unwrap();
    assert_eq!(
        read(&pipe, &mut [0], Instant::now()).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    read(&pipe, &mut [0], Instant::now() + QUICK).unwrap();
    let mut h = t.helper();
    h.send(ASK);
    until(|| fs::read(&file).unwrap() == b"x");
    fs::write(t.0.join("off"), []).unwrap();
    until(|| t.0.join("stopped").exists());
    fs::write(t.0.join("resume"), []).unwrap();
    send(&pipe, STATE.as_bytes(), Instant::now() + QUICK).unwrap();
    let reply = receive(&pipe, MAX_REPLY, Instant::now() + QUICK).unwrap();
    assert!(String::from_utf8(reply).unwrap().contains("switched off"));
    assert_eq!(fs::read(file).unwrap(), b"x");
    w.kill().unwrap();
    w.wait().unwrap();
}

#[test]
fn refuse_oversized_frames_before_reading_or_writing_the_body() {
    let t = Trial::new();
    let scope = t.scope();
    let listener = scope.bind(scope.path(process::id())).unwrap();
    let mut client = scope
        .connect(process::id(), Instant::now() + QUICK)
        .unwrap();
    let pipe = listener.accept().unwrap();
    pipe.set_nonblocking(true).unwrap();
    client
        .write_all(&(MAX_BODY as u32 + 1).to_le_bytes())
        .unwrap();
    let incoming = receive(&pipe, MAX_BODY as usize, Instant::now() + QUICK);
    let outgoing = send(&pipe, &vec![0; MAX_REPLY + 1], Instant::now());
    for error in [incoming.unwrap_err(), outgoing.unwrap_err()] {
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}

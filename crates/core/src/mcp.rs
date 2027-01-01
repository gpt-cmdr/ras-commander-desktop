//! Lets an agent on this computer call the window's [`commands`](crate::commands), over the Model
//! Context Protocol over HTTP or a local Windows pipe.
//!
//! The server listens on 127.0.0.1 only and answers only requests that carry its token, which is
//! new each time it starts and is never written to disk. Requests from web pages are refused: a
//! browser names the page in `Origin`, and a page that has pointed its own name at this address
//! gives that name in `Host`.

use crate::commands::{COMMANDS, Command};
use base64::Engine as _;
use serde_json::{Value, json};
use std::io::Read as _;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::Duration;
use tiny_http::{Header, Method, Request, Response};

#[cfg(windows)]
pub mod channel;

/// Protocol versions whose messages this server speaks, newest first.
const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
const MAX_BODY: u64 = 64 * 1024;
const MAX_AT_ONCE: usize = 8;
/// Longest wait for the window: reading a large mesh for the map takes a while.
const WINDOW_TIMEOUT: Duration = Duration::from_secs(120);

/// How to use the commands together; clients give it to the agent.
const INSTRUCTIONS: &str = include_str!("../../../skills/ras-commander-desktop/SKILL.md");

/// What a command gives back.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reply {
    pub value: Value,
    pub png: Option<Vec<u8>>,
}

impl From<Value> for Reply {
    fn from(value: Value) -> Self {
        Self { value, png: None }
    }
}

/// Something for the window to act on or show.
pub enum Message {
    Call {
        command: Command,
        /// As the agent sent them, for the log.
        arguments: Value,
        name: String,
        reply: Sender<Result<Reply, String>>,
    },
    /// A request that was turned away, and why.
    Rejected(String),
}

/// Answers one JSON-RPC message; `None` for a notification, which has no answer.
fn respond(body: &[u8], call: impl Fn(&str, &Value) -> Result<Reply, String>) -> Option<Value> {
    let error = |id: &Value, code: i32, message: String| {
        Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}))
    };
    let Ok(message) = serde_json::from_slice::<Value>(body) else {
        return error(&Value::Null, -32700, "not JSON".into());
    };
    let Some(method) = message["method"].as_str() else {
        return error(&Value::Null, -32600, "not a request".into());
    };
    let id = message.get("id")?;
    let params = &message["params"];
    let result = match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = VERSIONS.into_iter().find(|v| *v == asked);
            json!({
                "protocolVersion": version.unwrap_or(VERSIONS[0]),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "ras-commander-desktop", "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": COMMANDS.iter().map(|c| json!({
            "name": c.name,
            "description": c.summary,
            "inputSchema": c.schema(),
            "annotations": {"readOnlyHint": c.read_only, "destructiveHint": false,
                            "openWorldHint": false},
        })).collect::<Vec<_>>()}),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            if !COMMANDS.iter().any(|c| c.name == name) {
                return error(id, -32602, format!("no tool named {name}"));
            }
            match call(name, &params["arguments"]) {
                Ok(reply) => {
                    let mut content =
                        vec![json!({"type": "text", "text": reply.value.to_string()})];
                    if let Some(png) = reply.png {
                        let data = base64::engine::general_purpose::STANDARD.encode(png);
                        content
                            .push(json!({"type": "image", "mimeType": "image/png", "data": data}));
                    }
                    json!({"content": content, "isError": false})
                }
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            }
        }
        _ => return error(id, -32601, format!("no method named {method}")),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// Compares without stopping at the first difference, whose timing would give the token away.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// Why a request may not come in: an HTTP status and a reason.
fn turned_away(request: &Request, port: u16, token: &str) -> Option<(u16, &'static str)> {
    let header = |name: &'static str| {
        let mut all = request.headers().iter();
        all.find(|h| h.field.equiv(name)).map(|h| h.value.as_str())
    };
    if header("Origin").is_some() {
        return Some((403, "it came from a web page"));
    }
    let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !header("Host").is_some_and(|h| hosts.iter().any(|x| x == h)) {
        return Some((403, "it was addressed to another host"));
    }
    let given = header("Authorization").and_then(|h| h.strip_prefix("Bearer "));
    if !given.is_some_and(|g| same(g, token)) {
        return Some((401, "it did not carry the right token"));
    }
    if request.url() != "/mcp" {
        return Some((404, "it asked for another address"));
    }
    if *request.method() != Method::Post {
        // This server starts no messages of its own, so it offers no stream to listen on.
        return Some((405, ""));
    }
    if request.body_length().is_none_or(|n| n as u64 > MAX_BODY) {
        return Some((413, "it was too long"));
    }
    None
}

fn dispatch(body: &[u8], window: &dyn Fn(Message), timeout: Duration) -> Option<Value> {
    respond(body, |name, arguments| {
        let command = Command::parse(name, arguments)?;
        let (reply, answered) = channel();
        window(Message::Call {
            command,
            arguments: arguments.clone(),
            name: name.into(),
            reply,
        });
        answered.recv_timeout(timeout).unwrap_or_else(|e| {
            Err(match e {
                RecvTimeoutError::Timeout => {
                    "The window did not answer in time. It may still be done.".into()
                }
                RecvTimeoutError::Disconnected => {
                    "the window gave this up without an answer".into()
                }
            })
        })
    })
}

fn answer(mut request: Request, port: u16, token: &str, window: &dyn Fn(Message)) {
    if let Some((status, why)) = turned_away(&request, port, token) {
        if !why.is_empty() {
            window(Message::Rejected(format!("Request refused: {why}.")));
        }
        let _ = request.respond(Response::empty(status));
        return;
    }
    let mut body = Vec::new();
    let read = request.as_reader().take(MAX_BODY).read_to_end(&mut body);
    if read.is_err() {
        return;
    }
    let reply = dispatch(&body, window, WINDOW_TIMEOUT);
    let _ = match reply {
        None => request.respond(Response::empty(202)),
        Some(value) => {
            let json = Header::from_bytes("Content-Type", "application/json").expect("a header");
            request.respond(Response::from_string(value.to_string()).with_header(json))
        }
    };
}

/// A running server. It stops when dropped.
pub struct Server {
    #[cfg(windows)]
    window: Arc<dyn Fn(Message) + Send + Sync>,
    port: u16,
    token: String,
    messages: Receiver<Message>,
    stop: Arc<AtomicBool>,
    done: Receiver<()>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Starts on a free port; `wake` is called when there is a message to take, and at the end.
    pub fn start(wake: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        Self::routed(wake, |_| false)
    }

    /// A call answered by a worker does not have to wait for another frame.
    pub fn routed(
        wake: impl Fn() + Send + Sync + 'static,
        route: impl Fn(&Message) -> bool + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let failed = |e: &dyn std::fmt::Display| format!("agent access could not start: {e}");
        let http = tiny_http::Server::http((Ipv4Addr::LOCALHOST, 0)).map_err(|e| failed(&e))?;
        let port = http.server_addr().to_ip().map_or(0, |a| a.port());
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| failed(&e))?;
        let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        let (tx, messages) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (flag, secret) = (stop.clone(), Arc::new(token.clone()));
        let wake = Arc::new(wake);
        let (done_tx, done) = channel();
        let at_the_end = wake.clone();
        let window = Arc::new(move |message| {
            if !route(&message) {
                let _ = tx.send(message);
            }
            wake();
        });
        let send = window.clone();
        let serve = move || {
            let busy = Arc::new(AtomicUsize::new(0));
            while !flag.load(Ordering::Acquire) {
                let request = match http.recv_timeout(Duration::from_millis(100)) {
                    Ok(Some(request)) => request,
                    Ok(None) => continue,
                    // It takes no calls any more.
                    Err(_) => break,
                };
                if busy.fetch_add(1, Ordering::Relaxed) >= MAX_AT_ONCE {
                    busy.fetch_sub(1, Ordering::Relaxed);
                    let _ = request.respond(Response::empty(503));
                    continue;
                }
                let window = send.clone();
                let (busy, secret) = (busy.clone(), secret.clone());
                std::thread::spawn(move || {
                    answer(request, port, &secret, &*window);
                    busy.fetch_sub(1, Ordering::Relaxed);
                });
            }
        };
        let thread = std::thread::spawn(move || crate::tell(done_tx, serve, || at_the_end()));
        Ok(Self {
            #[cfg(windows)]
            window,
            port,
            token,
            messages,
            stop,
            done,
            thread: Some(thread),
        })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn messages(&self) -> Vec<Message> {
        self.messages.try_iter().collect()
    }

    /// Tells it to stop, without waiting for that.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    /// Whether it has ended.
    pub fn is_done(&self) -> bool {
        !matches!(self.done.try_recv(), Err(TryRecvError::Empty))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::net::TcpStream;

    fn ask(method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params});
        let call = |name: &str, _: &Value| match name {
            "view_map" => Ok(Reply {
                value: json!({"shown": "a"}),
                png: Some(vec![1, 2, 3]),
            }),
            _ => Err("no project is open".to_owned()),
        };
        respond(body.to_string().as_bytes(), call).unwrap()
    }

    #[test]
    fn a_server_that_ends_wakes_whoever_looks_and_is_over_by_then() {
        let (woke, wakes) = channel();
        let server = Server::start(move || woke.send(()).unwrap()).unwrap();
        assert!(!server.is_done());
        server.stop();
        wakes.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(server.is_done() && server.is_done());
    }

    #[test]
    fn the_protocol_answers() {
        let hello = ask("initialize", json!({"protocolVersion": "2025-06-18"}));
        assert_eq!(hello["id"], 7);
        assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(
            hello["result"]["serverInfo"]["name"],
            "ras-commander-desktop"
        );
        let instructions = hello["result"]["instructions"].as_str().unwrap();
        assert!(instructions.contains("RAS Commander Desktop"));
        assert!(
            instructions.contains(
                "Only the person turns access on or off, and only the person allows a run."
            )
        );
        assert!(!instructions.contains("your click"));
        let newer = ask("initialize", json!({"protocolVersion": "2999-01-01"}));
        assert_eq!(newer["result"]["protocolVersion"], VERSIONS[0]);
        let tools = ask("tools/list", json!({}));
        let tools = tools["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), COMMANDS.len());
        assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));
        let map = ask("tools/call", json!({"name": "view_map"}));
        assert_eq!(map["result"]["content"][1]["data"], "AQID");
        let failed = ask("tools/call", json!({"name": "project_state"}));
        assert_eq!(failed["result"]["isError"], true);
        assert_eq!(
            ask("tools/call", json!({"name": "rm"}))["error"]["code"],
            -32602
        );
        assert_eq!(ask("resources/list", json!({}))["error"]["code"], -32601);
        let none = |_: &str, _: &Value| Ok(Reply::default());
        let note = br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(respond(note, none), None);
        assert_eq!(respond(b"{", none).unwrap()["error"]["code"], -32700);
        assert_eq!(respond(b"[]", none).unwrap()["error"]["code"], -32600);
    }

    fn send(port: u16, headers: &str, body: &str) -> String {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        write!(
            s,
            "POST /mcp HTTP/1.1\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut text = String::new();
        s.read_to_string(&mut text).unwrap();
        text
    }

    #[test]
    fn only_a_local_program_with_the_token_gets_in() {
        let server = Server::start(|| {}).unwrap();
        let host = format!("Host: 127.0.0.1:{}\r\n", server.port);
        let auth = format!("Authorization: Bearer {}\r\n", server.token());
        let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let good = send(server.port, &format!("{host}{auth}"), ping);
        assert!(good.starts_with("HTTP/1.1 200"), "{good}");
        assert!(good.contains(r#""result":{}"#), "{good}");
        assert!(server.messages().is_empty());
        for (headers, status) in [
            (host.clone(), 401),
            (format!("{host}Authorization: Bearer wrong\r\n"), 401),
            (format!("{host}{auth}Origin: https://example.com\r\n"), 403),
            (format!("Host: example.com\r\n{auth}"), 403),
        ] {
            let bad = send(server.port, &headers, ping);
            assert!(bad.starts_with(&format!("HTTP/1.1 {status}")), "{bad}");
            assert!(matches!(server.messages()[..], [Message::Rejected(_)]));
        }
        let long = " ".repeat(MAX_BODY as usize + 1);
        let bad = send(server.port, &format!("{host}{auth}"), &long);
        assert!(bad.starts_with("HTTP/1.1 413"), "{bad}");
        let other = Server::start(|| {}).unwrap();
        assert_ne!(server.token(), other.token());
    }

    #[test]
    fn a_call_waits_for_the_window() {
        let server = Server::start(|| {}).unwrap();
        let headers = format!(
            "Host: localhost:{}\r\nAuthorization: Bearer {}\r\n",
            server.port,
            server.token()
        );
        let headers = headers.as_str();
        let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"select_plan","arguments":{"plan":"p04"}}}"#;
        std::thread::scope(|scope| {
            let port = server.port;
            let client = scope.spawn(move || send(port, headers, call));
            let message = server
                .messages
                .recv_timeout(Duration::from_secs(20))
                .unwrap();
            let Message::Call { command, reply, .. } = message else {
                panic!("not a call")
            };
            assert_eq!(
                command,
                Command::SelectPlan {
                    plan: Some("p04".into())
                }
            );
            reply.send(Ok(json!({"selected": "p04"}).into())).unwrap();
            assert!(client.join().unwrap().contains("selected"));
            // One that is dropped is told at once, and not that the time is up.
            let client = scope.spawn(move || send(port, headers, call));
            let message = server.messages.recv_timeout(Duration::from_secs(20));
            drop(message.unwrap());
            assert!(client.join().unwrap().contains("without an answer"));
        });
    }
}

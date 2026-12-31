//! RAS Commander owns the inventory, verification and publication of a project copy.
use crate::native::{Temporary, quiet};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub type Blockers = BTreeMap<String, Vec<String>>;

#[derive(Serialize)]
pub struct Request {
    pub project: PathBuf,
    pub plans: Option<Vec<String>>,
    pub full: bool,
    pub destination: Option<PathBuf>,
    pub reviewed: Option<String>,
    pub make_anyway: bool,
}

#[derive(Debug, Deserialize)]
pub struct Sizes {
    pub none: u64,
    pub full: u64,
}

#[derive(Debug, Deserialize)]
pub struct Inventory {
    pub fingerprint: String,
    #[serde(skip)]
    pub snapshot_bytes: u64,
    pub answer: String,
    pub blocked: Blockers,
    pub files: usize,
    pub outside: usize,
    pub sizes: Sizes,
    pub missing: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Finished {
    pub project: PathBuf,
    pub inventory: Inventory,
    pub changed: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Answer {
    Inventory(Inventory),
    Done(Finished),
    Changed(Inventory),
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Line {
    Doing(String),
    Alive(bool),
    Staging(PathBuf),
    Error(String),
    #[serde(untagged)]
    Answer(Answer),
}

pub struct Work {
    stop: Arc<AtomicBool>,
    closing: Arc<AtomicBool>,
    doing: Arc<Mutex<String>>,
    thread: Option<JoinHandle<Result<Answer, String>>>,
    pub copying: bool,
    // The close dialog also needs this after the worker has ended.
    unfinished: Arc<AtomicBool>,
}

const FAILED: &str = "Python didn't confirm the result. Check the folder and your RAS Commander installation before trying again.";

impl Work {
    pub fn start(python: PathBuf, request: Request) -> Self {
        Self::including_snapshots(python, request, false)
    }
    pub fn including_snapshots(python: PathBuf, request: Request, snapshots: bool) -> Self {
        let copying = request.destination.is_some();
        let stop = Arc::new(AtomicBool::new(false));
        let closing = Arc::new(AtomicBool::new(false));
        let exiting = closing.clone();
        let doing = Arc::new(Mutex::new("Checking the plans…".to_owned()));
        let (flag, status) = (stop.clone(), doing.clone());
        let unfinished = Arc::new(AtomicBool::new(false));
        let left = unfinished.clone();
        let thread = thread::spawn(move || {
            let _job = crate::solvers::ordinary_job()?;
            let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-copy")
                .map_err(|_| "Check that you can write to your temporary folder.")?;
            // An argument can be too short for all the reasons in a large project.
            let write = |name: &str, data: &[u8]| {
                std::fs::write(dir.0.join(name), data)
                    .map_err(|_| "Couldn't save the choices. Check the space on your drive.")
            };
            write("bridge.py", include_bytes!("copy.py"))?;
            write(
                "request.json",
                &serde_json::to_vec(&request).map_err(|_| FAILED)?,
            )?;
            let child = quiet(&python)
                .current_dir(&dir.0)
                .args(["bridge.py", "request.json"])
                .env("PYTHON_MANAGER_AUTOMATIC_INSTALL", "false")
                .env("PYTHONUTF8", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| {
                    "Couldn't start Python. Check the Python choice in Engine files (at the top, left \
                     of Agent access)."
                })?;
            let mut answer = watch(
                child,
                copying,
                &flag,
                &exiting,
                &left,
                |s| *status.lock().unwrap() = s,
                Duration::from_secs(300),
            )?;
            use crate::snapshots::Store;
            match &mut answer {
                Answer::Inventory(i) | Answer::Changed(i) => {
                    i.snapshot_bytes = Store::size(&request.project)
                }
                Answer::Done(done) if snapshots => {
                    *status.lock().unwrap() = "Copying snapshots…".into();
                    let dest = request.destination.as_deref().ok_or(FAILED)?;
                    if !done.project.starts_with(dest)
                        || done
                            .project
                            .components()
                            .any(|c| c == std::path::Component::ParentDir)
                        || Store::copy_to(&request.project, &done.project).is_err()
                    {
                        done.inventory.warnings.push(
                            "The project was copied, but not all snapshots could be copied.".into(),
                        );
                    }
                }
                _ => {}
            }
            Ok(answer)
        });
        Self {
            stop,
            closing,
            doing,
            thread: Some(thread),
            copying,
            unfinished,
        }
    }

    pub fn shutdown(&self) {
        self.closing.store(true, Ordering::Relaxed);
        self.cancel();
    }
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub fn is_done(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub fn left_files(&self) -> bool {
        self.unfinished.load(Ordering::Relaxed)
    }
    pub fn doing(&self) -> String {
        if self.stop.load(Ordering::Relaxed) {
            "Stopping…".into()
        } else {
            self.doing.lock().unwrap().clone()
        }
    }
    pub fn finished(&mut self) -> Option<Result<Answer, String>> {
        if !self.is_done() {
            return None;
        }
        Some(
            self.thread
                .take()?
                .join()
                .unwrap_or_else(|_| Err(FAILED.into())),
        )
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        self.shutdown();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn watch(
    mut child: Child,
    copying: bool,
    stop: &AtomicBool,
    closing: &AtomicBool,
    unfinished: &AtomicBool,
    doing: impl Fn(String),
    limit: Duration,
) -> Result<Answer, String> {
    let stdout = child.stdout.take().unwrap();
    let (send, lines) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let parsed = line
                .ok()
                .and_then(|s| serde_json::from_str::<Line>(&s).ok());
            if send.send(parsed).is_err() {
                break;
            }
        }
    });
    let mut last = Instant::now();
    let mut stopping = None;
    let mut staging = None;
    let mut answer = None;
    let mut timeout = false;
    let mut closed = false;
    loop {
        if stopping.is_none() && (stop.load(Ordering::Relaxed) || last.elapsed() > limit) {
            timeout = !stop.load(Ordering::Relaxed);
            if let Some(mut input) = child.stdin.take() {
                let _ = input.write_all(b"stop\n");
            }
            stopping = Some(Instant::now());
        }
        // Manual Stop allows large staging trees to be removed. Shutdown stays bounded.
        let grace = if copying && !closing.load(Ordering::Relaxed) {
            15
        } else {
            3
        };
        if stopping.is_some_and(|t| t.elapsed() > Duration::from_secs(grace)) {
            crate::native::stop(&mut child);
            break;
        }
        if closed {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if status.success()
                        && let Some(Ok(value)) = answer
                    {
                        return Ok(value);
                    }
                    break;
                }
                Ok(None) => thread::sleep(Duration::from_millis(25)),
                Err(_) => {
                    crate::native::stop(&mut child);
                    break;
                }
            }
            continue;
        }
        match lines.recv_timeout(Duration::from_millis(40)) {
            Ok(Some(line)) => {
                last = Instant::now();
                match line {
                    Line::Alive(true) => (),
                    Line::Doing(s) => doing(s),
                    Line::Staging(p) => staging = Some(p),
                    Line::Error(s) => answer = Some(Err(s)),
                    Line::Answer(a)
                        if matches!(a, Answer::Done(_) | Answer::Changed(_)) == copying =>
                    {
                        answer = Some(Ok(a))
                    }
                    _ => answer = Some(Err(FAILED.into())),
                }
            }
            Ok(None) | Err(mpsc::RecvTimeoutError::Timeout) => (),
            Err(mpsc::RecvTimeoutError::Disconnected) => closed = true,
        }
    }
    let mut reason = match answer {
        Some(Err(e)) if !timeout => e,
        _ if timeout => {
            "Python didn't answer. Check that the files are available and try again.".into()
        }
        _ => FAILED.into(),
    };
    if let Some(path) = staging
        && !matches!(path.try_exists(), Ok(false))
    {
        unfinished.store(true, Ordering::Relaxed);
        reason.push_str(&format!(
            " Check for an unfinished copy at {}.",
            path.display()
        ));
    }
    Err(reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn refuses_silence_rubbish_and_an_unconfirmed_copy() {
        for mode in ["silent", "junk", "crash", "wrong"] {
            let start = Instant::now();
            let error = run_fake(mode, false).unwrap_err();
            assert!(!error.contains("Traceback"));
            assert!(start.elapsed() < Duration::from_secs(9));
        }
    }

    #[test]
    fn stop_reaches_the_worker_before_it_is_ended() {
        assert_eq!(run_fake("listen", true).unwrap_err(), "Stopped by request");
    }

    #[test]
    fn only_a_matching_report_and_a_clean_exit_count() {
        assert!(matches!(run_fake("good", false), Ok(Answer::Inventory(_))));
        for mode in ["after", "wrong-kind"] {
            assert!(run_fake(mode, false).is_err(), "{mode}");
        }
    }

    #[test]
    fn an_interrupted_copy_names_the_folder_left_behind() {
        let reason = run_fake("left", false).unwrap_err();
        assert!(reason.contains("unfinished copy"), "{reason}");
        assert!(reason.contains("src"), "{reason}");
    }

    #[cfg(windows)]
    #[test]
    fn killing_a_launcher_ends_its_child_too() {
        let marker = std::env::temp_dir().join(format!("rev60-orphan-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "copy::tests::stand_in", "--nocapture"])
            .env("COPY_TEST", "launcher")
            .env("COPY_MARKER", &marker)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // The child of the launcher lives as long as its file grows.
        let size = || std::fs::metadata(&marker).map_or(0, |m| m.len());
        let start = Instant::now();
        while size() == 0 {
            assert!(start.elapsed() < Duration::from_secs(60), "it never began");
            std::thread::sleep(Duration::from_millis(50));
        }
        let err = watch(
            child,
            true,
            &AtomicBool::new(true),
            &AtomicBool::new(true),
            &AtomicBool::new(false),
            |_| {},
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(!err.is_empty());
        let ended = (0..10).any(|_| {
            let before = size();
            std::thread::sleep(Duration::from_secs(1));
            size() == before
        });
        assert!(ended, "the child of the launcher outlived it");
        std::fs::remove_file(&marker).unwrap();
    }

    #[test]
    fn a_split_message_is_read_to_its_end() {
        assert_eq!(run_fake("split", false).unwrap_err(), "two parts");
    }

    fn run_fake(mode: &str, stop: bool) -> Result<Answer, String> {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "copy::tests::stand_in", "--nocapture"])
            .env("COPY_TEST", mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        watch(
            child,
            false,
            &AtomicBool::new(stop),
            &AtomicBool::new(false),
            &AtomicBool::new(false),
            |_| {},
            Duration::from_secs(1),
        )
    }

    #[test]
    fn stand_in() {
        match std::env::var("COPY_TEST").as_deref() {
            Ok("good" | "after" | "wrong-kind") => {
                let info = serde_json::json!({"fingerprint":"seen","answer":"Every plan can be run","blocked":{},
                    "files":1,"outside":0,"sizes":{"none":1,"full":2},"warnings":[],"missing":[]});
                let mode = std::env::var("COPY_TEST").unwrap();
                let line = if mode == "wrong-kind" {
                    serde_json::json!({"done":{"project":"M.prj","inventory":info,"changed":[]}})
                } else {
                    serde_json::json!({"inventory":info})
                };
                println!("\n{line}");
                if mode == "after" {
                    std::process::exit(1);
                }
            }
            Ok("split") => {
                print!("\nnoise\n{{\"error\":\"two ");
                std::io::stdout().flush().unwrap();
                thread::sleep(Duration::from_millis(50));
                println!("parts\"}}");
            }
            Ok("left") => {
                println!("\n{{\"staging\":\"src\"}}");
                std::process::exit(1);
            }
            Ok("silent") => std::thread::sleep(Duration::from_secs(12)),
            Ok("junk") => println!("\nTraceback"),
            Ok("crash") => std::process::exit(2),
            Ok("wrong") => println!("\n{{\"doing\":\"Done\"}}"),
            Ok("listen") => {
                let mut line = String::new();
                std::io::stdin().read_line(&mut line).unwrap();
                assert_eq!(line.trim(), "stop");
                println!("\n{{\"error\":\"Stopped by request\"}}");
            }
            Ok("launcher") => {
                let marker = std::env::var("COPY_MARKER").unwrap();
                #[expect(
                    clippy::zombie_processes,
                    reason = "the launcher must outlive its child"
                )]
                let _grandchild = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "copy::tests::stand_in", "--nocapture"])
                    .env("COPY_TEST", "grandchild")
                    .env("COPY_MARKER", marker)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap();
                std::thread::sleep(Duration::from_secs(90));
            }
            Ok("grandchild") => {
                let marker = std::env::var("COPY_MARKER").unwrap();
                let mut file = std::fs::File::create(marker).unwrap();
                for _ in 0..900 {
                    file.write_all(b".").unwrap();
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            _ => return,
        }
        std::process::exit(0);
    }
}

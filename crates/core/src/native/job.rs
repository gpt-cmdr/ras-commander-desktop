//! One order to HEC-RAS as it is noted in the user's own settings before anything starts. After the
//! window that gave it was ended by force, the next one that opens the project finds it there: a script
//! that still works is looked after again, and what one left behind is brought to its end.
//!
//! The script reports through files in the folder of the note, so it needs no window: it writes what it
//! says into `said`, and `04.taken` tells it that the results of plan 04 are out of its way.

use super::extras::Extras;
use super::runs::{NativeRun, now_ms, record};
use super::{
    HecRas, Order, SCRIPT, STOPPED, Said, Task, copy_project, declined, keep, made_dir, new_name,
    plan_number, quiet, with_messages,
};
use crate::attempt::{self, Control, EndState, Identity, inside, lock};
use crate::engine::Status;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

const MARK: &str = "RAS-GUI ";
const NOTE: &str = "job.json";
const NOT_BEGUN: &str = "HEC-RAS did not begin with this plan. Start it again if you need it";
const STILL: &str = "HEC-RAS is still working on this plan. This window will look after it as soon as \
                     its own work with HEC-RAS is done.";
/// For a program that was just stopped and holds a file for a moment.
pub(super) const PATIENT: u32 = 20;

#[derive(Serialize, Deserialize)]
pub struct Job {
    computer: String,
    /// Its real place.
    project: PathBuf,
    task: Task,
    /// The version.
    hec_ras: String,
    /// The plans that have not ended yet. HEC-RAS works on the first.
    left: Vec<Attempt>,
    /// Records that could not be saved, and why.
    unsaved: Vec<(PathBuf, NativeRun, String)>,
    /// What was made beside the project and has to go.
    copies: Vec<PathBuf>,
    /// What was started last.
    process: Option<Process>,
    extras: Extras,
    /// The folder of this note, named by the number of the job.
    #[serde(skip)]
    place: PathBuf,
    /// Held by the window that looks after the job.
    #[serde(skip)]
    owner: Option<Arc<File>>,
    /// Whether another window began it.
    #[serde(skip)]
    taken_over: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Attempt {
    plan: PathBuf,
    /// Where its record is, and later its results.
    folder: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Process {
    /// A path that only this one has in its command line: the script, or where the Rust pre-compute
    /// program writes.
    path: PathBuf,
    identity: Option<Identity>,
    /// The plan of the Rust pre-compute program, such as `p04`.
    rust: Option<String>,
}

impl Job {
    /// Notes the job and makes the record of each plan.
    pub(super) fn begin(order: &Order, number: &str) -> Result<Self, String> {
        let place = attempt::note_path(number, &order.notes).ok_or(attempt::NO_NOTES)?;
        // The script works in another folder.
        let place = std::path::absolute(place).map_err(attempt::not_noted)?;
        fs::create_dir_all(&order.notes).map_err(attempt::not_noted)?;
        let mut job = Self {
            computer: attempt::host().ok_or(attempt::NO_HOST)?,
            project: order
                .project
                .canonicalize()
                .map_err(|e| format!("{} could not be read: {e}", order.project.display()))?,
            task: order.task,
            hec_ras: match &order.hec_ras {
                Ok(h) => h.release.name.clone(),
                Err(_) => String::new(),
            },
            left: Vec::new(),
            unsaved: Vec::new(),
            copies: Vec::new(),
            process: None,
            extras: Extras::default(),
            owner: Some(lock(&place).map_err(|_| attempt::NO_LOCK)?),
            place,
            taken_over: false,
        };
        match job.note(order) {
            Ok(()) => Ok(job),
            Err(e) => {
                job.close(1);
                Err(e)
            }
        }
    }

    fn note(&mut self, order: &Order) -> Result<(), String> {
        let failed = |p: &Path, e| format!("could not create {}: {e}", p.display());
        for dir in [&order.runs_dir, &made_dir(&order.runs_dir)] {
            fs::create_dir_all(dir).map_err(|e| failed(dir, e))?;
            inside(dir).map_err(|e| e.to_string())?;
        }
        let attempts = order.plans.iter().map(|plan| Attempt {
            plan: plan.clone(),
            folder: new_name(&order.runs_dir, plan),
        });
        self.left = attempts.collect();
        fs::create_dir(&self.place).map_err(attempt::not_noted)?;
        self.save()?;
        self.pause("noted");
        for a in &self.left {
            fs::create_dir(&a.folder).map_err(|e| failed(&a.folder, e))?;
            self.write(a, |_| ()).1?;
        }
        self.pause("recorded");
        Ok(())
    }

    /// Where the tests end the window by force.
    fn pause(&self, _at: &str) {
        #[cfg(all(test, windows))]
        super::crash_tests::pause(_at, &self.project);
    }

    /// The number of the job. That of an attempt is this one with the plan behind it.
    pub(super) fn number(&self) -> &str {
        let name = self.place.file_name().unwrap_or_default();
        name.to_str().unwrap_or_default()
    }

    pub(super) fn task(&self) -> Task {
        self.task
    }

    pub(super) fn left(&self) -> Vec<String> {
        self.left.iter().map(|a| plan_number(&a.plan)).collect()
    }

    /// When HEC-RAS began with the plan it is at.
    pub(super) fn started_ms(&self) -> u64 {
        let run = self.left.first().and_then(|a| record(&a.folder));
        run.map_or_else(now_ms, |r| r.started_ms)
    }

    fn at(&self, plan: &str) -> Option<usize> {
        self.left.iter().position(|a| plan_number(&a.plan) == plan)
    }

    fn save(&self) -> Result<(), String> {
        attempt::replace(&self.place.join(NOTE), self).map_err(attempt::not_noted)
    }

    /// Changes the record of an attempt, and says whether that was saved.
    fn write(
        &self,
        a: &Attempt,
        how: impl FnOnce(&mut NativeRun),
    ) -> (NativeRun, Result<(), String>) {
        let mut run = record(&a.folder).unwrap_or_else(|| {
            let attempt = format!("{}-{}", self.number(), plan_number(&a.plan));
            NativeRun::starting(&a.plan, &self.hec_ras, self.task, &attempt, &self.computer)
        });
        how(&mut run);
        let saved = attempt::save(&a.folder, &run);
        (run, saved)
    }

    /// Writes down how a plan ended, and when.
    fn end(&mut self, at: usize, status: Status, why: Option<&str>, ms: Option<u64>) {
        let a = self.left.remove(at);
        let (run, saved) = self.write(&a, |r| r.end(status, why, ms));
        self.pause("written");
        if let Err(e) = saved
            && a.folder.is_dir()
        {
            self.unsaved.push((a.folder, run, e));
        }
        // If this fails, the end is found again in what the script said.
        let _ = self.save();
        self.pause("settled");
    }

    /// Carries out what was noted.
    pub(super) fn work(
        &mut self,
        order: &Order,
        control: &Control,
        say: &dyn Fn(Said),
    ) -> Result<(), String> {
        let folder = order.project.parent().ok_or("the project has no folder")?;
        let beside = folder
            .parent()
            .ok_or("the project's folder has no parent")?;
        let stem = order.project.file_stem().unwrap_or_default();
        let stem = stem.to_string_lossy();
        if order.task == Task::Prepare
            && let Some(exe) = &order.precompute
        {
            for plan in &order.plans {
                say(Said::Doing("Trying the Rust pre-compute program".into()));
                let n = plan_number(plan);
                // It does not write into the project's folder.
                let out =
                    self.new_copy(beside, &format!(".pre-compute-of-{stem}"), &format!("-{n}"))?;
                let out = out.join("files");
                let mut c = quiet(exe);
                c.arg("build").arg(plan).arg("--out").arg(&out);
                let why = match self.launch(c, &out, Some(&n)) {
                    Err(e) => Some(format!("it did not start: {e}")),
                    Ok(child) => {
                        let end = self.follow(Some(child), control, say);
                        let end = end.unwrap_or(EndState::Gone);
                        if matches!(end, EndState::Exited(_, true)) {
                            return self.over(end, false);
                        }
                        self.precomputed(&n, &end)
                    }
                };
                self.process = None;
                self.copies.retain(|c| !cleared(c, PATIENT));
                match (why, &order.hec_ras) {
                    (None, _) => say(Said::Ended(n, None)),
                    // HEC-RAS does it below.
                    (Some(_), Ok(_)) => {}
                    (Some(why), Err(missing)) => {
                        let why = needs_hec_ras(missing, &why);
                        if let Some(at) = self.at(&n) {
                            self.end(at, Status::Failed, Some(&why), Some(now_ms()));
                        }
                        say(Said::Ended(n, Some(why)));
                    }
                }
            }
        }
        if self.left.is_empty() {
            return Ok(());
        }
        let HecRas { release, python } = order.hec_ras.as_ref().map_err(Clone::clone)?;
        let copy = self.new_copy(beside, &format!(".hec-ras-copy-of-{stem}"), "")?;
        let stopped = || control.stop.load(Ordering::Relaxed);
        let written = copy_project(order, folder, &copy, &stopped, say)?;
        self.extras = Extras::new(&copy, written);
        self.pause("copied");

        let run_py = self.place.join("run.py");
        fs::write(&run_py, SCRIPT).map_err(|e| format!("{}: {e}", run_py.display()))?;
        let mut command = quiet(python);
        // In its own folder, so no file of the project can stand in for a Python module.
        command.current_dir(&self.place).arg(&run_py);
        let project = copy.join(order.project.file_name().unwrap_or_default());
        command.arg(std::path::absolute(&project).unwrap_or(project));
        command.arg(&release.exe);
        command.arg(match order.task {
            Task::Prepare => "prepare",
            Task::Compute => "compute",
        });
        command.args(self.left().iter().map(|p| p[1..].to_owned()));
        command.env("PYTHONUTF8", "1");
        let child = self
            .launch(command, &run_py, None)
            .map_err(|e| format!("could not start {}: {e}", python.display()))?;
        let end = self.follow(Some(child), control, say);
        self.over(end.unwrap_or(EndState::Gone), false)
    }

    /// Looks after what another window started, until it ends.
    pub(super) fn go_on(mut self, control: &Control, say: &dyn Fn(Said)) -> Result<(), String> {
        let Some(end) = self.follow(None, control, say) else {
            return Err(attempt::LOST.into());
        };
        let result = self.over(end, false);
        // Whoever stops it knows that the plans after this one don't come.
        self.taken_over &= !result.as_ref().is_err_and(|e| e == STOPPED);
        self.close(PATIENT);
        result
    }

    /// Makes a folder beside the project. It is noted first, so that it can't be left behind.
    fn new_copy(&mut self, beside: &Path, name: &str, end: &str) -> Result<PathBuf, String> {
        let name = format!("{name}-{}-{}{end}", std::process::id(), &self.number()[..8]);
        let dir = beside.join(name);
        self.copies.push(dir.clone());
        self.save()?;
        fs::create_dir(&dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        Ok(dir)
    }

    /// Starts a program. It writes into files, so that it can go on without this window.
    fn launch(&mut self, mut c: Command, path: &Path, rust: Option<&str>) -> Result<Child, String> {
        let file = |name| File::create(self.place.join(name)).map_err(attempt::not_noted);
        c.stdout(file("said")?).stderr(file("log")?);
        self.process = Some(Process {
            path: path.to_owned(),
            identity: None,
            rust: rust.map(Into::into),
        });
        self.save()?;
        self.pause("launching");
        let child = c.spawn().map_err(|e| {
            self.process = None;
            e.to_string()
        })?;
        self.pause("spawned");
        if let Some(p) = &mut self.process {
            p.identity = attempt::identify(child.id());
        }
        self.identified();
        self.pause("identified");
        Ok(child)
    }

    /// Notes which process it is, also in the records. Until then another window finds it by its command
    /// line.
    fn identified(&self) {
        let Some(Process {
            identity: Some(id),
            rust,
            ..
        }) = &self.process
        else {
            return;
        };
        let _ = self.save();
        let of = |a: &&Attempt| rust.as_ref().is_none_or(|n| plan_number(&a.plan) == *n);
        for a in self.left.iter().filter(of) {
            let _ = self.write(a, |r| r.process(id));
        }
    }

    /// Hears what the program says until it ends, stopped or by itself. `child` when this window started
    /// it. Nothing when it can neither be stopped nor watched.
    fn follow(
        &mut self,
        child: Option<Child>,
        control: &Control,
        say: &dyn Fn(Said),
    ) -> Option<EndState> {
        let found = self.process.as_ref().and_then(|p| p.identity.clone());
        let mut said = Words::new(&self.place);
        std::thread::scope(|scope| {
            let mut end: Box<dyn FnMut() -> Option<Result<EndState, ()>>> = match (child, found) {
                (Some(mut child), _) => Box::new(move || {
                    if control.stop.load(Ordering::Relaxed) {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Some(Ok(EndState::Exited(1, true)));
                    }
                    let status = child.try_wait().transpose()?;
                    let code = status.ok().and_then(|s| s.code());
                    Some(Ok(EndState::Exited(code.unwrap_or(-1), false)))
                }),
                (None, Some(id)) => {
                    let watch = scope.spawn(move || attempt::watch(&id, Some(control)));
                    let mut watch = Some(watch);
                    Box::new(move || {
                        let watch = watch.take_if(|w| w.is_finished())?;
                        Some(watch.join().unwrap_or(Err(())))
                    })
                }
                (None, None) => return None,
            };
            loop {
                // Asked first, so that nothing said before the end is missed.
                let end = end();
                for line in said.lines() {
                    self.hear(&line, &mut said.now, say);
                }
                match end {
                    Some(end) => return end.ok(),
                    None => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        })
    }

    /// Takes in a line of the script. What was taken in by an earlier window is passed over.
    fn hear(&mut self, line: &str, now: &mut String, say: &dyn Fn(Said)) {
        let said = line.strip_prefix(MARK);
        let Some(said) = said.and_then(|l| serde_json::from_str::<Value>(l).ok()) else {
            return;
        };
        let ms = said["at"].as_u64().unwrap_or_else(now_ms);
        if let Some(n) = said["started"].as_str()
            && let Some(at) = self.at(&format!("p{n}"))
        {
            let doing = match self.task {
                Task::Prepare => "preparing",
                Task::Compute => "computing",
            };
            *now = format!("HEC-RAS {} is {doing} p{n}", self.hec_ras);
            say(Said::Doing(now.clone()));
            let _ = self.write(&self.left[at], |r| r.running(ms));
            self.pause("working");
        }
        if let Some(since) = said["quiet"].as_str() {
            say(Said::Stuck(
                format!("{now}, but nothing has moved since {since}"),
                "It may be waiting for something that nobody sees. If you stop it, your project \
                 stays as it is.",
            ));
        }
        if let Some(what) = said["asks"].as_str() {
            say(Said::Stuck(
                format!("{now}, but it shows a message that this program can't answer: {what}"),
                "Answer it in its window, or stop it. Your project stays as it is.",
            ));
        }
        if said["moving"] == true {
            say(Said::Doing(now.clone()));
        }
        if let Some(n) = said["ended"].as_str() {
            self.pause("ended");
            if let Some(at) = self.at(&format!("p{n}")) {
                self.take(at, &said, ms, say);
            }
            // The script waits for this with the next plan, which can write into the same files.
            let _ = File::create(self.place.join(format!("{n}.taken")));
            self.pause("taken");
        }
    }

    /// Keeps what HEC-RAS made for a plan.
    fn take(&mut self, at: usize, said: &Value, ms: u64, say: &dyn Fn(Said)) {
        let Attempt { plan, folder } = self.left[at].clone();
        let messages = said["messages"].as_array().into_iter().flatten();
        let messages = messages.filter_map(Value::as_str).map(str::to_owned);
        self.extras.messages = messages.collect();
        let shown = self.extras.messages.iter();
        let shown: String = shown.map(|m| format!("\nIt showed: {m}")).collect();
        let copy = self.extras.copy.clone();
        let kept = match said["error"].as_str() {
            Some(e) => Err(with_messages(&format!("{e}{shown}"), &copy, &plan)),
            None => {
                let extras = Some((&mut self.extras, self.left.len() == 1));
                keep(&copy, &plan, &folder, self.task, extras).map_err(|e| e + &shown)
            }
        };
        match &kept {
            Ok(_) => self.end(at, Status::Written, None, Some(ms)),
            Err(why) => {
                self.extras.skip();
                self.end(at, Status::Failed, Some(why), Some(ms));
            }
        }
        say(Said::Ended(plan_number(&plan), kept.unwrap_or_else(Some)));
    }

    /// Why the Rust pre-compute program doesn't take the plan, if it said so.
    fn declined(&self) -> Option<String> {
        let report = fs::read(self.place.join("said")).unwrap_or_default();
        declined(&String::from_utf8_lossy(&report))
    }

    /// Keeps what the Rust pre-compute program made for a plan, or says why there is nothing.
    fn precomputed(&mut self, plan: &str, end: &EndState) -> Option<String> {
        let (at, out) = (self.at(plan)?, &self.process.as_ref()?.path);
        if let EndState::Exited(code, _) = end
            && *code != 0
        {
            let log = fs::read(self.place.join("log")).unwrap_or_default();
            let log = String::from_utf8_lossy(&log);
            let why = self.declined().or(log.lines().next().map(str::to_owned));
            return Some(why.unwrap_or_else(|| format!("exit code {code}")));
        }
        let a = &self.left[at];
        if let Err(why) = keep(out, &a.plan, &a.folder, Task::Prepare, None) {
            return Some(why);
        }
        self.end(at, Status::Written, None, Some(now_ms()));
        None
    }

    /// Settles the plan it was at, once nothing goes on any more. `settled` when only a person says so.
    fn over(&mut self, end: EndState, settled: bool) -> Result<(), String> {
        let rust = self.process.as_ref().and_then(|p| p.rust.clone());
        let mut why = None;
        let at = match &rust {
            Some(n) => {
                let Some(at) = self.at(n) else { return Ok(()) };
                why = self.precomputed(n, &end);
                if why.is_none() {
                    return Ok(());
                }
                at
            }
            // What was never started is left to `close`.
            None if self.left.is_empty() || self.process.is_none() => return Ok(()),
            None => 0,
        };
        let log = fs::read(self.place.join("log")).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        // RAS Commander logs there too.
        let error = |l: &&str| !l.trim().is_empty() && !l.contains(" - INFO - ");
        let last = log.lines().rev().find(error).filter(|_| rust.is_none());
        let (status, why) = match (end, why) {
            (EndState::Exited(_, true), _) => (Status::Cancelled, STOPPED.to_owned()),
            (EndState::Exited(..), Some(why)) => (Status::Failed, needs_hec_ras(NOT_BEGUN, &why)),
            (_, Some(_)) if let Some(why) = self.declined() => {
                (Status::Failed, needs_hec_ras(NOT_BEGUN, &why))
            }
            (EndState::Exited(code, _), None) => {
                let what = last.map_or(format!("exit code {code}"), str::to_owned);
                (Status::Failed, format!("RAS Commander stopped: {what}"))
            }
            _ if settled => (Status::Unknown, attempt::SETTLED.into()),
            _ => {
                let last = last.map(|l| format!("\nThe last message of RAS Commander: {l}"));
                (
                    Status::Unknown,
                    attempt::UNKNOWN.to_owned() + &last.unwrap_or_default(),
                )
            }
        };
        let ms = (status != Status::Unknown).then(now_ms);
        self.end(at, status, Some(&why), ms);
        match status {
            Status::Unknown => Ok(()),
            _ => Err(why),
        }
    }

    /// Clears up when nothing goes on any more. What can't be done now is done when the project is
    /// opened again.
    pub(super) fn close(mut self, tries: u32) {
        while let Some(a) = self.left.first() {
            // Nobody was told about these, unlike in the window that gave the order.
            if self.taken_over {
                self.end(0, Status::Failed, Some(&format!("{NOT_BEGUN}.")), None);
                continue;
            }
            if inside(&a.folder).is_ok() {
                let _ = fs::remove_dir_all(&a.folder);
            }
            self.left.remove(0);
        }
        self.unsaved
            .retain(|(folder, run, _)| attempt::save(folder, run).is_err());
        let _ = self.save();
        self.pause("clearing");
        self.copies.retain(|c| !cleared(c, tries));
        self.pause("cleared");
        if self.unsaved.is_empty() && self.copies.is_empty() {
            self.forget(tries);
        } else {
            let _ = self.save();
        }
    }

    fn forget(&mut self, tries: u32) {
        if cleared(&self.place, tries) {
            self.owner = None;
            let _ = fs::remove_file(self.place.with_extension("lock"));
        }
    }

    fn read(place: &Path) -> Option<Self> {
        let mut job: Self = serde_json::from_slice(&fs::read(place.join(NOTE)).ok()?).ok()?;
        job.place = place.to_owned();
        job.taken_over = true;
        Some(job)
    }

    /// The job noted at this place when `ours` says so, held by this window.
    fn hold(place: &Path, ours: impl Fn(&Self) -> bool) -> Option<Self> {
        Self::read(place).filter(&ours)?;
        let owner = lock(place).ok()?;
        // The window that held it before may have changed it since.
        let mut job = Self::read(place).filter(ours)?;
        job.owner = Some(owner);
        Some(job)
    }

    /// Whether what was started still goes on, or nothing when Windows doesn't say.
    fn goes_on(&mut self) -> Option<bool> {
        let short = self.number()[..8].to_owned();
        let Some(process) = &mut self.process else {
            return Some(false);
        };
        if process.identity.is_none() {
            let list = attempt::scan(&short)?;
            let path = process.path.to_str()?.to_owned();
            process.identity = attempt::find(&list, &[path], None).ok()?;
        }
        match &process.identity {
            Some(id) => Some(matches!(attempt::watch(id, None), Ok(EndState::Live))),
            None => Some(false),
        }
    }

    /// Brings a job to its end that no longer goes on.
    fn conclude(mut self, settled: bool) {
        let mut said = Words::new(&self.place);
        for line in said.lines() {
            self.hear(&line, &mut said.now, &|_| ());
        }
        // The folder can't be removed while it is open.
        drop(said);
        let _ = self.over(EndState::Gone, settled);
        self.close(1);
    }
}

/// What the script says, line by line.
struct Words {
    file: Option<File>,
    rest: Vec<u8>,
    /// What HEC-RAS is doing, in words.
    now: String,
}

impl Words {
    fn new(place: &Path) -> Self {
        Self {
            file: File::open(place.join("said")).ok(),
            rest: Vec::new(),
            now: String::new(),
        }
    }

    /// The whole lines since the last time.
    fn lines(&mut self) -> Vec<String> {
        if let Some(file) = &mut self.file {
            let _ = file.read_to_end(&mut self.rest);
        }
        let whole = self.rest.iter().rposition(|b| *b == b'\n');
        let whole: Vec<u8> = self.rest.drain(..whole.map_or(0, |n| n + 1)).collect();
        let text = String::from_utf8_lossy(&whole);
        text.lines().map(str::to_owned).collect()
    }
}

fn needs_hec_ras(missing: &str, why: &str) -> String {
    format!(
        "The Rust pre-compute program cannot prepare this plan, so it needs HEC-RAS. {missing}.\n\
         The pre-compute program says: {why}"
    )
}

/// Removes a folder of a job. Windows doesn't rename one while a file in it is open, so nothing is taken
/// from a program that still works there.
fn cleared(dir: &Path, tries: u32) -> bool {
    let mut old = dir.as_os_str().to_owned();
    old.push("-old");
    let old = PathBuf::from(old);
    for n in 0..tries {
        if n > 0 {
            std::thread::sleep(Duration::from_millis(250));
        }
        // Without its drive nobody knows whether it is still there.
        if !dir.parent().is_some_and(Path::is_dir) {
            return false;
        }
        if dir.exists() && inside(dir).is_ok() {
            let _ = fs::rename(dir, &old);
        }
        if old.exists() {
            let _ = fs::remove_dir_all(&old);
        }
        if !dir.exists() && !old.exists() {
            return true;
        }
    }
    false
}

/// Looks after the jobs of a project whose window is gone. Those that are over are brought to their end,
/// before the project is read. One that still goes on is returned for [`super::Work::resume`].
pub fn recover(project: &Path, notes: &Path) -> Option<Job> {
    let project = project.canonicalize().ok()?;
    let host = attempt::host()?;
    let mut going = None;
    for place in fs::read_dir(notes).ok()?.flatten().map(|e| e.path()) {
        if !place.is_dir() {
            continue;
        }
        if !place.join(NOTE).exists() {
            // The window was ended while it made or removed this folder.
            if let Ok(owner) = lock(&place)
                && cleared(&place, 1)
            {
                drop(owner);
                let _ = fs::remove_file(place.with_extension("lock"));
            }
            continue;
        }
        let ours = |j: &Job| j.project == project && j.computer.eq_ignore_ascii_case(&host);
        let Some(mut job) = Job::hold(&place, ours) else {
            continue;
        };
        match job.goes_on() {
            Some(true) if going.is_none() => {
                job.identified();
                going = Some(job);
            }
            Some(false) => job.conclude(false),
            _ => {}
        }
    }
    going
}

/// Says of the runs without an end what the user's settings on this computer know about them.
pub fn look(runs: &mut [NativeRun], notes: &Path) {
    for run in runs.iter_mut().filter(|r| r.unresolved()) {
        look_at(run, notes);
    }
}

/// The folder of the note about a run's job.
fn place(run: &NativeRun, notes: &Path) -> Option<PathBuf> {
    attempt::note_path(run.attempt()?.get(..32)?, notes)
}

fn same_place(a: &Path, b: &Path) -> bool {
    a.canonicalize()
        .is_ok_and(|a| b.canonicalize().is_ok_and(|b| a == b))
}

fn look_at(run: &mut NativeRun, notes: &Path) {
    let host = attempt::host().unwrap_or_default();
    let here = |computer: &str| computer.eq_ignore_ascii_case(&host);
    let told = |run: &mut NativeRun, why: &str| run.error = Some(why.into());
    run.other_window = false;
    if let Some(computer) = run.computer().filter(|c| !here(c)) {
        let why = attempt::elsewhere(computer);
        return told(run, &why);
    }
    told(run, attempt::UNCONFIRMED);
    let Some(place) = place(run, notes) else {
        return;
    };
    let Some(mut job) = Job::read(&place).filter(|j| here(&j.computer)) else {
        return;
    };
    let late = |(folder, ..): &&(PathBuf, NativeRun, String)| same_place(folder, &run.folder);
    if let Some((_, known, why)) = job.unsaved.iter().find(late) {
        let folder = std::mem::take(&mut run.folder);
        *run = known.clone();
        (run.folder, run.unsaved) = (folder, Some(why.clone()));
        return;
    }
    if !job.left.iter().any(|a| same_place(&a.folder, &run.folder)) {
        run.extra.insert("ended".into(), json!(true));
        return told(run, attempt::OTHER_COPY);
    }
    match lock(&place) {
        Err(fs::TryLockError::WouldBlock) => {
            run.other_window = true;
            told(run, attempt::OTHER_WINDOW);
        }
        Err(fs::TryLockError::Error(e)) => run.unsaved = Some(attempt::reason(e)),
        Ok(_held) if job.goes_on() == Some(true) => {
            run.other_window = true;
            told(run, STILL);
        }
        Ok(_) => {}
    }
}

impl NativeRun {
    /// Whether no window looks after the job of this run any more, so that opening the project again
    /// says more about it.
    pub fn free(&self, notes: &Path) -> bool {
        place(self, notes).is_some_and(|p| !p.exists() || lock(&p).is_ok())
    }

    /// Takes a person's word that it isn't running any more, unless this computer knows better.
    pub fn settle(self, notes: &Path) -> Self {
        // It may have ended since it was read.
        let mut run = self.again().unwrap_or(self);
        if !run.unresolved() {
            return run;
        }
        look_at(&mut run, notes);
        if !run.unresolved() || run.other_window {
            return run;
        }
        let ours = |j: &Job| {
            attempt::host().is_some_and(|h| j.computer.eq_ignore_ascii_case(&h))
                && j.left.iter().any(|a| same_place(&a.folder, &run.folder))
        };
        if let Some(job) = place(&run, notes).and_then(|p| Job::hold(&p, ours)) {
            job.conclude(true);
            if let Some(now) = run.again().filter(|r| !r.unresolved()) {
                return now;
            }
        }
        run.settled();
        if let Err(e) = attempt::save(&run.folder, &run) {
            run.unsaved = Some(attempt::this_session_only(&e));
        }
        run
    }
}

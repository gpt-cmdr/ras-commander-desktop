//! One order to HEC-RAS as it is noted in the user's own settings before anything starts. After the
//! window that gave it was ended by force, the next one that opens the project finds it there: a script
//! that still works is looked after again, and what one left behind is brought to its end.
//!
//! The script reports through files in the folder of the note, so it needs no window: it writes what it
//! says into `said`, and `04.taken` tells it that the results of plan 04 are out of its way.

use super::extras::{Extras, State, has_files, patient, state};
use super::geometry;
use super::runs::{NativeRun, now_ms, record, runs};
use super::{
    ANSWER_BOX, DEEP, DELETE, Doing, HecRas, NotKept, Order, SCRIPT, STOPPED, Said, Task,
    copy_project, declined, hdf_name, keep, made_dir, make_folder, new_name, of_another_release,
    outside, plan_number, quiet, with_messages,
};
use crate::attempt::{self, Control, EndState, Identity, inside, lock, way};
use crate::engine::Status;
use crate::progress::{self, Course, Stage};
use crate::validate::result_hash;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MARK: &str = "RAS-GUI ";
const NOTE: &str = "job.json";
const NOT_BEGUN: &str = "HEC-RAS did not begin with this plan. Start it again if you need it";
/// Behind the name of a folder that is being removed.
const REMOVING: &str = "-being-removed";
const STILL: &str = "HEC-RAS is still working on this plan. This window will look after it as soon as \
                     its own work with HEC-RAS is done.";
/// For a program that was just stopped and holds a file for a moment.
pub(super) const PATIENT: u32 = 20;

#[derive(Serialize, Deserialize)]
pub struct Job {
    computer: String,
    /// Its real place.
    project: PathBuf,
    pub task: Task,
    /// The version.
    hec_ras: String,
    /// [`Order::named`].
    named: Option<String>,
    /// The plans that have not ended yet. HEC-RAS works on the first.
    left: Vec<Attempt>,
    /// Why what HEC-RAS made for the first can't be kept yet. It stays in the copy until it can.
    waits: Option<String>,
    /// Records that could not be saved, and why.
    unsaved: Vec<(PathBuf, NativeRun, String)>,
    /// What was made beside the project and has to go.
    copies: Vec<PathBuf>,
    /// What was started last.
    process: Option<Process>,
    pub(super) extras: Extras,
    // Another window may have to finish checking what Rust read in place.
    #[serde(default, skip_serializing_if = "super::Texts::is_empty")]
    approved: super::Texts,
    /// The folder of this note, named by the number of the job.
    #[serde(skip)]
    place: PathBuf,
    /// Held by the window that looks after the job.
    #[serde(skip)]
    owner: Option<Arc<File>>,
    /// Whether another window began it.
    #[serde(skip)]
    taken_over: bool,
    /// Whether the script is done with a plan and has not begun with the next.
    #[serde(skip)]
    between: bool,
    /// Whether the script said that HEC-RAS finished a plan. It is heard from the beginning each time.
    #[serde(skip)]
    finished: bool,
    /// Why the script can't begin with the next.
    #[serde(skip)]
    stuck: Option<String>,
    /// What was being done when this window took it over.
    #[serde(skip)]
    last: Doing,
}

#[derive(Clone, Serialize, Deserialize)]
struct Attempt {
    plan: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    geometry: Option<geometry::Source>,
    /// Where its record is, and later its results.
    folder: PathBuf,
    /// The file with its results, as it was before it was moved there.
    #[serde(default)]
    made: Option<State>,
    /// The files of a geometry step as they are in the folder, from when all of them have arrived.
    #[serde(default)]
    arrived: Vec<(String, State)>,
}

impl Attempt {
    fn number(&self) -> String {
        plan_number(&self.plan)
    }

    /// Whether all files of a geometry step are in the folder as they arrived. Then nobody needs the copy.
    fn arrived(&self) -> bool {
        let there =
            |(name, was): &(String, State)| known(&self.folder.join(name)).as_ref() == Some(was);
        !self.arrived.is_empty() && self.arrived.iter().all(there)
    }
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
    pub(super) fn begin(
        order: &Order,
        number: &str,
        control: &Control,
        say: &dyn Fn(Said),
    ) -> Result<Self, String> {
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
            named: order.named.clone(),
            left: Vec::new(),
            waits: None,
            unsaved: Vec::new(),
            copies: Vec::new(),
            process: None,
            extras: Extras::default(),
            approved: super::Texts::default(),
            owner: Some(lock(&place).map_err(|_| attempt::NO_LOCK)?),
            place,
            taken_over: false,
            between: false,
            finished: false,
            stuck: None,
            last: Doing::default(),
        };
        match job.note(order, control, say) {
            Ok(()) => Ok(job),
            Err(e) => {
                job.close(1);
                Err(e)
            }
        }
    }

    fn note(&mut self, order: &Order, control: &Control, say: &dyn Fn(Said)) -> Result<(), String> {
        let failed = |p: &Path, e| format!("could not create {}: {e}", p.display());
        for dir in [&order.runs_dir, &made_dir(&order.runs_dir)] {
            fs::create_dir_all(dir).map_err(|e| failed(dir, e))?;
            inside(dir).map_err(|e| e.to_string())?;
        }
        let attempts = order.plans.iter().map(|plan| Attempt {
            plan: plan.clone(),
            geometry: None,
            folder: new_name(&order.runs_dir, plan),
            made: None,
            arrived: Vec::new(),
        });
        self.left = attempts.collect();
        fs::create_dir(&self.place).map_err(attempt::not_noted)?;
        self.save()?;
        self.pause("noted");
        let mut cache = Default::default();
        for n in 0..self.left.len() {
            let a = &self.left[n];
            if let Err(e) = fs::create_dir(&a.folder) {
                let why = failed(&a.folder, e);
                // Another window can have made it since. It isn't of this job.
                self.left.truncate(n);
                return Err(why);
            }
            let note = |r: &mut NativeRun| {
                if order.task != Task::Compute {
                    return;
                }
                if order.texts.for_plan(&a.plan) {
                    order.texts.note(&mut r.extra)
                } else if let Ok(mut model) = super::Texts::comparison(&order.project, &a.plan)
                    && model.check_once(
                        &control.stop,
                        &|n| {
                            say(Said::Doing(super::Doing::plain(format!(
                                "Checking terrain, {n} %"
                            ))))
                        },
                        &mut cache,
                    )
                {
                    model.note(&mut r.extra);
                }
            };
            if let Err(e) = self.write(a, note).1 {
                // Nor are the folders of the plans after it.
                self.left.truncate(n + 1);
                return Err(e);
            }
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

    pub fn version(&self) -> &str {
        &self.hec_ras
    }

    /// The plans that have not ended.
    pub fn left(&self) -> Vec<String> {
        self.left.iter().map(Attempt::number).collect()
    }

    /// When the plan was begun that is worked on, by its record.
    pub(super) fn started_ms(&self) -> u64 {
        let at = self.last.plan.as_ref().and_then(|p| self.at(p));
        let run = self.left.get(at.unwrap_or_default());
        let run = run.and_then(|a| record(&a.folder));
        run.map_or_else(now_ms, |r| r.started_ms)
    }

    /// When the first of their records was made, in milliseconds since 1970.
    pub fn since(&self) -> u64 {
        let records = self.left.iter().filter_map(|a| record(&a.folder));
        records.map(|r| r.started_ms).min().unwrap_or_else(now_ms)
    }

    /// Whether a folder is the one of a plan that has not ended.
    fn has(&self, folder: &Path) -> bool {
        let same = |a: &Attempt| same_run(&a.folder, folder);
        self.left.iter().any(same)
    }

    fn at(&self, plan: &str) -> Option<usize> {
        self.left.iter().position(|a| a.number() == plan)
    }

    fn save(&self) -> Result<(), String> {
        attempt::replace(&self.place.join(NOTE), self).map_err(attempt::not_noted)
    }

    /// What a program wrote into a file of this note.
    fn text(&self, name: &str) -> String {
        let bytes = fs::read(self.place.join(name)).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// Changes the record of an attempt, and says whether that was saved.
    fn write(
        &self,
        a: &Attempt,
        how: impl FnOnce(&mut NativeRun),
    ) -> (NativeRun, Result<(), String>) {
        let mut run = record(&a.folder).unwrap_or_else(|| {
            let attempt = format!("{}-{}", self.number(), a.number());
            NativeRun::starting(&a.plan, &self.hec_ras, self.task, &attempt, &self.computer)
        });
        if let Some(g) = &a.geometry {
            run.extra.insert("geometry".into(), json!(g));
        }
        how(&mut run);
        let saved = attempt::save(&a.folder, DEEP, &run);
        (run, saved)
    }

    /// Writes down how a plan ended, and when.
    fn end(&mut self, at: usize, status: Status, why: Option<&str>, ms: Option<u64>) {
        self.end_as(at, |r| match why {
            Some(attempt::SETTLED) => r.settled(),
            _ => r.end(status, why, ms),
        });
    }

    fn end_as(&mut self, at: usize, how: impl FnOnce(&mut NativeRun)) {
        let a = self.left.remove(at);
        let (run, saved) = self.write(&a, how);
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
        let copied = |job: &mut Self, order: &Order| {
            let copy = job.new_copy(beside, &format!(".hec-ras-copy-of-{stem}"), "")?;
            let stopped = || control.stop.load(Ordering::Relaxed);
            let (written, inputs) = copy_project(order, folder, &copy, &stopped, say)?;
            if order.task == Task::Geometry {
                for a in &mut job.left {
                    a.geometry = Some(geometry::Source::begin(&a.plan, &copy, &inputs)?);
                }
                for a in &job.left {
                    job.write(a, |_| ()).1?;
                }
            }
            // It has the texts that a person was asked about. What was copied after them can be newer.
            order.unchanged()?;
            job.extras = Extras::new(&copy, written);
            job.pause("copied");
            Ok::<_, String>(copy)
        };
        let rust = order.precompute.as_ref();
        let rust = rust.filter(|_| order.task == Task::Prepare);
        let mut fallback = Vec::new();
        if let Some(exe) = rust {
            for plan in &order.plans {
                let n = plan_number(plan);
                if !order.texts.is_empty() {
                    let bytes = fs::read(plan).map_err(|e| outside::unreadable(plan, &e))?;
                    if order.texts.another(&n, Some(&bytes)) {
                        return Err(super::CHANGED.into());
                    }
                    let named = outside::checked_names(order, plan, bytes)?;
                    self.approved = order.texts.for_preparation(&n, &named);
                }
                say(Said::Doing(by_rust(&n)));
                let made =
                    self.new_copy(beside, &format!(".pre-compute-of-{stem}"), &format!("-{n}"))?;
                let out = made.join("files");
                let mut c = quiet(exe);
                c.arg("build").arg(plan);
                c.arg("--out").arg(&out);
                if self.approved.changed() {
                    return Err(super::CHANGED.into());
                }
                let why = match self.launch(c, &out, Some(&n)) {
                    Err(e) => Some(format!("it did not start: {e}")),
                    Ok(child) => {
                        let end = self.follow(Some(child), control, say)?;
                        if matches!(end, EndState::Exited(_, true)) {
                            return self.over(end, false, say);
                        }
                        self.precomputed(&n, &end)
                    }
                };
                self.process = None;
                self.copies.retain(|c| *c != made || !cleared(c, PATIENT));
                if why.as_deref() == Some(super::CHANGED) {
                    return Err(super::CHANGED.into());
                }
                match (why, &order.hec_ras) {
                    (None, _) => say(Said::Ended(n, None)),
                    // HEC-RAS does it below.
                    (Some(_), Ok(_)) => fallback.push(self.approved.clone()),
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
        let run_py = self.place.join("run.py");
        fs::write(&run_py, SCRIPT).map_err(|e| format!("{}: {e}", run_py.display()))?;
        // In its own folder, so no file of the project can stand in for a Python module.
        let script = || {
            let mut c = quiet(python);
            c.current_dir(&self.place)
                .arg(&run_py)
                .env("PYTHONUTF8", "1");
            c
        };
        if order.task == Task::Geometry {
            let mut check = script();
            check.arg("check-geometry");
            let output = super::python_output(check, std::time::Duration::from_secs(30))
                .map_err(|_| "Could not check the version of RAS Commander in time")?;
            let answer = String::from_utf8_lossy(&output);
            match answer.lines().last() {
                Some(super::PYTHON_HAS) => (),
                Some(why) if why.starts_with("Geometry preprocessor needs ") => {
                    return Err(why.into());
                }
                _ => return Err("Could not check the version of RAS Commander".into()),
            }
        }
        let mut command = script();
        // Copy and check only the plans that Rust left for HEC-RAS.
        let mut remaining;
        let order = if rust.is_some() && self.left.len() < order.plans.len() {
            remaining = order.clone();
            remaining
                .plans
                .retain(|p| self.at(&plan_number(p)).is_some());
            remaining.texts = super::Texts::all(&fallback);
            &remaining
        } else {
            order
        };
        let copy = copied(self, order)?;
        command.arg(self.project.parent().unwrap_or(&self.project));
        let project = copy.join(order.project.file_name().unwrap_or_default());
        command.arg(std::path::absolute(&project).unwrap_or_else(|_| project.clone()));
        command.arg(&release.exe);
        let mut mesh = json!(order.mesh);
        for (plan, keep) in &order.mesh {
            if *keep {
                let path = project.with_extension(format!("p{plan}"));
                mesh[plan] = json!(super::geometry_number(&path).unwrap_or_default());
            }
        }
        command.env("RCD_MESH", mesh.to_string());
        command.arg(match order.task {
            Task::Geometry => "geometry",
            Task::Prepare => "prepare",
            Task::Compute => "compute",
        });
        command.args(self.left().iter().map(|p| p[1..].to_owned()));
        let child = self
            .launch(command, &run_py, None)
            .map_err(|e| format!("could not start {}: {e}", python.display()))?;
        let end = self.follow(Some(child), control, say)?;
        self.over(end, false, say)
    }

    /// Looks after what another window started, until it ends.
    pub(super) fn go_on(mut self, control: &Control, say: &dyn Fn(Said)) -> Result<(), String> {
        say(Said::Doing(self.last.clone()));
        let end = self.follow(None, control, say)?;
        let result = self.over(end, false, say);
        // Whoever stops it knows that the plans after this one don't come.
        self.taken_over &= result.is_ok();
        self.close(PATIENT);
        result
    }

    /// Makes a folder beside the project. It is noted first, so that it can't be left behind.
    fn new_copy(&mut self, beside: &Path, name: &str, end: &str) -> Result<PathBuf, String> {
        let name = format!("{name}-{}-{}{end}", std::process::id(), &self.number()[..8]);
        let dir = beside.join(name);
        self.copies.push(dir.clone());
        self.save()?;
        fs::create_dir(&dir).map_err(|e| {
            // Then it isn't of this job.
            self.copies.pop();
            format!("could not create {}: {e}", dir.display())
        })?;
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
        let of = |a: &&Attempt| rust.as_ref().is_none_or(|n| a.number() == *n);
        for a in self.left.iter().filter(of) {
            let _ = self.write(a, |r| r.process(id));
        }
    }

    /// Hears what the program says until it ends, stopped or by itself. `child` when this window started
    /// it. Lost when it can neither be stopped nor watched, or what it said can't be read.
    fn follow(
        &mut self,
        mut child: Option<Child>,
        control: &Control,
        say: &dyn Fn(Said),
    ) -> Result<EndState, &'static str> {
        let found = self.process.as_ref().and_then(|p| p.identity.clone());
        let mut said = Words::new(&self.place).map_err(|_| attempt::LOST)?;
        // Only the last of what was said before this window came is still so.
        let mut old = child.is_none();
        std::thread::scope(|scope| {
            let mut watch = match &child {
                Some(_) => None,
                None => {
                    let id = found.ok_or(attempt::LOST)?;
                    Some(scope.spawn(move || attempt::watch(&id, Some(control))))
                }
            };
            loop {
                // Asked first, so that nothing said before the end is missed.
                let end = match &mut child {
                    Some(child) if control.stop.load(Ordering::Relaxed) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        Some(Ok(EndState::Exited(1, true)))
                    }
                    Some(child) => child.try_wait().transpose().map(|status| {
                        let code = status.ok().and_then(|s| s.code());
                        Ok(EndState::Exited(code.unwrap_or(-1), false))
                    }),
                    None => watch
                        .take_if(|w| w.is_finished())
                        .map(|w| w.join().unwrap_or(Err(()))),
                };
                let last = RefCell::new(None);
                let only_last = |s: Said| match s {
                    Said::Ended(..) => {
                        last.take();
                        say(s);
                    }
                    _ => drop(last.replace(Some(s))),
                };
                let tell: &dyn Fn(Said) = if old { &only_last } else { say };
                let lines = said.lines();
                if end.is_some() && lines.is_err() {
                    return Err(attempt::LOST);
                }
                for line in lines.unwrap_or_default() {
                    self.hear(&line, &mut said.now, Some(&control.stop), tell);
                }
                old = false;
                last.take().into_iter().for_each(say);
                if let Some(end) = end {
                    return end.map_err(|()| attempt::LOST);
                }
                if self.waits.is_some() || self.stuck.is_some() {
                    control.stop.store(true, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        })
    }

    /// Takes in what a line of the script says of what is being done, if anything. Nothing for a plan
    /// whose end an earlier window took in.
    fn state(&self, said: &Value, now: &mut Doing) -> Option<Said> {
        let at = said["at"].as_u64().map_or_else(Instant::now, super::then);
        if let Some(n) = said["started"].as_str() {
            *now = Doing::default();
            let (plan, who) = (format!("p{n}"), format!("HEC-RAS {}", self.hec_ras));
            self.at(&plan)?;
            let doing = match self.task {
                Task::Geometry => "preprocessing the geometry of",
                // Nobody has seen yet what it does.
                Task::Prepare | Task::Compute => "working on",
            };
            *now = Doing {
                what: format!("{who} is {doing} {plan}"),
                began: Some(at),
                quiet_at: None,
                since: said["at"].as_u64(),
                course: Some(Course::watched(at, Stage::Running).into()),
                plan: Some(plan),
                who,
                stuck: None,
            };
            return Some(Said::Doing(now.clone()));
        }
        if let Some(n) = said["ended"].as_str()
            && said["messages"].is_null()
            && let Some(why) = said["error"].as_str()
        {
            let plan = format!("p{n}");
            self.at(&plan)?;
            let reason = why.lines().next().unwrap_or(why);
            *now = Doing::plain(format!("{plan}: {reason}"));
            now.plan = Some(plan);
            return Some(Said::Doing(now.clone()));
        }
        let course = now.course.as_mut()?;
        if let Some(n) = said["ended"].as_str() {
            now.stuck = None;
            match self.task {
                _ if said["error"].is_string() => {
                    now.plan = Some(format!("p{n}"));
                    now.what = format!("{} has ended with an error in p{n}", now.who);
                    now.course = None;
                }
                Task::Compute => course.see(Stage::Keeping, None, None, at),
                // These are no results.
                Task::Geometry | Task::Prepare => {
                    let made = match self.task {
                        Task::Geometry => "geometry tables",
                        _ => "files",
                    };
                    let plan = now.plan.as_deref().unwrap_or_default();
                    now.what = format!("Keeping the {made} that {} made for {plan}", now.who);
                    now.course = None;
                }
            }
        } else if let Ok(stage) = serde_json::from_value::<Stage>(said["stage"].clone()) {
            // It is ended once its solver starts, or comes to none, when it does not compute the plan.
            if self.task != Task::Compute && stage >= Stage::Computing {
                return None;
            }
            let moment = said["moment"].as_str().and_then(progress::moment);
            course.see(stage, said["share"].as_f64(), moment, at);
        } else if let Some(since) = said["quiet"].as_str() {
            now.quiet_at = said["quiet_at"].as_u64().map(super::then);
            now.stuck = Some((
                format!("nothing has moved since {since}"),
                "It may be waiting for something that nobody sees. If you stop it, your project \
                 stays as it is.",
            ));
        } else if let Some(what) = said["asks"].as_str() {
            let why = format!("it shows a message that this program can't answer: {what}");
            now.stuck = Some((why, ANSWER_BOX));
        } else if said["moving"] == true {
            now.stuck = None;
        } else {
            return None;
        }
        Some(Said::Doing(now.clone()))
    }

    /// What is being done by the last words of what was started. Its end is not taken in here.
    fn last_words(&self) -> Doing {
        if let Some(n) = self.process.as_ref().and_then(|p| p.rust.as_ref()) {
            return by_rust(n);
        }
        let Ok(mut said) = Words::new(&self.place) else {
            return Doing::plain("Starting");
        };
        for line in said.lines().unwrap_or_default() {
            parsed(&line).and_then(|line| self.state(&line, &mut said.now));
        }
        match said.now.plan {
            Some(_) => said.now,
            None => Doing::plain("Starting"),
        }
    }

    /// What a job that goes on without its window is doing, for the first look at it.
    pub fn doing(&self) -> &Doing {
        &self.last
    }

    /// Takes in a line of the script. What was taken in by an earlier window is passed over. `stop` when
    /// this window looks after the script.
    pub(super) fn hear(
        &mut self,
        line: &str,
        now: &mut Doing,
        stop: Option<&AtomicBool>,
        say: &dyn Fn(Said),
    ) {
        let Some(said) = parsed(line) else { return };
        let ms = said["at"].as_u64().unwrap_or_else(now_ms);
        self.state(&said, now).into_iter().for_each(say);
        if let Some(n) = said["started"].as_str()
            && let Some(at) = self.at(&format!("p{n}"))
        {
            self.between = false;
            let _ = self.write(&self.left[at], |r| r.running(ms));
            self.pause("working");
        }
        if let Some(n) = said["ended"].as_str() {
            self.finished |= !said["error"].is_string();
            self.pause("ended");
            self.between = true;
            if let Some(at) = self.at(&format!("p{n}")) {
                self.take(at, &said, ms, stop, say);
            }
            // The script waits for this with the next plan, which can write into the same files.
            if self.waits.is_none()
                && !stop.is_some_and(|stop| stop.load(Ordering::Relaxed))
                && let Err(e) = File::create(self.place.join(format!("{n}.taken")))
            {
                let why = attempt::reason(e);
                self.stuck = Some(format!(
                    "HEC-RAS did not begin with this plan, because this program could not write into \
                     your settings. {why}"
                ));
            }
            self.pause("taken");
        }
    }

    /// Notes what the file with the results of a plan is like, before it is moved. Once it is gone, this tells
    /// whether the one in its place is the one that was moved there.
    fn moved(&mut self, at: usize, made: &Path) -> bool {
        let a = &mut self.left[at];
        if let Some(made) = known(made) {
            a.made = Some(made);
            let _ = self.save();
            return false;
        }
        if a.made.is_none() && self.task == Task::Compute {
            // The note could not be saved then, but the record could, once they had been moved.
            return record(&a.folder).is_some_and(|r| r.status() == Status::Written);
        }
        a.made.is_some() && a.made == known(&a.folder.join(made.file_name().unwrap_or_default()))
    }

    /// Keeps what HEC-RAS made in a geometry step, and notes the files when all of them have arrived. Without
    /// that note nothing shows that they have.
    fn publish(&mut self, at: usize) -> Result<(), NotKept> {
        let a = &self.left[at];
        if a.arrived() {
            return Ok(());
        }
        let missing = || NotKept::Useless("The geometry record is missing.".into());
        let source = a.geometry.as_ref().ok_or_else(missing)?;
        self.left[at].arrived = source.publish(&a.plan, &a.folder, &self.extras)?;
        self.save().map_err(NotKept::NotYet)?;
        self.pause("arrived");
        Ok(())
    }

    /// Keeps what HEC-RAS made for a plan.
    fn take(
        &mut self,
        at: usize,
        said: &Value,
        ms: u64,
        stop: Option<&AtomicBool>,
        say: &dyn Fn(Said),
    ) {
        let Attempt { plan, folder, .. } = self.left[at].clone();
        // Only the script can confirm the lock, including when an attempt is recovered.
        let mesh = said["mesh_kept"].as_bool();
        let messages = said["messages"].as_array().into_iter().flatten();
        let messages = messages.filter_map(Value::as_str).map(str::to_owned);
        self.extras.messages = messages.collect();
        let shown = self.extras.messages.iter();
        let shown: String = shown.map(|m| format!("\nIt showed: {m}")).collect();
        let copy = self.extras.copy.clone();
        self.waits = None;
        let kept = match said["error"].as_str() {
            Some(e) if said["messages"].is_null() => Err(e.to_owned()),
            Some(e) => Err(with_messages(&format!("{e}{shown}"), &copy, &plan)),
            None => {
                let hdf = copy.join(hdf_name(&plan, self.task));
                let geometry = self.task == Task::Geometry;
                let kept = if geometry {
                    self.publish(at).map(|()| None)
                } else {
                    let moved = self.moved(at, &hdf);
                    // A run that says that a file is in the copy has to stay right.
                    let last = self.left.len() == 1;
                    let last = last && !self.runs().iter().any(|r| self.extras.named_by(r));
                    let extras = Some((&mut self.extras, last));
                    keep(&copy, &plan, &folder, self.task, moved, extras)
                };
                match kept {
                    Err(NotKept::NotYet(why)) => {
                        let what = match hdf.is_file() {
                            _ if geometry && copy.is_dir() => {
                                format!("kept yet. {why} They are in {}.", outside::shown(&copy))
                            }
                            _ if geometry => format!("kept yet. {why}"),
                            true => {
                                let (made, others) = self.places();
                                format!("kept yet. {why} {made}{others}")
                            }
                            // They are with the project already.
                            false => format!("checked yet. {why}"),
                        };
                        self.waits = Some(format!(
                            "HEC-RAS has finished this plan, but the files it made could not be {what} \
                             Press F5 to try again."
                        ));
                        return;
                    }
                    Err(NotKept::Useless(e)) => Err(e + &shown),
                    Ok(more) => Ok(more),
                }
            }
        };
        match &kept {
            Ok(_) => {
                // It reads all of the results, so not while a project is opened.
                let stop = stop.filter(|_| self.task == Task::Compute);
                let results = folder
                    .join(plan.file_name().unwrap_or_default())
                    .with_added_extension("hdf");
                let hash = stop.map(|stop| result_hash(&results, stop)).transpose();
                self.end_as(at, |r| {
                    r.mesh_kept = mesh;
                    r.end(Status::Written, None, Some(ms));
                    if r.task == Task::Prepare {
                        r.extra.insert(
                            "prepared_by".into(),
                            json!(format!("HEC-RAS {}", r.hec_ras)),
                        );
                    }
                    (r.result_hash_issue, r.result_sha256) = (hash.err(), hash.ok().flatten());
                });
            }
            Err(why) => {
                self.extras.skip();
                self.end_as(at, |r| {
                    r.mesh_kept = mesh;
                    r.end(Status::Failed, Some(why), Some(ms));
                });
            }
        }
        say(Said::Ended(plan_number(&plan), kept.unwrap_or_else(Some)));
    }

    /// The plan that the Rust pre-compute program reads: the one in the copy, when there is one by then.
    fn read_by_rust(&self, plan: &Path) -> PathBuf {
        let copy = Some(&self.extras.copy).filter(|c| !c.as_os_str().is_empty());
        let name = plan.file_name().unwrap_or_default();
        copy.map_or_else(|| plan.to_owned(), |copy| copy.join(name))
    }

    /// Why the Rust pre-compute program doesn't take the plan, if it said so.
    fn declined(&self) -> Option<String> {
        declined(&self.text("said"))
    }

    /// Keeps what the Rust pre-compute program made for a plan, or says why there is nothing.
    fn precomputed(&mut self, plan: &str, end: &EndState) -> Option<String> {
        let (at, out) = (self.at(plan)?, self.process.as_ref()?.path.clone());
        if self.approved.changed() {
            return Some(super::CHANGED.into());
        }
        if let EndState::Exited(code, _) = end
            && *code != 0
        {
            let why = self.declined();
            let why = why.or(self.text("log").lines().next().map(str::to_owned));
            return Some(why.unwrap_or_else(|| format!("exit code {code}")));
        }
        let read = self.read_by_rust(&self.left[at].plan);
        // The copy that `out` is in can have become a link as well.
        if let Err(e) = inside(out.parent()?) {
            return Some(e.to_string());
        }
        let wanted = self.named.as_ref();
        if let Some(why) = wanted.and_then(|w| of_another_release(&out, &read, w)) {
            return Some(why);
        }
        let moved = self.moved(at, &out.join(hdf_name(&read, Task::Prepare)));
        let to = &self.left[at].folder;
        if let Err(NotKept::Useless(why) | NotKept::NotYet(why)) =
            keep(&out, &read, to, Task::Prepare, moved, None)
        {
            return Some(why);
        }
        self.end_as(at, |r| {
            r.end(Status::Written, None, Some(now_ms()));
            r.extra
                .insert("prepared_by".into(), json!("fast-precompute"));
        });
        None
    }

    /// Settles the plan it was at, once nothing goes on any more, and says of those after it that they
    /// were not begun. `settled` when only a person says that it is over.
    fn over(&mut self, end: EndState, settled: bool, say: &dyn Fn(Said)) -> Result<(), String> {
        let rust = self.process.as_ref().and_then(|p| p.rust.clone());
        let ended_here = self.waits.is_some() || self.stuck.is_some();
        let at = match (&rust, &end) {
            (Some(n), _) => self.at(n),
            // What was never started is left to `close`.
            _ if self.left.is_empty() || self.process.is_none() || ended_here => None,
            (_, EndState::Exited(0, false) | EndState::Gone) if self.between => None,
            _ => Some(0),
        };
        if matches!(end, EndState::Exited(_, true)) && !ended_here {
            if let Some(at) = at {
                self.end(at, Status::Cancelled, Some(STOPPED), Some(now_ms()));
            }
            return Err(STOPPED.into());
        }
        if let Some(at) = at {
            let plan = self.left[at].number();
            match rust.map(|n| self.precomputed(&n, &end)) {
                Some(None) => say(Said::Ended(plan, None)),
                declined => {
                    let (status, why) = self.how(end, declined.flatten(), settled);
                    let ms = (status != Status::Unknown).then(now_ms);
                    self.end(at, status, Some(&why), ms);
                    // The list of runs says the rest.
                    if status == Status::Failed {
                        say(Said::Ended(plan, Some(why)));
                    }
                }
            }
        }
        for a in self.left.iter().skip(self.waits.is_some().into()) {
            say(Said::Ended(a.number(), Some(self.not_begun())));
        }
        Ok(())
    }

    /// How a plan ended that has no results, and why. `declined` is what `precomputed` says.
    fn how(&self, end: EndState, declined: Option<String>, settled: bool) -> (Status, String) {
        let log = self.text("log");
        // RAS Commander logs there too.
        let error = |l: &&str| !l.trim().is_empty() && !l.contains(" - INFO - ");
        let last = log.lines().rev().find(error);
        let last = last.filter(|_| declined.is_none());
        match (end, declined) {
            (_, Some(why)) if why == super::CHANGED => (Status::Failed, why),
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
        }
    }

    fn not_begun(&self) -> String {
        let why = self.stuck.clone();
        why.unwrap_or_else(|| format!("{NOT_BEGUN}."))
    }

    /// Clears up when nothing goes on any more. What can't be done now is done when the project is
    /// opened again.
    pub(super) fn close(mut self, tries: u32) {
        let first = self.waits.is_some().into();
        while let Some(a) = self.left.get(first) {
            // Nobody was told about these, unlike in the window that gave the order.
            if self.taken_over {
                self.end(first, Status::Failed, Some(&self.not_begun()), None);
                continue;
            }
            if way(&a.folder, DEEP).is_ok() {
                let _ = fs::remove_dir_all(&a.folder);
            }
            self.left.remove(first);
        }
        self.unsaved
            .retain(|(folder, run, _)| attempt::save(folder, DEEP, run).is_err());
        let _ = self.save();
        self.pause("clearing");
        if self.waits.is_none() {
            let copy = self.extras.copy.clone();
            let stays = self.copies.contains(&copy) && self.copy_stays();
            if stays && self.tell() {
                // It is the person's from now on.
                self.copies.retain(|c| *c != copy);
            }
            let stays = |c: &PathBuf| stays && *c == copy;
            self.copies.retain(|c| stays(c) || !cleared(c, tries));
        }
        self.pause("cleared");
        if self.unsaved.is_empty() && self.copies.is_empty() {
            forget(&self.place, self.owner.take(), tries);
        } else {
            let _ = self.save();
        }
    }

    /// The runs of this job whose records can be read, the newest first.
    fn runs(&self) -> Vec<NativeRun> {
        let folder = self.project.parent().unwrap_or(&self.project);
        let mut runs = runs(&crate::project::runs_dir(folder), &self.project);
        runs.retain(|r| r.is_of(self.number()));
        runs
    }

    /// Whether the copy can have the only one of a file that HEC-RAS wrote. What belongs to plans that it
    /// did not finish is no result.
    fn copy_stays(&self) -> bool {
        if self.task != Task::Compute || !self.finished {
            return false;
        }
        let (runs, now) = (self.runs(), self.extras.now());
        let with = self.extras.with(&now, &runs);
        self.pause("compared");
        // Somebody can have written into one while it was compared.
        !with || self.extras.now() != now || runs.iter().any(|r| self.extras.named_by(r))
    }

    /// Has the runs say that files are in the copy: those with files that could not be kept, or else the
    /// newest, as nobody knows whose they are.
    fn tell(&self) -> bool {
        let runs = self.runs();
        let lost = runs.iter().filter(|r| r.not_kept.is_some());
        let mut of: Vec<_> = lost.collect();
        of.extend(runs.first().filter(|_| of.is_empty()));
        let told = |r: &&NativeRun| self.extras.tell(&r.folder, "").is_ok();
        !of.is_empty() && of.iter().all(told)
    }

    /// Where the files of the first plan are: the results, and what was moved before something was in the
    /// way.
    fn places(&self) -> (String, String) {
        let a = &self.left[0];
        let copy = outside::shown(&self.extras.copy);
        let others = has_files(&a.folder).then(|| outside::shown(&a.folder));
        let others = others.map(|folder| format!(" Other files of this run are in {folder}."));
        (
            format!("{} stayed in {copy}.", hdf_name(&a.plan, self.task)),
            others.unwrap_or_default(),
        )
    }

    /// Ends a plan whose files wait, because a person doesn't want to wait for that. They stay where they
    /// are.
    fn leave(mut self) -> Result<(), NotKept> {
        let a = &self.left[0];
        // For its record.
        make_folder(&a.folder)?;
        let copy = &self.extras.copy;
        let hdf = hdf_name(&a.plan, self.task);
        let places = match &a.geometry {
            Some(g) => g.places(copy, &a.folder),
            None if copy.join(&hdf).is_file() && !a.folder.join(&hdf).is_file() => {
                let (made, others) = self.places();
                format!("{made} {DELETE}{others}")
            }
            // What is with the project already is only looked at once more.
            None => {
                self.conclude(false);
                return Ok(());
            }
        };
        let why = format!(
            "HEC-RAS has finished this plan, but the files it made were not kept. {places}"
        );
        let copy = std::mem::take(&mut self.extras.copy);
        self.copies.retain(|c| *c != copy);
        self.waits = None;
        self.end_as(0, |r| {
            r.end(Status::Failed, Some(&why), None);
            r.left = true;
        });
        self.close(1);
        Ok(())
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
        let Some(process) = &mut self.process else {
            return Some(false);
        };
        if process.identity.is_none() {
            let path = process.path.as_os_str();
            process.identity = attempt::find(&[path], None).ok()?;
        }
        match &process.identity {
            Some(id) => {
                let end = attempt::watch(id, None).ok()?;
                Some(matches!(end, EndState::Live))
            }
            None => Some(false),
        }
    }

    /// Brings a job to its end that no longer goes on.
    fn conclude(mut self, settled: bool) {
        match Words::new(&self.place).and_then(|mut said| Ok((said.lines()?, said))) {
            Ok((lines, mut said)) => {
                for line in lines {
                    self.hear(&line, &mut said.now, None, &|_| ());
                }
            }
            // It was never started.
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            // Another program has it open. It can speak of results.
            Err(_) => return,
        }
        let _ = self.over(EndState::Gone, settled, &|_| ());
        self.close(1);
    }
}

/// What the script says, line by line.
struct Words {
    file: File,
    rest: Vec<u8>,
    /// What is being done by the words so far. Empty until a plan is begun that has not ended.
    now: Doing,
}

/// What the script says in a line, if that is one of its own.
fn parsed(line: &str) -> Option<Value> {
    serde_json::from_str(line.strip_prefix(MARK)?).ok()
}

/// The Rust pre-compute program works on a plan. It doesn't say more.
fn by_rust(plan: &str) -> Doing {
    Doing {
        plan: Some(plan.into()),
        who: "Rust program".into(),
        what: format!("The Rust program is preparing {plan}"),
        course: Some(Course::watched(Instant::now(), Stage::PreCompute).into()),
        ..Doing::default()
    }
}

impl Words {
    fn new(place: &Path) -> std::io::Result<Self> {
        Ok(Self {
            file: patient(|| File::open(place.join("said")))?,
            rest: Vec::new(),
            now: Doing::default(),
        })
    }

    /// The whole lines since the last time.
    fn lines(&mut self) -> std::io::Result<Vec<String>> {
        // Another try goes on where the last one had to stop.
        patient(|| self.file.read_to_end(&mut self.rest))?;
        let whole = self.rest.iter().rposition(|b| *b == b'\n');
        let whole: Vec<u8> = self.rest.drain(..whole.map_or(0, |n| n + 1)).collect();
        let text = String::from_utf8_lossy(&whole);
        Ok(text.lines().map(str::to_owned).collect())
    }
}

/// What a file is like, when that is enough to know it again.
fn known(p: &Path) -> Option<State> {
    state(p).filter(|(_, time)| time.is_some())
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
    old.push(REMOVING);
    let old = PathBuf::from(old);
    for n in 0..tries {
        if n > 0 {
            std::thread::sleep(Duration::from_millis(250));
        }
        // Without its drive nobody knows whether it is still there.
        if !dir.parent().is_some_and(Path::is_dir) {
            return false;
        }
        if inside(dir).is_ok() {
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

/// Removes the note of a job, which `owner` holds.
fn forget(place: &Path, owner: Option<Arc<File>>, tries: u32) {
    if cleared(place, tries) {
        drop(owner);
        let _ = fs::remove_file(place.with_extension("lock"));
    }
}

/// Looks after the jobs of a project whose window is gone. Those that are over are brought to their end,
/// before the project is read. One that still goes on is returned for [`super::Work::resume`]. Files that
/// could not be kept before are tried `again` or left waiting: each try can take seconds.
pub fn recover(project: &Path, notes: &Path, again: bool) -> Option<Job> {
    let project = project.canonicalize().ok()?;
    let mut going = None;
    for entry in fs::read_dir(notes).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let number = name.strip_suffix(REMOVING).unwrap_or(&name);
        // Other things there are none of a job.
        let place = attempt::note_path(number, notes).filter(|_| entry.path().is_dir());
        let Some(place) = place else { continue };
        if number != name || !place.join(NOTE).exists() {
            // The window was ended while it made or removed this folder.
            if let Ok(owner) = lock(&place) {
                forget(&place, Some(owner), 1);
            }
            continue;
        }
        let ours = |j: &Job| j.project == project && here(&j.computer);
        let Some(mut job) = Job::hold(&place, ours) else {
            continue;
        };
        match job.goes_on() {
            Some(true) if going.is_none() => {
                job.identified();
                job.last = job.last_words();
                going = Some(job);
            }
            Some(false) if again || job.waits.is_none() => job.conclude(false),
            _ => {}
        }
    }
    going
}

/// Says of the runs without an end, and of those whose files wait, what the user's settings on this
/// computer know about them.
pub fn look(runs: &mut Vec<NativeRun>, notes: &Path) {
    for run in runs.iter_mut() {
        look_at(run, notes);
    }
    // Prepared files and geometry tables are no run.
    runs.retain(|r| r.waits || r.task == Task::Compute || r.status() != Status::Written);
}

/// The folder of the note about a run's job.
fn place(run: &NativeRun, notes: &Path) -> Option<PathBuf> {
    attempt::note_path(run.attempt()?.get(..32)?, notes)
}

/// Whether two folders are that of one run, which can be gone. A copy of the project has one with the same
/// name.
fn same_run(a: &Path, b: &Path) -> bool {
    let project = |p: &Path| p.ancestors().nth(DEEP)?.canonicalize().ok();
    a.file_name() == b.file_name() && project(a).is_some_and(|a| project(b) == Some(a))
}

/// Whether this is the computer with that name.
fn here(computer: &str) -> bool {
    attempt::host().is_some_and(|h| h.eq_ignore_ascii_case(computer))
}

pub(super) fn look_at(run: &mut NativeRun, notes: &Path) {
    run.waits = false;
    if run.unresolved() {
        ask(run, notes);
    }
    // They do so too when a person said that the run was over.
    let ours = |j: &Job| here(&j.computer) && j.has(&run.folder);
    if !run.other_window
        && let Some(job) = place(run, notes).and_then(|p| Job::read(&p)).filter(ours)
        && job.waits.is_some()
    {
        // Whole results may be there by now, but nobody has finished the run with them. What else could not
        // be kept is said when they are.
        (run.error, run.waits, run.output, run.not_kept) = (job.waits, true, None, None);
    }
}

/// Asks the settings about a run without an end.
fn ask(run: &mut NativeRun, notes: &Path) {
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
    let late = |(folder, ..): &&(PathBuf, NativeRun, String)| same_run(folder, &run.folder);
    if let Some((_, known, why)) = job.unsaved.iter().find(late) {
        let folder = std::mem::take(&mut run.folder);
        *run = known.clone();
        (run.folder, run.unsaved) = (folder, Some(why.clone()));
        return;
    }
    if !job.has(&run.folder) {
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

    /// Has the files that wait stay where they are, and doesn't wait for them any more.
    pub fn leave(mut self, notes: &Path) -> Self {
        // Nothing is made on a drive that is away.
        if let Some(project) = self.folder.ancestors().nth(DEEP)
            && !project.is_dir()
        {
            self.unsaved = Some(format!(
                "Nothing was decided, because the project can't be reached: {}",
                outside::shown(project)
            ));
            return self;
        }
        let ours = |j: &Job| here(&j.computer) && j.has(&self.folder) && j.waits.is_some();
        if let Some(job) = place(&self, notes).and_then(|p| Job::hold(&p, ours)) {
            let left = job.leave();
            let mut run = self.now(notes);
            if let Err(NotKept::NotYet(why) | NotKept::Useless(why)) = left {
                run.unsaved = Some(format!(
                    "Nothing was decided, because the folder of this run can't be used. {why}"
                ));
            }
            return run;
        }
        self.now(notes)
    }

    /// The same as it is by now.
    fn now(self, notes: &Path) -> Self {
        let mut run = self.again().unwrap_or(self);
        look_at(&mut run, notes);
        run
    }

    /// Takes a person's word that it isn't running any more, unless this computer knows better.
    pub fn settle(self, notes: &Path) -> Self {
        let mut run = self.now(notes);
        if !run.unresolved() || run.other_window {
            return run;
        }
        let ours = |j: &Job| here(&j.computer) && j.has(&run.folder);
        if let Some(job) = place(&run, notes).and_then(|p| Job::hold(&p, ours)) {
            job.conclude(true);
            run = run.now(notes);
            if !run.unresolved() {
                return run;
            }
        }
        run.settled();
        if let Err(e) = attempt::save(&run.folder, DEEP, &run) {
            run.unsaved = Some(attempt::this_session_only(&e));
        }
        run
    }
}

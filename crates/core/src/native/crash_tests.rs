//! The window is ended by force at each step of a job of HEC-RAS, and the project is opened again.

use super::*;
use crate::attempt;
use crate::engine::Status;
use crate::project::Project;
use serde_json::json;
use std::fs;

/// Holds the window at a step until it is ended by force.
pub(super) fn pause(at: &str, project: &Path) {
    if std::env::var("JOB_TEST").as_deref() == Ok(at) {
        let beside = project.parent().unwrap().parent().unwrap();
        fs::write(beside.join("ready"), at).unwrap();
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn wait(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(40), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn read(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}

fn change(p: &Path, how: impl FnOnce(&mut Value)) {
    let mut v = read(p);
    how(&mut v);
    fs::write(p, v.to_string()).unwrap();
}

fn stand_in() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let target = exe.parent().unwrap().parent().unwrap();
    target.join("examples/fake_engine.exe")
}

/// A made-up project in a folder of its own.
struct Model(PathBuf);

type Opened = (Option<Job>, Vec<NativeRun>);

impl Model {
    fn new(name: &str) -> Self {
        let exe = std::env::current_exe().unwrap();
        let root = exe.with_file_name(format!("HEC-RAS forced end {name}"));
        let _ = fs::remove_dir_all(&root);
        let model = root.join("model");
        fs::create_dir_all(&model).unwrap();
        let mut project = "Proj Title=T\nGeom File=g02\n".to_owned();
        for n in ["04", "05", "07"] {
            project += &format!("Plan File=p{n}\n");
            let text = format!("Plan Title={n}\nGeom File=g02\nFlow File=u01\nDSS File=M.dss\n");
            fs::write(model.join(format!("M.p{n}")), text).unwrap();
        }
        fs::write(model.join("M.prj"), project).unwrap();
        fs::write(model.join("M.g02"), "Geom Title=G\n").unwrap();
        Self(root)
    }

    fn project(&self) -> PathBuf {
        self.0.join("model").join("M.prj")
    }

    fn notes(&self) -> PathBuf {
        self.0.join("notes")
    }

    /// `compute 07 04`, or `rust 07` to have the Rust pre-compute program tried first.
    fn order(&self, what: &str) -> Order {
        let mut words = what.split(' ');
        let task = words.next().unwrap();
        Order {
            project: self.project(),
            runs_dir: self.0.join("model").join("fast-unsteady-runs"),
            notes: self.notes(),
            plans: words
                .map(|n| self.project().with_extension(format!("p{n}")))
                .collect(),
            task: match task {
                "compute" => Task::Compute,
                _ => Task::Prepare,
            },
            hec_ras: Ok(HecRas {
                release: Release {
                    name: "6.6".into(),
                    exe: stand_in(),
                },
                python: stand_in(),
            }),
            precompute: (task == "rust").then(stand_in),
        }
    }

    /// A window that carries out an order and stays at a step.
    fn window(&self, what: &str, at: &str) -> Child {
        let _ = fs::remove_file(self.0.join("ready"));
        let mut c = quiet(&std::env::current_exe().unwrap());
        c.args(["--exact", "native::crash_tests::helper"])
            .env("JOB_TEST", at)
            .env("JOB_ROOT", &self.0)
            .env("JOB_ORDER", what)
            .stdout(Stdio::null());
        let child = c.spawn().unwrap();
        wait(at, || self.0.join("ready").exists());
        child
    }

    /// The same, ended by force there.
    fn ended_at(&self, what: &str, at: &str) {
        let mut window = self.window(what, at);
        window.kill().unwrap();
        window.wait().unwrap();
    }

    fn go(&self) {
        fs::write(self.0.join("go"), "").unwrap();
    }

    /// What a window finds that opens the project.
    fn open(&self) -> Opened {
        let job = recover(&self.project(), &self.notes());
        let mut runs = Project::open(&self.project()).unwrap().hec_ras_runs;
        look(&mut runs, &self.notes());
        runs.sort_by(|a, b| b.plan.cmp(&a.plan));
        (job, runs)
    }

    /// Lets a job go on to its end in this window.
    fn finish(&self, job: Job) -> (Result<(), String>, Vec<Said>) {
        ended(Work::resume(job, || ()))
    }

    /// The records on the disk as the plan and the status, the last plan first.
    fn records(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .folders()
            .iter()
            .map(|f| read(&f.join("run.json")))
            .map(|r| {
                format!(
                    "{} {}",
                    r["plan"].as_str().unwrap(),
                    r["status"].as_str().unwrap()
                )
            })
            .collect();
        all.sort_by(|a, b| b.cmp(a));
        all
    }

    /// The folders of the attempts.
    fn folders(&self) -> Vec<PathBuf> {
        let all = fs::read_dir(self.0.join("model/fast-unsteady-runs/hec-ras"));
        let all = all.into_iter().flatten().flatten().map(|e| e.path());
        all.collect()
    }

    fn folder(&self, plan: &str) -> PathBuf {
        let name = format!("M.{plan}-");
        let of = |p: &PathBuf| p.file_name().unwrap().to_str().unwrap().starts_with(&name);
        self.folders().into_iter().find(of).unwrap()
    }

    /// The copies beside the project.
    fn copies(&self) -> Vec<PathBuf> {
        let all = fs::read_dir(&self.0).unwrap().flatten().map(|e| e.path());
        let hidden = |p: &PathBuf| p.file_name().unwrap().to_str().unwrap().starts_with('.');
        all.filter(hidden).collect()
    }

    /// The job as it is noted in the user's settings.
    fn note(&self) -> PathBuf {
        let all = fs::read_dir(self.notes()).unwrap().flatten();
        let mut all = all.map(|e| e.path().join("job.json"));
        all.find(|p| p.exists()).expect("no note")
    }

    fn script(&self) -> attempt::Identity {
        let noted = || read(&self.note())["process"]["identity"].clone();
        wait("the script", || noted().is_object());
        serde_json::from_value(noted()).unwrap()
    }

    /// Nothing of the job is left beside the project or in the settings.
    fn assert_clean(&self, at: &str) {
        assert_eq!(self.copies(), [PathBuf::new(); 0], "{at}");
        let notes = fs::read_dir(self.notes()).into_iter().flatten().flatten();
        let notes: Vec<_> = notes.map(|e| e.path()).collect();
        assert_eq!(notes, [PathBuf::new(); 0], "{at}");
    }

    /// The results of a plan, with the DSS file as it was after that plan, and nothing twice.
    fn assert_results(&self, runs: &[NativeRun], plan: &str, dss: &str) {
        let of: Vec<_> = runs.iter().filter(|r| r.plan == plan).collect();
        let [run] = of[..] else { panic!("{runs:?}") };
        assert_eq!((run.status(), run.why()), (Status::Written, None));
        assert!(run.output.as_ref().unwrap().is_file());
        assert_eq!(fs::read_to_string(run.folder.join("M.dss")).unwrap(), dss);
        let files = fs::read_dir(&run.folder).unwrap().flatten();
        let mut files: Vec<_> = files
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        files.sort();
        let n = &plan[1..];
        let wanted = [
            format!("M.b{n}"),
            "M.dss".into(),
            format!("M.p{n}.02JAN2000 0000.rst"),
            format!("M.p{n}.hdf"),
            "M.x02".into(),
            "messages of HEC-RAS.txt".into(),
            "run.json".into(),
        ];
        assert_eq!(files, wanted);
    }
}

fn ended(mut work: Work) -> (Result<(), String>, Vec<Said>) {
    let start = Instant::now();
    let end = loop {
        if let Some(end) = work.finished() {
            break end;
        }
        assert!(start.elapsed() < Duration::from_secs(40), "it did not end");
        std::thread::sleep(Duration::from_millis(20));
    };
    wait("it did not clear up", || work.is_done());
    (end, work.news())
}

/// Ends a program as somebody else could, and waits for that.
fn end(id: &attempt::Identity) {
    let control = Control::default();
    control.stop.store(true, Ordering::Relaxed);
    let end = attempt::watch(id, Some(&control));
    assert!(matches!(end, Ok(attempt::EndState::Exited(_, true))));
}

fn runs_on(id: &attempt::Identity) -> bool {
    attempt::identify(id.pid).as_ref() == Some(id)
}

/// Not a test of its own: the window that the others end by force.
#[test]
fn helper() {
    if let Some(root) = std::env::var_os("JOB_ROOT") {
        let order = Model(root.into()).order(&std::env::var("JOB_ORDER").unwrap());
        pause("before", &order.project);
        let number = attempt::new_key().unwrap();
        let _ = carry_out(&order, &number, &Control::default(), &|_| ());
    }
}

#[test]
fn before_the_record() {
    for at in ["before", "noted"] {
        let model = Model::new(at);
        model.ended_at("compute 07 04", at);
        assert_eq!(model.folders().len(), 0, "{at}");
        let (job, runs) = model.open();
        assert!(job.is_none() && runs.is_empty(), "{at}: {runs:?}");
        model.assert_clean(at);
    }
}

#[test]
fn before_hec_ras_was_started() {
    for at in ["recorded", "copying", "copied"] {
        let model = Model::new(at);
        model.ended_at("compute 07 04", at);
        assert_eq!(model.records(), ["p07 starting", "p04 starting"], "{at}");
        let record = read(&model.folder("p07").join("run.json"));
        let attempt = record["attempt"].as_str().unwrap();
        assert!(attempt.len() > 32 && attempt.ends_with("-p07"), "{attempt}");
        if at != "recorded" {
            // The number is in the path of the folder that HEC-RAS works in.
            let [copy] = &model.copies()[..] else {
                panic!("{at}")
            };
            assert!(copy.to_str().unwrap().ends_with(&attempt[..8]), "{copy:?}");
        }
        let (job, runs) = model.open();
        assert!(job.is_none(), "{at}");
        assert_eq!(runs.len(), 2, "{at}");
        for run in runs {
            assert_eq!(run.status(), Status::Failed, "{at}");
            assert!(run.why().unwrap().contains("did not begin"), "{run:?}");
            assert!(!run.unresolved() && run.output.is_none(), "{at}");
        }
        model.assert_clean(at);
    }
}

/// Nothing says whether it was started, and it isn't there.
#[test]
fn at_the_start_of_hec_ras() {
    let model = Model::new("launching");
    model.ended_at("compute 07 04", "launching");
    let (job, runs) = model.open();
    assert!(job.is_none());
    let status: Vec<_> = runs.iter().map(NativeRun::status).collect();
    assert_eq!(status, [Status::Unknown, Status::Failed]);
    assert!(!runs[0].unresolved());
    model.assert_clean("launching");
}

/// HEC-RAS goes on: it is shown as running, held by one window, and brought to its end.
#[test]
fn while_hec_ras_runs() {
    for (at, records) in [
        ("spawned", ["p07 starting", "p04 starting"]),
        ("identified", ["p07 starting", "p04 starting"]),
        ("working", ["p07 running", "p04 starting"]),
    ] {
        let model = Model::new(at);
        model.ended_at("compute 07 04", at);
        wait("HEC-RAS", || model.0.join("hec-ras.pid").exists());
        assert_eq!(model.records(), records, "{at}");
        // A field of a later version of this program stays.
        let record = model.folder("p07").join("run.json");
        change(&record, |r| r["later"] = json!({"x": 42}));
        let (job, runs) = model.open();
        let job = job.expect(at);
        assert!(runs.iter().all(|r| r.unresolved() && r.other_window));
        let (again, _) = model.open();
        assert!(again.is_none(), "{at}: a second window took it");
        assert!(runs_on(&model.script()), "{at}");
        assert_eq!(model.copies().len(), 1, "{at}: started a second time");
        let work = Work::resume(job, || ());
        assert_eq!((work.left.len(), work.task), (2, Task::Compute));
        model.go();
        let (end, news) = ended(work);
        assert_eq!(end, Ok(()), "{at}");
        let plans = ["p07", "p04"].map(|p| Said::Ended(p.into(), None));
        assert!(plans.iter().all(|p| news.contains(p)), "{at}: {news:?}");
        let (job, runs) = model.open();
        assert!(job.is_none() && runs.len() == 2, "{at}");
        model.assert_results(&runs, "p07", "plan 07\n");
        model.assert_results(&runs, "p04", "plan 07\nplan 04\n");
        assert!(runs.iter().all(|r| r.seconds.is_some()), "{runs:?}");
        let record = read(&record);
        assert_eq!(record["later"], json!({"x": 42}));
        assert!(record["pid"].is_u64() && record["created"].is_u64());
        assert!(record["computer"].is_string() && record["program"].is_string());
        model.assert_clean(at);
    }
}

/// The plan has ended, and what it wrote is being taken out of the copy.
#[test]
fn while_the_results_are_kept() {
    for at in ["ended", "extras", "results", "written", "settled", "taken"] {
        let model = Model::new(at);
        model.go();
        model.ended_at("compute 07 04", at);
        if at == "extras" {
            fs::write(model.folder("p07").join("M.p07.part"), "half").unwrap();
        }
        let (job, runs) = model.open();
        let kept = !matches!(at, "ended" | "extras");
        let done = |r: &&NativeRun| r.status() == Status::Written;
        assert!(runs.iter().filter(done).count() >= kept as usize, "{at}");
        if let Some(job) = job {
            assert_eq!(model.finish(job).0, Ok(()), "{at}");
        }
        wait("the end", || model.open().0.is_none());
        let (_, runs) = model.open();
        assert_eq!(runs.len(), 2, "{at}: {runs:?}");
        model.assert_results(&runs, "p07", "plan 07\n");
        model.assert_results(&runs, "p04", "plan 07\nplan 04\n");
        model.assert_clean(at);
    }
}

/// The same with the last plan, whose files are moved. The script ends without a window.
#[test]
fn while_the_last_results_are_kept() {
    for at in [
        "ended", "extras", "results", "written", "settled", "clearing", "cleared",
    ] {
        let model = Model::new(&format!("last {at}"));
        model.go();
        model.ended_at("compute 07", at);
        wait("the script", || !runs_on(&model.script()));
        let (job, runs) = model.open();
        assert!(job.is_none() && runs.len() == 1, "{at}: {runs:?}");
        model.assert_results(&runs, "p07", "plan 07\n");
        assert_eq!(model.records(), ["p07 written"], "{at}");
        model.assert_clean(at);
    }
}

#[test]
fn ended_while_no_window_was_open() {
    let model = Model::new("meanwhile");
    model.ended_at("compute 07", "working");
    let script = model.script();
    model.go();
    wait("the script", || !runs_on(&script));
    let (job, runs) = model.open();
    assert!(job.is_none());
    model.assert_results(&runs, "p07", "plan 07\n");
    model.assert_clean("meanwhile");
}

#[test]
fn gone_without_results() {
    let model = Model::new("gone");
    model.ended_at("compute 07 04", "working");
    wait("HEC-RAS", || model.0.join("hec-ras.pid").exists());
    let script = model.script();
    end(&script);
    let (job, runs) = model.open();
    assert!(job.is_none() && runs.len() == 2);
    let status: Vec<_> = runs.iter().map(NativeRun::status).collect();
    assert_eq!(status, [Status::Unknown, Status::Failed]);
    assert!(runs[0].why().unwrap().starts_with(attempt::UNKNOWN));
    assert!(runs.iter().all(|r| !r.unresolved() && r.output.is_none()));
    assert_eq!(model.records(), ["p07 unknown", "p04 failed"]);
    wait("the copy", || {
        model.open();
        model.copies().is_empty()
    });
    model.assert_clean("gone");
}

/// Stops the script of this attempt and the HEC-RAS it started, and no other one.
#[test]
fn stop_after_the_window_was_ended() {
    let model = Model::new("stop");
    model.ended_at("compute 07 04", "working");
    wait("HEC-RAS", || model.0.join("hec-ras.pid").exists());
    let pid = fs::read_to_string(model.0.join("hec-ras.pid")).unwrap();
    let ours = attempt::identify(pid.parse().unwrap()).unwrap();
    // Another person's HEC-RAS works on another copy of the same project.
    let other = Model::new("stop other");
    let mut c = quiet(&stand_in());
    c.arg("hec-ras")
        .arg(other.project())
        .args(["compute", "07"]);
    let mut other_hec_ras = c.stdin(Stdio::piped()).spawn().unwrap();
    let script = model.script();
    let work = Work::resume(model.open().0.unwrap(), || ());
    work.cancel();
    let (end, _) = ended(work);
    assert_eq!(end, Ok(()));
    wait("HEC-RAS", || !runs_on(&ours));
    assert!(!runs_on(&script));
    assert!(other_hec_ras.try_wait().unwrap().is_none(), "another one");
    other_hec_ras.kill().unwrap();
    other_hec_ras.wait().unwrap();
    let (_, runs) = model.open();
    let status: Vec<_> = runs.iter().map(NativeRun::status).collect();
    assert_eq!(status, [Status::Cancelled, Status::Failed]);
    model.assert_clean("stop");
}

/// Windows has given the number to another program: that one is neither shown nor stopped. The copy is
/// still in use here, so it isn't touched until it is free.
#[test]
fn a_number_that_windows_uses_again() {
    for (field, by) in [("created", 1), ("created", -1), ("pid", 0)] {
        let model = Model::new(&format!("number {field} {by}"));
        model.ended_at("compute 07", "working");
        wait("HEC-RAS", || model.0.join("hec-ras.pid").exists());
        let script = model.script();
        change(&model.note(), |n| {
            let id = &mut n["process"]["identity"];
            id[field] = match field {
                "pid" => json!(std::process::id()),
                _ => json!((script.created as i64 + by) as u64),
            };
        });
        let copy = model.copies();
        let files = || fs::read_dir(&copy[0]).unwrap().count();
        let before = files();
        let (job, runs) = model.open();
        assert!(job.is_none(), "{field} {by}");
        assert_eq!(runs[0].status(), Status::Unknown);
        assert!(runs_on(&script), "{field} {by}: stopped");
        assert_eq!((model.copies(), files()), (copy.clone(), before));
        end(&script);
        wait("the copy", || {
            model.open();
            model.copies().is_empty()
        });
        assert_eq!(model.records(), ["p07 unknown"]);
        model.assert_clean(field);
    }
}

#[test]
fn an_attempt_of_another_computer() {
    let model = Model::new("computer");
    model.ended_at("compute 07", "working");
    let record = model.folder("p07").join("run.json");
    let here = read(&record)["computer"].clone();
    for p in [model.note(), record.clone()] {
        change(&p, |v| v["computer"] = json!("ELSEWHERE"));
    }
    let (job, runs) = model.open();
    assert!(job.is_none());
    assert_eq!(runs[0].status(), Status::Unknown);
    assert!(runs[0].why().unwrap().contains("started on ELSEWHERE"));
    assert!(runs[0].unresolved());
    assert_eq!(model.copies().len(), 1);
    let settled = runs[0].clone().settle(&model.notes());
    assert!(!settled.unresolved());
    assert!(settled.why().unwrap().starts_with("You confirmed"));
    assert!(read(&record)["settled_by_person_unix"].is_u64());
    assert_eq!(model.copies().len(), 1, "it isn't ours to remove");
    assert!(runs_on(&model.script()));
    change(&model.note(), |v| v["computer"] = here);
    let work = Work::resume(model.open().0.unwrap(), || ());
    work.cancel();
    assert_eq!(ended(work).0, Ok(()));
    model.assert_clean("computer");
}

/// The project was copied while HEC-RAS worked. The copy has the past, and the job goes on.
#[test]
fn a_copy_of_the_project() {
    let model = Model::new("copied project");
    model.ended_at("compute 07", "working");
    let away = Model(model.0.join("away"));
    let from = model.folder("p07");
    let to = away.0.join("model/fast-unsteady-runs/hec-ras");
    fs::create_dir_all(to.join(from.file_name().unwrap())).unwrap();
    for file in ["M.prj", "M.p04", "M.p05", "M.p07", "M.g02"] {
        fs::copy(
            model.0.join("model").join(file),
            away.0.join("model").join(file),
        )
        .unwrap();
    }
    let record = to.join(from.file_name().unwrap()).join("run.json");
    fs::copy(from.join("run.json"), record).unwrap();
    assert!(recover(&away.project(), &model.notes()).is_none());
    let mut runs = Project::open(&away.project()).unwrap().hec_ras_runs;
    look(&mut runs, &model.notes());
    assert_eq!(runs[0].status(), Status::Unknown);
    assert!(runs[0].why().unwrap().contains("another copy"), "{runs:?}");
    assert!(!runs[0].unresolved());
    let job = model.open().0.expect("the job goes on");
    model.go();
    assert_eq!(model.finish(job).0, Ok(()));
    model.assert_results(&model.open().1, "p07", "plan 07\n");
}

#[test]
fn one_window_looks_after_a_job() {
    let model = Model::new("windows");
    let mut first = model.window("compute 07", "working");
    let before = read(&model.folder("p07").join("run.json"));
    let (job, runs) = model.open();
    assert!(job.is_none());
    assert!(runs[0].other_window && runs[0].unresolved());
    assert_eq!(runs[0].why(), Some(attempt::OTHER_WINDOW));
    assert!(!runs[0].free(&model.notes()));
    // Only the window that has it can say that it is over.
    assert!(runs[0].clone().settle(&model.notes()).unresolved());
    assert_eq!(read(&model.folder("p07").join("run.json")), before);
    first.kill().unwrap();
    first.wait().unwrap();
    assert!(runs[0].free(&model.notes()));
    let job = model.open().0.expect("the first window is gone");
    model.go();
    assert_eq!(model.finish(job).0, Ok(()));
    model.assert_results(&model.open().1, "p07", "plan 07\n");
}

/// Without the note in the settings nobody can say anything about it but a person.
#[test]
fn a_person_says_that_it_is_over() {
    let model = Model::new("person");
    model.ended_at("compute 07", "working");
    let mut runs = Project::open(&model.project()).unwrap().hec_ras_runs;
    look(&mut runs, &model.0.join("no notes"));
    assert_eq!(runs[0].status(), Status::Unknown);
    assert_eq!(runs[0].why(), Some(attempt::UNCONFIRMED));
    assert!(runs[0].unresolved() && !runs[0].other_window);
    // It can't be saved, and holds in this window all the same.
    let record = runs[0].folder.join("run.json");
    let writable = fs::metadata(&record).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&record, read_only).unwrap();
    let settled = runs[0].clone().settle(&model.0.join("no notes"));
    assert!(!settled.unresolved());
    assert!(settled.unsaved.unwrap().contains("this session only"));
    fs::set_permissions(&record, writable).unwrap();
    // It still goes on, as the settings know.
    let live = runs[0].clone().settle(&model.notes());
    assert!(live.unresolved() && live.other_window, "{live:?}");
    assert!(live.free(&model.notes()));
    let settled = runs[0].clone().settle(&model.0.join("no notes"));
    assert!(!settled.unresolved() && settled.unsaved.is_none());
    assert_eq!(model.records(), ["p07 unknown"]);
    model.go();
    wait("the script", || !runs_on(&model.script()));
    // The results are there after all.
    let settled = runs.remove(0).settle(&model.notes());
    assert_eq!(settled.status(), Status::Written);
    model.assert_clean("person");
}

/// A record that can't be saved is made good for when it can be.
#[test]
fn a_read_only_record() {
    let model = Model::new("read-only");
    model.ended_at("compute 05", "ended");
    let record = model.folder("p05").join("run.json");
    let writable = fs::metadata(&record).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&record, read_only).unwrap();
    wait("the script", || !runs_on(&model.script()));
    let (job, runs) = model.open();
    fs::set_permissions(&record, writable).unwrap();
    assert!(job.is_none());
    assert_eq!(runs[0].status(), Status::Failed);
    assert!(runs[0].why().unwrap().contains("No boundary at A"));
    let unsaved = runs[0].unsaved.as_ref().unwrap();
    assert!(unsaved.contains("could not be saved") && !unsaved.contains("os error"));
    assert_eq!(model.records(), ["p05 running"]);
    let (_, runs) = model.open();
    assert!(runs[0].unsaved.is_none() && runs[0].status() == Status::Failed);
    assert_eq!(model.records(), ["p05 failed"]);
    model.assert_clean("read-only");
}

#[test]
fn preparing_goes_on_too() {
    for (what, at) in [("prepare 07 04", "working"), ("rust 07", "identified")] {
        let model = Model::new(what);
        model.ended_at(what, at);
        let order = model.order(what);
        let (job, runs) = model.open();
        assert!(
            runs.iter()
                .all(|r| r.task == Task::Prepare && r.unresolved())
        );
        assert_eq!(runs.len(), order.plans.len(), "{what}");
        model.go();
        assert_eq!(model.finish(job.expect(what)).0, Ok(()), "{what}");
        for plan in &order.plans {
            let [file] = &made(&order.runs_dir, plan)[..] else {
                panic!("{what}")
            };
            assert!(file.to_str().unwrap().ends_with(".tmp.hdf"));
        }
        // Prepared files are no run.
        assert!(model.open().1.is_empty(), "{what}");
        model.assert_clean(what);
    }
}

/// HEC-RAS isn't started by a window that only takes over: what waited for it says so.
#[test]
fn preparing_that_did_not_come_to_hec_ras() {
    let model = Model::new("rust gone");
    model.ended_at("rust 05 07 04", "identified");
    // The program declined the first plan before the window was gone, or while it was.
    wait("the program", || {
        model.open().0.is_none() || {
            model.go();
            false
        }
    });
    let (_, runs) = model.open();
    assert!(
        runs.iter().all(|r| r.status() == Status::Failed),
        "{runs:?}"
    );
    assert_eq!(runs.len(), 3);
    assert!(
        runs.iter()
            .any(|r| r.why().unwrap().contains("did not begin"))
    );
    model.assert_clean("rust gone");
}

/// Closing the window ends HEC-RAS with it, as before.
#[test]
fn closed_the_usual_way() {
    let model = Model::new("closed");
    let work = Work::start(model.order("compute 07 04"), || ());
    wait("HEC-RAS", || model.0.join("hec-ras.pid").exists());
    let pid = fs::read_to_string(model.0.join("hec-ras.pid")).unwrap();
    let hec_ras = attempt::identify(pid.parse().unwrap()).unwrap();
    let script = model.script();
    drop(work);
    assert!(!runs_on(&script) && !runs_on(&hec_ras));
    let (job, runs) = model.open();
    assert!(job.is_none());
    let [run] = &runs[..] else { panic!("{runs:?}") };
    assert_eq!((&*run.plan, run.status()), ("p07", Status::Cancelled));
    model.assert_clean("closed");
}

#[test]
fn a_folder_that_leads_elsewhere() {
    for link in ["fast-unsteady-runs", "fast-unsteady-runs/hec-ras"] {
        let model = Model::new("junction");
        let elsewhere = model.0.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let link = model.0.join("model").join(link);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        let mut c = quiet(Path::new("cmd"));
        c.args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&elsewhere);
        assert!(c.stdout(Stdio::null()).status().unwrap().success());
        let (end, _) = ended(Work::start(model.order("compute 04"), || ()));
        assert!(end.unwrap_err().contains("leads to another folder"));
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        model.assert_clean("junction");
    }
}

/// As this program wrote them before a record was there from the start.
#[test]
fn records_of_the_older_form() {
    let model = Model::new("older");
    for (n, error) in [
        ("04", "null"),
        ("05", r#""out of memory""#),
        ("07", r#""stopped""#),
    ] {
        let folder = model.0.join(format!(
            "model/fast-unsteady-runs/hec-ras/M.p{n}-1798649210867"
        ));
        fs::create_dir_all(&folder).unwrap();
        let record = format!(
            r#"{{"schema":"ras-commander-desktop-hec-ras-run/v1","plan":"p{n}","hec_ras":"6.6",
"started_ms":1798649210867,"read_ms":1798649210000,"seconds":4.5,"error":{error}}}"#
        );
        fs::write(folder.join("run.json"), record).unwrap();
    }
    let hdf = crate::made_up::hdf("04", "ok");
    fs::write(model.folder("p04").join("M.p04.hdf"), hdf).unwrap();
    let (job, runs) = model.open();
    assert!(job.is_none());
    let status: Vec<_> = runs.iter().map(NativeRun::status).collect();
    assert_eq!(status, [Status::Cancelled, Status::Failed, Status::Written]);
    assert_eq!(runs[1].why(), Some("out of memory"));
    assert!(
        runs.iter()
            .all(|r| !r.unresolved() && r.seconds == Some(4.5))
    );
}

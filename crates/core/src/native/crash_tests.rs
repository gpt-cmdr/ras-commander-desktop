//! The window is ended by force at each step of a job of HEC-RAS, and the project is opened again.

use super::*;
use crate::attempt;
use crate::engine::Status;
use crate::project::Project;
use serde_json::json;
use std::fs;

mod late;

/// Holds the window at a step until it is ended by force, or a file `release` is beside the project.
pub(super) fn pause(at: &str, project: &Path) {
    if std::env::var("JOB_TEST").as_deref() == Ok(at) {
        let beside = project.parent().unwrap().parent().unwrap();
        fs::write(beside.join("ready"), at).unwrap();
        for _ in 0..600 {
            if beside.join("release").exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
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
        for n in ["04", "05", "06", "07", "12"] {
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

    /// `compute 07 04`, or `rust 07` to have the Rust pre-compute program tried first, or `asked 07` when a
    /// person was asked about the model before that.
    fn order(&self, what: &str) -> Order {
        let mut words = what.split(' ');
        let task = words.next().unwrap();
        let plans: Vec<_> = words
            .map(|n| self.project().with_extension(format!("p{n}")))
            .collect();
        let texts = plans.iter().filter(|_| task == "asked");
        let texts: Vec<_> = texts.map(|p| Texts::of(&self.project(), p)).collect();
        Order {
            mesh: Default::default(),
            project: self.project(),
            runs_dir: self.0.join("model").join("fast-unsteady-runs"),
            notes: self.notes(),
            plans,
            task: match task {
                "compute" => Task::Compute,
                "geometry" => Task::Geometry,
                _ => Task::Prepare,
            },
            hec_ras: Ok(HecRas {
                release: Release {
                    name: "6.6".into(),
                    exe: stand_in(),
                },
                python: {
                    let bat = self.0.join("python.bat");
                    if bat.exists() { bat } else { stand_in() }
                },
            }),
            precompute: matches!(task, "rust" | "asked").then(stand_in),
            named: None,
            texts: Texts::all(&texts),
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
        let job = recover(&self.project(), &self.notes(), true);
        (job, self.list())
    }

    /// The list of runs, without another try to keep what waits.
    fn list(&self) -> Vec<NativeRun> {
        let mut runs = Project::open(&self.project()).unwrap().hec_ras_runs;
        look(&mut runs, &self.notes());
        runs.sort_by(|a, b| b.plan.cmp(&a.plan));
        runs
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
        let all = fs::read_dir(made_dir(&self.0.join("model").join("fast-unsteady-runs")));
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

    /// What the script of a job wrote, once this is in it.
    fn said(&self, what: &str) -> PathBuf {
        let of = || {
            let all = fs::read_dir(self.notes()).unwrap().flatten();
            let mut all = all.map(|e| e.path().join("said"));
            all.find(|p| fs::read_to_string(p).is_ok_and(|text| text.contains(what)))
        };
        wait(what, || of().is_some());
        of().unwrap()
    }

    fn script(&self) -> attempt::Identity {
        let noted = || read(&self.note())["process"]["identity"].clone();
        wait("the script", || noted().is_object());
        serde_json::from_value(noted()).unwrap()
    }

    /// Nothing of the job is left beside the project or in the settings.
    fn assert_clean(&self, at: &str) {
        let copies = self.copies();
        assert!(copies.is_empty(), "{at}: {copies:?}");
        let notes = fs::read_dir(self.notes()).into_iter().flatten().flatten();
        let notes: Vec<_> = notes.map(|e| e.path()).collect();
        assert!(notes.is_empty(), "{at}: {notes:?}");
    }

    /// HEC-RAS wrote a DSS file that is with no run, so only the copy is left, and the run names it.
    fn assert_copy_stays(&self, run: &NativeRun) {
        let told = run.not_kept.as_ref().expect("nobody names the copy");
        let copy = outside::shown(&self.copies()[0]);
        assert!(told.ends_with(&copy), "{told}");
        assert_eq!(fs::read_dir(self.notes()).unwrap().count(), 0);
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
        let (model, what) = (Model(root.into()), std::env::var("JOB_ORDER").unwrap());
        if what == "leave" {
            model.list().remove(0).leave(&model.notes());
            return;
        }
        if what == "open" {
            model.open();
            return;
        }
        let order = model.order(&what);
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
        let told = |r: &NativeRun| r.seconds.is_some() && r.result_sha256.is_some();
        assert!(runs.iter().all(told), "{runs:?}");
        let record = read(&record);
        assert_eq!(record["later"], json!({"x": 42}));
        assert!(record["pid"].is_u64() && record["created"].is_u64());
        assert!(record["computer"].is_string() && record["program"].is_string());
        model.assert_clean(at);
    }
}

#[test]
fn spawned_in_path_with_spaces_and_accents() {
    let model = Model::new("café naïve Δέλτα");
    model.ended_at("compute 07", "spawned");
    wait("HEC-RAS", || model.0.join("hec-ras.pid").exists());
    let (job, runs) = model.open();
    let job = job.expect("taken over");
    assert!(runs.iter().all(|r| r.unresolved() && r.other_window));
    model.go();
    assert_eq!(model.finish(job).0, Ok(()));
    let (job, runs) = model.open();
    assert!(job.is_none() && runs.len() == 1);
    model.assert_results(&runs, "p07", "plan 07\n");
    model.assert_clean("accent");
}

#[test]
fn spawned_through_python_bat() {
    struct Release(PathBuf);
    impl Drop for Release {
        fn drop(&mut self) {
            let _ = fs::write(&self.0, "");
        }
    }
    let model = Model::new("python bat");
    let _release = Release(model.0.join("go"));
    let bat = format!("@echo off\r\n\"{}\" %*\r\n", stand_in().display());
    fs::write(model.0.join("python.bat"), bat).unwrap();
    model.ended_at("compute 07", "spawned");
    wait("HEC-RAS", || model.0.join("hec-ras.pid").exists());
    let (job, runs) = model.open();
    let job = job.expect("taken over");
    assert!(runs.iter().all(|r| r.unresolved() && r.other_window));
    model.go();
    assert_eq!(model.finish(job).0, Ok(()));
    let (job, runs) = model.open();
    assert!(job.is_none() && runs.len() == 1);
    model.assert_results(&runs, "p07", "plan 07\n");
    model.assert_clean("bat");
}

const COMPUTING: &str = "HEC-RAS 6.6, p07: Computing 13 %, 01JAN2000 00:00";
const KEEPING: &str = "HEC-RAS 6.6, p07: Keeping the results";
const WRITING: &str = "HEC-RAS 6.6, p12: Writing the results";

/// Has the line of the script with these words say that it was so many milliseconds ago.
fn set_back(said: &Path, words: &str, by: u64) {
    let text = fs::read_to_string(said).unwrap();
    let mut lines: Vec<_> = text.lines().map(str::to_owned).collect();
    let line = lines.iter_mut().find(|l| l.contains(words)).unwrap();
    let (before, at) = line.rsplit_once(r#""at": "#).unwrap();
    let ms: u64 = at.trim_end_matches('}').parse().unwrap();
    *line = format!(r#"{before}"at": {}}}"#, ms - by);
    // The script still has it open and goes on behind this.
    let mut file = File::options().write(true).open(said).unwrap();
    file.write_all(lines.join("\n").as_bytes()).unwrap();
}

/// What is being done, from the news before the first end and from those after it.
fn doing(news: &[Said]) -> [Vec<String>; 2] {
    let end = news.iter().position(|n| matches!(n, Said::Ended(..)));
    let (before, after) = news.split_at(end.unwrap_or(news.len()));
    let words = |n: &Said| match n {
        Said::Doing(d) => Some(d.text()),
        _ => None,
    };
    [before, after].map(|news| news.iter().filter_map(words).collect())
}

/// It is there at the first look, with the real age. What is over by then is not told again.
#[test]
fn the_stage_of_a_job_that_is_taken_over() {
    // What only prepares a plan ends before its solver computes, whatever is still said of that.
    let preparing = "HEC-RAS 6.6, p07: Geometry preprocessor";
    for (what, last, stage, kept, stages) in [
        ("compute 07 04", "computing", COMPUTING, KEEPING, 5),
        (
            "compute 12 04",
            "writing",
            WRITING,
            "HEC-RAS 6.6, p12: Keeping the results",
            5,
        ),
        (
            "prepare 07 04",
            "computing",
            preparing,
            "Keeping the files that HEC-RAS 6.6 made for p07",
            4,
        ),
    ] {
        let model = Model::new(&format!("stage {what}"));
        model.ended_at(what, "working");
        let plan = &what["compute ".len()..][..2];
        // HEC-RAS began an hour ago. Two hours ago, nobody had noted that yet.
        let hour = 3_600_000;
        set_back(&model.said(last), r#""started": "#, hour);
        let record = model.folder(&format!("p{plan}")).join("run.json");
        change(&record, |r| {
            r["started_ms"] = json!(runs::now_ms() - 2 * hour)
        });
        let job = model.open().0.unwrap();
        assert_eq!(job.doing().text(), stage);
        let work = Work::resume(job, || ());
        let age = work.started.elapsed().as_secs();
        assert!((3600..3700).contains(&age), "{age}");
        model.go();
        let (end, news) = ended(work);
        assert_eq!(end, Ok(()));
        let [before, after] = doing(&news);
        assert!(!before.is_empty(), "{news:?}");
        let of_it = |d: &String| d == stage || d == kept;
        assert!(before.iter().all(of_it), "{before:?}");
        // The next one goes through all of its own.
        let next = after.iter().all(|d| d.contains("p04"));
        assert!(next && after.len() == stages, "{after:?}");
        model.assert_clean(what);
    }
}

/// HEC-RAS is done with the plan, and its files are kept. After that, nothing is said of it.
#[test]
fn no_stage_of_a_plan_that_has_ended() {
    for (at, first) in [("ended", KEEPING), ("settled", "Starting")] {
        let model = Model::new(&format!("stage {at}"));
        model.go();
        model.ended_at("compute 07 04", at);
        let job = model.open().0.unwrap();
        assert_eq!(job.doing().text(), first, "{at}");
        let (end, news) = model.finish(job);
        assert_eq!(end, Ok(()));
        let told = doing(&news).concat();
        let old = |d: &&String| *d == first;
        let new: Vec<_> = told.iter().skip_while(old).collect();
        assert!(new.len() < told.len(), "{at}: {told:?}");
        let next = new.iter().all(|d| d.contains("p04"));
        assert!(next && new.len() == 5, "{at}: {new:?}");
    }
}

/// Then it says for how long nothing new came, or what is in the way.
#[test]
fn old_words_of_a_job_that_is_taken_over() {
    let model = Model::new("old words");
    model.ended_at("compute 07", "working");
    set_back(&model.said("computing"), r#""computing""#, 12 * 60_000);
    let job = model.open().0.unwrap();
    let words = format!("{COMPUTING}, Last change in its window 12 min ago");
    assert_eq!(job.doing().text(), words);
    model.go();
    assert_eq!(model.finish(job).0, Ok(()));

    // What it was asked for is no stage that anybody has seen.
    for what in ["compute 06", "prepare 06"] {
        let model = Model::new(&format!("stuck {what}"));
        model.ended_at(what, "working");
        model.said("quiet");
        let job = model.open().0.unwrap();
        let quiet = "HEC-RAS 6.6 is working on p06, but nothing has moved since 14:32";
        assert_eq!(job.doing().what(), quiet);
        assert!(
            job.doing()
                .stuck
                .as_ref()
                .unwrap()
                .1
                .contains("If you stop it")
        );
        assert!(!job.doing().asks());
        let work = Work::resume(job, || ());
        work.cancel();
        let (_, news) = ended(work);
        let told = doing(&news).concat();
        assert!(told.iter().all(|d| d.starts_with(quiet)), "{told:?}");
    }
}

/// There is nothing to keep of such a plan.
#[test]
fn an_error_is_told_as_one() {
    let words = "HEC-RAS 6.6 has ended with an error in p05";
    for (what, next) in [
        ("compute 05 04", "HEC-RAS 6.6, p04: Keeping the results"),
        (
            "prepare 05 04",
            "Keeping the files that HEC-RAS 6.6 made for p04",
        ),
        (
            "geometry 05 04",
            "Keeping the geometry tables that HEC-RAS 6.6 made for p04",
        ),
    ] {
        let model = |name: &str| match what.starts_with("geometry") {
            true => terrain_model(&format!("{name} {what}")),
            false => Model::new(&format!("{name} {what}")),
        };
        let (end, news) = ended(Work::start(model("error of").order(what), || ()));
        assert_eq!(end, Ok(()));
        let [mut before, after] = doing(&news);
        assert_eq!(before.pop().unwrap(), words);
        assert!(!before.concat().contains("Keeping"), "{before:?}");
        assert!(after.iter().all(|d| !d.contains("p05")), "{after:?}");

        let model = model("old error of");
        model.ended_at(what, "ended");
        let job = model.open().0.unwrap();
        assert_eq!(job.doing().text(), words);
        let (end, news) = model.finish(job);
        assert_eq!(end, Ok(()));
        let [before, after] = doing(&news);
        assert!(before.iter().all(|d| d == words), "{before:?}");
        assert_eq!(after.last().unwrap(), next);
        assert_eq!(model.records(), ["p05 failed", "p04 written"]);
    }
}

/// The Rust program refused the first plan, which waits for HEC-RAS then, and works on the next one.
#[test]
fn the_plan_that_the_rust_program_works_on() {
    let model = Model::new("rust second");
    let mut window = model.window("rust 05 07", "identified");
    fs::write(model.0.join("release"), "").unwrap();
    wait("the second one", || {
        let process = &read(&model.note())["process"];
        process["rust"] == "p07" && process["identity"].is_object()
    });
    window.kill().unwrap();
    window.wait().unwrap();
    let job = model.open().0.unwrap();
    assert_eq!(job.left(), ["p05", "p07"]);
    assert_eq!(job.doing().plan.as_deref(), Some("p07"));
    assert_eq!(job.doing().text(), "Rust program, p07: Pre-compute");
    model.go();
    assert_eq!(model.finish(job).0, Ok(()));
}

/// Two windows that are gone had a job each, and two new ones take them over.
#[test]
fn two_jobs_of_two_windows() {
    let model = Model::new("two jobs");
    model.ended_at("compute 07", "working");
    model.said("computing");
    model.ended_at("compute 12", "working");
    model.said("writing");
    let jobs = [(); 2].map(|()| model.open().0.unwrap());
    assert!(model.open().0.is_none());
    model.go();
    let mut plans = Vec::new();
    for job in jobs {
        let plan = job.left().remove(0);
        let stage = if plan == "p07" { COMPUTING } else { WRITING };
        assert_eq!(job.doing().text(), stage);
        let (end, news) = model.finish(job);
        assert_eq!(end, Ok(()));
        let [before, _] = doing(&news);
        let of_it = |d: &String| d == stage || d.contains(&format!("{plan}: Keeping"));
        assert!(before.iter().all(of_it), "{before:?}");
        assert!(news.contains(&Said::Ended(plan.clone(), None)), "{news:?}");
        plans.push(plan);
    }
    plans.sort();
    assert_eq!(plans, ["p07", "p12"]);
    assert_eq!(model.records(), ["p12 written", "p07 written"]);
    model.assert_clean("two jobs");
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
        if at == "extras" {
            // Another program had it open, so that it could only be copied.
            let [kept, copy] = [&model.folder("p07"), &model.copies()[0]].map(|d| d.join("M.dss"));
            fs::copy(kept, copy).unwrap();
        }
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
    // To open the project doesn't take as long as to read all of its results.
    assert_eq!(
        (runs[0].result_sha256, runs[0].result_hash_issue),
        (None, None)
    );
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
    wait("the copy and the note", || {
        model.open();
        model.copies().is_empty() && fs::read_dir(model.notes()).unwrap().count() == 0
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
        .args(["6.6", "compute", "07"]);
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
    let [run] = &runs[..] else { panic!("{runs:?}") };
    assert_eq!((&*run.plan, run.status()), ("p07", Status::Cancelled));
    model.assert_clean("stop");
}

/// Windows has given the number to another program: that one is neither shown nor stopped. The copy is
/// still in use here, so it isn't touched until it is free.
#[test]
fn a_number_that_windows_uses_again() {
    for (field, by) in [("created", 1), ("created", -1), ("pid", 0), ("program", 0)] {
        let model = Model::new(&format!("number {field} {by}"));
        model.ended_at("compute 07", "working");
        wait("HEC-RAS", || model.0.join("hec-ras.pid").exists());
        let script = model.script();
        change(&model.note(), |n| {
            let id = &mut n["process"]["identity"];
            id[field] = match field {
                "pid" => json!(std::process::id()),
                "program" => json!(std::env::current_exe().unwrap()),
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
        wait("the copy and the note", || {
            model.open();
            model.copies().is_empty() && fs::read_dir(model.notes()).unwrap().count() == 0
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
    assert!(recover(&away.project(), &model.notes(), true).is_none());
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

/// The record of the first plan can't be saved. The folder of the next one isn't of this job yet.
#[test]
fn a_record_that_cannot_be_saved_at_the_start() {
    let model = Model::new("no record");
    let mut window = model.window("compute 07 04", "noted");
    let noted = read(&model.note());
    let folder = |n: usize| PathBuf::from(noted["left"][n]["folder"].as_str().unwrap());
    let others = folder(1).join("of another window");
    fs::create_dir(folder(1)).unwrap();
    fs::write(&others, "").unwrap();
    // Folders can be made there, but no files in them.
    let made = folder(0).parent().unwrap().to_owned();
    rights(&made, &["/deny", "*S-1-1-0:(OI)(CI)(IO)(WD)"]);
    fs::write(model.0.join("release"), "").unwrap();
    window.wait().unwrap();
    rights(&made, &["/remove:d", "*S-1-1-0"]);
    assert!(others.exists());
    assert!(!folder(0).exists());
    model.assert_clean("no record");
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
    model.assert_results(&model.open().1, "p07", "plan 07\n");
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

/// Even a window that takes over must discard a preparation if the approved inputs changed.
#[test]
fn what_a_person_was_asked_about() {
    for taken_over in [true, false] {
        let model = Model::new("asked and gone");
        model.ended_at("asked 07", "identified");
        let program = model.script();
        let order = model.order("asked 07");
        let text = fs::read_to_string(&order.plans[0]).unwrap();
        fs::write(&order.plans[0], text.replace("g02", "g01")).unwrap();
        if taken_over {
            let job = model.open().0.expect("it goes on");
            model.go();
            assert_eq!(model.finish(job).0, Ok(()));
        } else {
            model.go();
            wait("the program", || !runs_on(&program));
        }
        let (job, runs) = model.open();
        assert!(job.is_none());
        let [run] = &runs[..] else { panic!("{runs:?}") };
        assert_eq!(
            (&*run.plan, run.status(), run.why()),
            ("p07", Status::Failed, Some(CHANGED))
        );
        assert!(
            made(&order.runs_dir, &order.plans[0]).is_empty(),
            "{taken_over}"
        );
        model.assert_clean("asked and gone");
    }
    let model = Model::new("asked");
    let order = model.order("asked 05 04");
    let (runs_dir, plans) = (order.runs_dir.clone(), order.plans.clone());
    let (end, news) = ended(Work::start(order, || ()));
    assert_eq!(end, Ok(()), "{news:?}");
    // The stand-in for HEC-RAS makes nothing of plan 05 and says so.
    let of = |s: &&Said| matches!(s, Said::Ended(p, Some(why)) if p == "p05" && why.contains("no files"));
    assert_eq!(news.iter().filter(of).count(), 1, "{news:?}");
    assert_eq!(made(&runs_dir, &plans[1]).len(), 1);
    model.assert_clean("asked");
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

/// The program made the files of 6.6 while no window was open, but the person had named another version.
#[test]
fn files_of_another_version_than_the_named_one() {
    let model = Model::new("rust named");
    model.ended_at("rust 07", "identified");
    change(&model.note(), |v| v["named"] = json!("7.0.2"));
    let program = model.script();
    model.go();
    wait("the program", || !runs_on(&program));
    let (job, runs) = model.open();
    assert!(job.is_none());
    let [run] = &runs[..] else { panic!("{runs:?}") };
    assert_eq!(run.status(), Status::Unknown);
    let order = model.order("rust 07");
    assert!(made(&order.runs_dir, &order.plans[0]).is_empty());
    model.assert_clean("rust named");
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

/// A plan that has ended while no window was open.
fn finished_alone(name: &str) -> Model {
    let model = Model::new(name);
    model.go();
    model.ended_at("compute 07", "ended");
    wait("the script", || !runs_on(&model.script()));
    model
}

fn junction(link: &Path, to: &Path) {
    let mut c = quiet(Path::new("cmd"));
    c.args(["/d", "/c", "mklink", "/J"]).arg(link).arg(to);
    assert!(c.stdout(Stdio::null()).status().unwrap().success());
}

/// The files in a folder and below, with what is in them. Links are not followed.
fn contents(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all = Vec::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            all.extend(contents(&entry.path()));
        } else if kind.is_file() {
            all.push((entry.path(), fs::read(entry.path()).unwrap()));
        }
    }
    all.sort();
    all
}

/// The files of the project, without what this program keeps there.
fn own_files(model: &Model) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all = contents(&model.0.join("model"));
    all.retain(|(p, _)| !p.to_str().unwrap().contains("fast-unsteady-runs"));
    all
}

/// A link in the copy has the name of a file that is to be kept.
#[test]
fn a_link_in_the_place_of_a_file() {
    let file_link = |link: &Path, to: &Path| std::os::windows::fs::symlink_file(to, link);
    for name in ["M.p07.hdf", "M.b07", "M.x02"] {
        for file in [false, true] {
            let model = finished_alone("link for a file");
            let source = model.copies()[0].join(name);
            let own = model.0.join("model").join(name);
            fs::copy(&source, &own).unwrap();
            let away = model.0.join("away");
            fs::rename(&source, &away).unwrap();
            if !file {
                junction(&source, own.parent().unwrap());
            } else if let Err(e) = file_link(&source, &own) {
                // Windows allows it to administrators, as on the computers that test this program.
                assert!(std::env::var_os("CI").is_none(), "{e}");
                continue;
            }
            let before = own_files(&model);
            let (_, runs) = model.open();
            assert!(own_files(&model) == before);
            let why = runs[0].why().unwrap();
            assert!(why.contains(&format!("{name} leads to another")), "{why}");
            // The real one is back.
            fs::remove_file(&source)
                .or_else(|_| fs::remove_dir(&source))
                .unwrap();
            fs::rename(&away, &source).unwrap();
            model.assert_results(&model.open().1, "p07", "plan 07\n");
            assert!(own_files(&model) == before);
            model.assert_clean(name);
        }
    }
}

/// Somebody moved the copy away, and a link into the project has its name.
#[test]
fn a_link_in_the_place_of_the_copy() {
    let model = finished_alone("link for the copy");
    let own = model.0.join("model");
    let copy = model.copies().remove(0);
    for name in ["M.p07.hdf", "M.b07", "M.x02", "M.dss"] {
        fs::copy(copy.join(name), own.join(name)).unwrap();
    }
    fs::rename(&copy, model.0.join("away")).unwrap();
    junction(&copy, &own);
    let before = own_files(&model);
    let (_, runs) = model.open();
    assert_eq!(own_files(&model), before);
    let why = runs[0].why().unwrap();
    assert!(why.contains("leads to another folder"), "{why}");
    // The real one is back.
    fs::remove_dir(&copy).unwrap();
    fs::rename(model.0.join("away"), &copy).unwrap();
    model.assert_results(&model.open().1, "p07", "plan 07\n");
    assert_eq!(own_files(&model), before);
    model.assert_clean("link for the copy");
}

/// One where a plan writes, and one that nobody knows.
#[test]
fn links_in_the_copy() {
    let model = Model::new("links in the copy");
    let own = model.0.join("model");
    fs::create_dir(own.join("out")).unwrap();
    fs::write(own.join("out").join("M.dss"), "mine").unwrap();
    let plan = fs::read_to_string(own.join("M.p07")).unwrap();
    fs::write(own.join("M.p07"), plan.replace("M.dss", r"out\M.dss")).unwrap();
    model.go();
    model.ended_at("compute 07", "ended");
    wait("the script", || !runs_on(&model.script()));
    let copy = model.copies().remove(0);
    let _ = fs::remove_dir_all(copy.join("out"));
    junction(&copy.join("out"), &own.join("out"));
    junction(&copy.join("back"), &own);
    fs::write(own.join("out").join("M.dss"), "mine, and newer").unwrap();
    let before = own_files(&model);
    let (_, runs) = model.open();
    assert_eq!(own_files(&model), before);
    assert_eq!(runs[0].status(), Status::Written, "{runs:?}");
    let lost = runs[0].not_kept.as_ref().expect("nobody says it");
    assert!(lost.contains("M.dss") && lost.contains("leads to another folder"));
    model.assert_copy_stays(&runs[0]);
}

/// The same where the Rust pre-compute program wrote.
#[test]
fn a_link_in_the_place_of_prepared_files() {
    for name in ["files", "copy"] {
        let model = Model::new(&format!("link for prepared files {name}"));
        model.ended_at("rust 04", "identified");
        let own = model.0.join("model");
        let copy = model.copies().remove(0);
        let files = copy.join("files");
        wait("the files", || {
            fs::read_dir(&files).is_ok_and(|f| f.count() == 3)
        });
        let (link, to) = match name {
            "copy" => (copy, own.join("elsewhere")),
            _ => (files.clone(), own.clone()),
        };
        let shown = if name == "copy" {
            to.join("files")
        } else {
            to.clone()
        };
        fs::create_dir_all(&shown).unwrap();
        for file in fs::read_dir(&files).unwrap().flatten() {
            fs::copy(file.path(), shown.join(file.file_name())).unwrap();
        }
        wait("the program", || {
            fs::rename(&link, model.0.join("away")).is_ok()
        });
        junction(&link, &to);
        let before = own_files(&model);
        wait("the end", || model.open().0.is_none());
        assert_eq!(own_files(&model), before, "{name}");
    }
}

/// A link has come into the project since the job began. Nothing goes where it leads.
#[test]
fn a_folder_of_the_project_leads_elsewhere_afterwards() {
    let runs = "model/fast-unsteady-runs";
    for n in 0..3 {
        let model = finished_alone(&format!("link in the project {n}"));
        let link = match n {
            0 => model.0.join(runs),
            1 => model.0.join(runs).join("hec-ras"),
            _ => model.folder("p07"),
        };
        let elsewhere = model.0.join("elsewhere");
        fs::rename(&link, &elsewhere).unwrap();
        junction(&link, &elsewhere);
        let before = contents(&elsewhere);
        let (_, runs) = model.open();
        assert!(contents(&elsewhere) == before, "{n}");
        let why = runs[0].why().unwrap();
        assert!(why.contains("leads to another folder"), "{why}");
        fs::remove_dir(&link).unwrap();
        fs::rename(&elsewhere, &link).unwrap();
        model.assert_results(&model.open().1, "p07", "plan 07\n");
        model.assert_clean("link in the project");
    }
    // Nor is a plan's folder removed there that HEC-RAS did not come to.
    let model = Model::new("link in the project, not begun");
    let mut window = model.window("compute 09 04", "working");
    let (link, elsewhere) = (model.0.join(runs), model.0.join("elsewhere"));
    fs::rename(&link, &elsewhere).unwrap();
    junction(&link, &elsewhere);
    let before = contents(&elsewhere);
    fs::write(model.0.join("release"), "").unwrap();
    window.wait().unwrap();
    assert!(contents(&elsewhere) == before);
}

/// Neither what looks like a part of a job, nor what another window made meanwhile.
#[test]
fn only_what_is_its_own_is_removed() {
    let model = finished_alone("others");
    let mut old = model.copies().remove(0).into_os_string();
    old.push("-old");
    let others = [PathBuf::from(old), model.notes().join("mine")];
    for dir in &others {
        fs::create_dir(dir).unwrap();
        fs::write(dir.join("mine.txt"), "mine").unwrap();
    }
    model.assert_results(&model.open().1, "p07", "plan 07\n");
    for dir in &others {
        assert!(dir.join("mine.txt").exists(), "{dir:?}");
    }
    let model = Model::new("same folder");
    let mut window = model.window("compute 07 04", "noted");
    let folder = read(&model.note())["left"][1]["folder"].clone();
    let folder = PathBuf::from(folder.as_str().unwrap());
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("M.p04.hdf"), crate::made_up::hdf("04", "ok")).unwrap();
    fs::write(model.0.join("release"), "").unwrap();
    window.wait().unwrap();
    assert_eq!(model.folders(), std::slice::from_ref(&folder));
    assert!(folder.join("M.p04.hdf").exists());
    model.assert_clean("same folder");
}

/// Opens a file as a program does that lets no other read it.
fn alone(p: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    let mut file = fs::File::options();
    file.read(true).share_mode(0).open(p).unwrap()
}

/// Opens a file as a program does that lets others read it, but neither replace nor move it.
fn for_reading(p: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    let mut file = fs::File::options();
    file.read(true).share_mode(1).open(p).unwrap()
}

fn rights(p: &Path, change: &[&str]) {
    let mut c = quiet(Path::new("icacls"));
    let c = c.arg(p).args(change).stdout(Stdio::null());
    assert!(c.status().unwrap().success());
}

/// Results that can't be taken now are neither lost nor called unusable.
#[test]
fn results_that_cannot_be_kept_yet() {
    for what in ["results", "a part", "plan", "denied", "words", "place"] {
        let model = finished_alone(&format!("held {what}"));
        let source = model.copies()[0].join("M.p07.hdf");
        let place = model.folder("p07").join("M.p07.hdf");
        let held = match what {
            "denied" => {
                rights(&source, &["/deny", "*S-1-1-0:(R)"]);
                None
            }
            "results" => Some(alone(&source)),
            "a part" => {
                // It can be opened, but not read.
                let file = fs::File::open(&source).unwrap();
                file.lock().unwrap();
                Some(file)
            }
            "plan" => Some(alone(&source.with_file_name("M.p07"))),
            "words" => Some(alone(&model.note().with_file_name("said"))),
            _ => {
                fs::create_dir(&place).unwrap();
                None
            }
        };
        let (job, runs) = model.open();
        assert!(job.is_none());
        assert_eq!(runs[0].status(), Status::Unknown);
        assert_eq!(runs[0].waits, what != "words", "{runs:?}");
        let why = runs[0].why().unwrap();
        let file = if what == "plan" {
            "M.p07:"
        } else {
            "M.p07.hdf:"
        };
        assert!(
            why.contains("HEC-RAS has finished") && why.contains(file) || what == "words",
            "{why}"
        );
        let copy = model.copies()[0].file_name().unwrap().to_owned();
        assert!(
            why.contains(copy.to_str().unwrap()) || what == "words",
            "{why}"
        );
        // Nor does a person's word cost them.
        runs[0].clone().settle(&model.notes());
        assert!(source.symlink_metadata().is_ok());
        drop(held);
        if what == "denied" {
            rights(&source, &["/remove:d", "*S-1-1-0"]);
        }
        let _ = fs::remove_dir(&place);
        model.assert_results(&model.open().1, "p07", "plan 07\n");
        model.assert_clean(what);
    }
}

fn assert_waits(model: &Model, run: &NativeRun) {
    // So nobody is asked whether it is still running.
    assert!(run.waits && !run.unresolved() && !run.other_window);
    let why = run.why().unwrap();
    let copy = model.copies()[0].file_name().unwrap().to_owned();
    for words in ["HEC-RAS has finished", "M.p07.hdf", copy.to_str().unwrap()] {
        assert!(why.contains(words), "{why}");
    }
    assert!(why.ends_with("Press F5 to try again."), "{why}");
}

/// They wait until they can be kept, whatever a person said about the run meanwhile.
#[test]
fn results_go_on_waiting() {
    // In this window, and in one with other settings, which knows nothing about the job.
    for notes in ["notes", "no notes"] {
        let model = finished_alone(&format!("waits, {notes}"));
        let held = alone(&model.copies()[0].join("M.p07.hdf"));
        let (_, runs) = model.open();
        assert_waits(&model, &runs[0]);
        let record = model.folder("p07").join("run.json");
        runs[0].clone().settle(&model.0.join(notes));
        let settled = read(&record);
        assert_eq!(settled["ended"] == true, notes == "no notes", "{settled}");
        for _ in 0..2 {
            let (job, runs) = model.open();
            assert!(job.is_none());
            assert_waits(&model, &runs[0]);
            let now = read(&record);
            if settled["ended"] == true {
                assert_eq!(now, settled);
            }
        }
        drop(held);
        // Trying takes time, so it is done only when a person opens or reloads the project.
        assert!(recover(&model.project(), &model.notes(), false).is_none());
        assert_waits(&model, &model.list()[0]);
        model.assert_results(&model.open().1, "p07", "plan 07\n");
        model.assert_clean(notes);
    }
}

/// The plan is computed again while older results wait. Those are kept too, but the plan has the newer ones.
#[test]
fn a_newer_run_beside_results_that_wait() {
    use std::os::windows::fs::OpenOptionsExt as _;
    // Moved, and copied because another program reads them.
    for read_by_another in [false, true] {
        let model = finished_alone(&format!("waits beside a newer one {read_by_another}"));
        let copy = model.copies().remove(0);
        let (source, waiting) = (copy.join("M.p07.hdf"), contents(&copy));
        let held = alone(&source);
        assert_waits(&model, &model.open().1[0]);
        let (end, _) = ended(Work::start(model.order("compute 07"), || ()));
        assert_eq!(end, Ok(()));
        // The newest is the first.
        let (_, runs) = model.open();
        let [newer, older] = &runs[..] else {
            panic!("{runs:?}")
        };
        assert_waits(&model, older);
        assert_eq!(newer.status(), Status::Written);
        let made = contents(&newer.folder);
        drop(held);
        assert!(contents(&copy) == waiting);
        // What deletes a file asks for more than this allows.
        let reads = fs::File::options().read(true).share_mode(1).open(&source);
        let reads = reads.unwrap();
        if !read_by_another {
            drop(reads);
            model.open();
        } else {
            model.open();
            drop(reads);
        }
        let (_, runs) = model.open();
        assert_eq!(model.records(), ["p07 written", "p07 written"]);
        assert_eq!(runs[0].folder, newer.folder);
        assert!(contents(&newer.folder) == made);
        let kept = fs::read(runs[1].output.as_ref().unwrap()).unwrap();
        assert!(waiting.contains(&(source, kept)));
        let project = Project::open(&model.project()).unwrap();
        let plan = project.plans.iter().find(|p| p.number == "p07").unwrap();
        assert_eq!(plan.native_results, newer.output);
        model.assert_clean("waits beside a newer one");
    }
}

/// A person doesn't want to wait for them any more. Also when the window is ended by force meanwhile.
#[test]
fn files_that_wait_are_left_where_they_are() {
    for at in ["", "written", "settled", "clearing", "cleared"] {
        let model = Model::new(&format!("left there {at}-"));
        fs::write(model.0.join("nobody"), "").unwrap();
        model.go();
        model.ended_at("compute 07 04", "ended");
        wait("the script", || !runs_on(&model.script()));
        let copy = model.copies().remove(0);
        let made = contents(&copy);
        let held = alone(&copy.join("M.p07.hdf"));
        let (_, runs) = model.open();
        assert_eq!(model.records(), ["p07 running", "p04 failed"]);
        assert_waits(&model, &runs[0]);
        if !at.is_empty() {
            model.ended_at("leave", at);
        }
        if at == "written" {
            // The record says so, but not yet the job.
            assert_waits(&model, &model.open().1[0]);
        }
        let left = runs[0].clone().leave(&model.notes());
        let whole = |run: &NativeRun| {
            let why = run.why().unwrap();
            assert!(why.contains(&*outside::shown(&copy)), "{why}");
            assert!(!run.unresolved() && !run.waits && run.output.is_none());
            // Not to be taken for one that HEC-RAS failed with.
            assert_eq!(read(&run.folder.join("run.json"))["left"], true);
        };
        whole(&left);
        // Nothing tries again, whether it could be kept or not.
        let began = Instant::now();
        for held in [Some(held), None] {
            let (job, runs) = model.open();
            assert!(job.is_none());
            whole(&runs[0]);
            let notes = fs::read_dir(model.notes()).unwrap().count();
            assert_eq!(notes, 0, "{at}");
            drop(held);
        }
        assert!(began.elapsed() < Duration::from_secs(2));
        assert_eq!(model.records(), ["p07 failed", "p04 failed"]);
        assert!(contents(&copy) == made, "{at}");
    }
    // They can be kept after all when the person's word was not noted to its end.
    let model = finished_alone("left and kept");
    let held = alone(&model.copies()[0].join("M.p07.hdf"));
    model.open();
    model.ended_at("leave", "written");
    drop(held);
    let (_, runs) = model.open();
    model.assert_results(&runs, "p07", "plan 07\n");
    assert_eq!(read(&runs[0].folder.join("run.json"))["left"], Value::Null);
    model.assert_clean("left and kept");
    // They could be kept before the person said so.
    let model = finished_alone("left too late");
    let held = alone(&model.copies()[0].join("M.p07.hdf"));
    let (_, runs) = model.open();
    drop(held);
    model.open();
    let kept = runs[0].clone().leave(&model.notes());
    assert_eq!(kept.status(), Status::Written);
    model.assert_results(&[kept], "p07", "plan 07\n");
    model.assert_clean("left too late");
}

/// The results were moved before the window was ended by force, and another program has them open since.
/// Nothing lies any more where they were made.
#[test]
fn results_that_were_moved_are_not_left() {
    for what in ["held", "free", "broken"] {
        let model = Model::new(&format!("moved and {what}"));
        model.go();
        model.ended_at("compute 07", "results");
        wait("the script", || !runs_on(&model.script()));
        let results = model.folder("p07").join("M.p07.hdf");
        let record = results.with_file_name("run.json");
        let held = alone(&results);
        let run = model.open().1.remove(0);
        let still = |run: &NativeRun| {
            assert!(run.waits && run.output.is_none(), "{run:?}");
            let why = run.why().unwrap();
            assert!(why.contains("could not be checked yet"), "{why}");
            let named = |folder: &Path| why.contains(folder.file_name().unwrap().to_str().unwrap());
            assert!(
                named(results.parent().unwrap()) && why.contains("M.p07.hdf"),
                "{why}"
            );
            assert!(!named(&model.copies()[0]), "{why}");
        };
        still(&run);
        if what == "held" {
            let noted = read(&record);
            still(&run.leave(&model.notes()));
            assert_eq!(read(&record), noted);
            drop(held);
            model.assert_results(&model.open().1, "p07", "plan 07\n");
        } else {
            drop(held);
            // They are not finished before somebody has looked at them.
            still(&model.list()[0]);
            if what == "broken" {
                fs::write(&results, "broken").unwrap();
                let run = run.leave(&model.notes());
                assert!(run.status() == Status::Failed && !run.left);
                let why = run.why().unwrap();
                assert!(why.contains("What was made cannot be used"), "{why}");
            } else {
                model.assert_results(&[run.leave(&model.notes())], "p07", "plan 07\n");
            }
        }
        model.assert_clean(what);
    }
}

/// HEC-RAS wrote more than the file that is in the way. What was moved by then lies elsewhere.
#[test]
fn a_run_that_is_left_names_each_place_of_its_files() {
    let model = finished_alone("left in two places");
    let copy = model.copies().remove(0);
    let held = alone(&copy.join("M.b07"));
    let run = model.open().1.remove(0);
    let [from, folder] = [&copy, &run.folder].map(|p| p.file_name().unwrap().to_str().unwrap());
    let (from, folder) = (from.to_owned(), folder.to_owned());
    let names = |run: &NativeRun| {
        let why = run.why().unwrap();
        let at = |what: &str| why.find(what).unwrap_or_else(|| panic!("{what}: {why}"));
        assert!(at("M.p07.hdf") < at(&from), "{why}");
        assert!(at(&from) < at("Other files"), "{why}");
        assert!(at("Other files") < why.rfind(&folder).unwrap(), "{why}");
    };
    assert!(run.waits && run.folder.join("M.dss").is_file());
    names(&run);
    let left = run.leave(&model.notes());
    assert!(left.left && !left.waits, "{left:?}");
    names(&left);
    drop(held);
    assert!(copy.join("M.p07.hdf").is_file());
}

/// The results could only be copied to their place. Another program reads them there, or holds those that
/// they were copied from, or those are gone.
#[test]
fn results_in_their_place_are_compared_with_what_was_made() {
    for what in ["reads them there", "holds the source", "removed it"] {
        let model = finished_alone(&format!("arrived, one {what}"));
        let source = model.copies()[0].join("M.p07.hdf");
        let reads = for_reading(&source);
        model.ended_at("open", "results");
        drop(reads);
        let place = model.folder("p07").join("M.p07.hdf");
        assert!(fs::read(&place).unwrap() == fs::read(&source).unwrap());
        let held = match what {
            "reads them there" => Some(for_reading(&place)),
            "holds the source" => Some(alone(&source)),
            _ => {
                fs::remove_file(&source).unwrap();
                None
            }
        };
        let (_, runs) = model.open();
        if what == "holds the source" {
            assert_waits(&model, &runs[0]);
        } else {
            model.assert_results(&runs, "p07", "plan 07\n");
        }
        drop(held);
        model.assert_results(&model.open().1, "p07", "plan 07\n");
        model.assert_clean(what);
    }
}

/// A whole file of another plan has the name of the results, and is just as long. Nothing is decided while
/// nobody can read what was made.
#[test]
fn a_file_of_another_plan_is_not_the_results() {
    for what in ["held", "gone", "gone, and without a time", "broken"] {
        let model = finished_alone(&format!("of another plan, {what}"));
        let source = model.copies()[0].join("M.p07.hdf");
        let place = model.folder("p07").join("M.p07.hdf");
        let (made, other) = (fs::read(&source).unwrap(), crate::made_up::hdf("04", "ok"));
        assert!(made.len() == other.len() && made != other);
        fs::write(&place, &other).unwrap();
        if what.ends_with("time") {
            // Before 1970 this program reads none.
            for file in [&source, &place] {
                let file = fs::File::options().write(true).open(file).unwrap();
                file.set_modified(UNIX_EPOCH - Duration::from_secs(9))
                    .unwrap();
            }
        }
        let held = alone(&source);
        let (_, runs) = model.open();
        assert_waits(&model, &runs[0]);
        assert!(runs[0].output.is_none() && runs[0].result_sha256.is_none());
        drop(held);
        assert!(fs::read(&source).unwrap() == made);
        assert!(fs::read(&place).unwrap() == other);
        match what {
            "held" => {
                model.assert_results(&model.open().1, "p07", "plan 07\n");
                assert!(fs::read(&place).unwrap() == made);
                model.assert_clean(what);
                continue;
            }
            "broken" => fs::write(&source, &made[..12]).unwrap(),
            _ => fs::remove_file(&source).unwrap(),
        }
        let (_, runs) = model.open();
        assert_eq!(runs[0].status(), Status::Failed);
        assert!(runs[0].output.is_none());
        let why = runs[0].why().unwrap();
        let says = match what {
            "broken" => "What was made cannot be used",
            _ => "nothing says that it is of this run",
        };
        assert!(why.contains(says), "{why}");
        assert!(fs::read(&place).unwrap() == other);
        model.assert_copy_stays(&runs[0]);
    }
}

/// The same with prepared files, which are in the list only as long as they wait.
#[test]
fn prepared_files_that_wait_stay_in_the_list() {
    let model = Model::new("prepared and held");
    model.go();
    model.ended_at("prepare 07", "results");
    wait("the script", || !runs_on(&model.script()));
    let held = alone(&model.folder("p07").join("M.p07.tmp.hdf"));
    assert!(model.open().1[0].waits);
    drop(held);
    assert!(recover(&model.project(), &model.notes(), false).is_none());
    let runs = model.list();
    assert!(runs.len() == 1 && runs[0].waits, "{runs:?}");
    assert!(model.open().1.is_empty());
    model.assert_clean("prepared and held");
}

/// An earlier version of this program finishes such a run too, and keeps what it doesn't know in the
/// record.
#[test]
fn a_run_that_ended_well_was_not_left() {
    let model = finished_alone("left and finished");
    let held = alone(&model.copies()[0].join("M.p07.hdf"));
    model.open();
    model.ended_at("leave", "written");
    drop(held);
    model.open();
    let record = model.folder("p07").join("run.json");
    change(&record, |r| r["left"] = true.into());
    let runs = model.list();
    model.assert_results(&runs, "p07", "plan 07\n");
    assert!(!runs[0].left);
}

/// The files are free again at the very moment in which another window looks after them.
#[test]
fn what_another_window_looks_after_is_not_left() {
    let model = finished_alone("left beside another window");
    let held = alone(&model.copies()[0].join("M.p07.hdf"));
    let run = model.open().1.remove(0);
    let record = model.folder("p07").join("run.json");
    let (note, noted) = (read(&model.note()), read(&record));
    let window = attempt::lock(model.note().parent().unwrap()).unwrap();
    drop(held);
    let run = run.leave(&model.notes());
    assert!(run.other_window && !run.left, "{run:?}");
    assert_eq!((read(&model.note()), read(&record)), (note, noted));
    drop(window);
    model.assert_results(&model.open().1, "p07", "plan 07\n");
    model.assert_clean("left beside another window");
}

/// A person's word that it is over, while something is in the way of results that nobody tried to keep.
#[test]
fn a_person_settles_a_run_that_has_results() {
    let model = finished_alone("settled with results");
    let held = alone(&model.copies()[0].join("M.p07.hdf"));
    let settled = model.list().remove(0).settle(&model.notes());
    assert_waits(&model, &settled);
    drop(held);
    model.assert_results(&model.open().1, "p07", "plan 07\n");
    model.assert_clean("settled with results");
}

/// The same in an ordinary run: another program has them for a moment, or for longer.
#[test]
fn results_in_use_when_hec_ras_is_done() {
    for brief in [true, false] {
        let model = Model::new(&format!("in use {brief}"));
        model.go();
        let mut window = model.window("compute 07", "ended");
        let source = model.copies()[0].join("M.p07.hdf");
        let held = alone(&source);
        fs::write(model.0.join("release"), "").unwrap();
        if brief {
            std::thread::sleep(Duration::from_millis(800));
        } else {
            window.wait().unwrap();
            assert!(source.exists());
            assert_eq!(model.records(), ["p07 running"]);
        }
        drop(held);
        window.wait().unwrap();
        if !brief {
            model.open();
        }
        assert_eq!(model.records(), ["p07 written"], "{brief}");
        model.assert_clean("in use");
        model.assert_results(&model.open().1, "p07", "plan 07\n");
    }
}

/// The same in the window that gave the order: HEC-RAS doesn't begin with the plan after it.
#[test]
fn results_that_cannot_be_kept_yet_in_the_same_window() {
    let model = Model::new("held here");
    let work = Work::start(model.order("compute 07 04"), || ());
    wait("HEC-RAS", || model.0.join("hec-ras.pid").exists());
    let place = model.folder("p07").join("M.p07.hdf");
    fs::create_dir(&place).unwrap();
    model.go();
    let (end, news) = ended(work);
    assert_eq!(end, Ok(()));
    let told = |plan: &str| {
        let of = |s: &&Said| matches!(s, Said::Ended(p, _) if p == plan);
        news.iter().find(of).cloned()
    };
    assert_eq!(told("p07"), None);
    let Some(Said::Ended(_, Some(why))) = told("p04") else {
        panic!("{news:?}")
    };
    assert!(why.contains("did not begin"), "{why}");
    fs::remove_dir(&place).unwrap();
    let (job, runs) = model.open();
    assert!(job.is_none() && runs.len() == 1, "{runs:?}");
    model.assert_results(&runs, "p07", "plan 07\n");
    model.assert_clean("held here");
}

/// What has the name of the results doesn't count unless it is the results.
#[test]
fn half_of_the_results_are_there() {
    for n in 0..3 {
        let model = finished_alone("torn");
        let whole = fs::read(model.copies()[0].join("M.p07.hdf")).unwrap();
        let kept = model.folder("p07").join("M.p07.hdf");
        let there = match n {
            0 => b"HALF".to_vec(),
            1 => whole[..whole.len() - 1].to_vec(),
            _ => crate::made_up::hdf("04", "ok"),
        };
        fs::write(&kept, there).unwrap();
        fs::write(kept.with_file_name("M.b07"), "HALF").unwrap();
        model.assert_results(&model.open().1, "p07", "plan 07\n");
        assert!(fs::read(&kept).unwrap() == whole, "{n}");
        let boundary = fs::read_to_string(kept.with_file_name("M.b07")).unwrap();
        assert_eq!(boundary, crate::made_up::boundary("07"));
        model.assert_clean("torn");
    }
    // Without a better one in the copy it is not the results either.
    let model = finished_alone("torn only");
    let source = model.copies()[0].join("M.p07.hdf");
    let whole = fs::read(&source).unwrap();
    fs::remove_file(source).unwrap();
    let kept = model.folder("p07").join("M.p07.hdf");
    fs::write(kept, &whole[..12]).unwrap();
    let (_, runs) = model.open();
    assert_eq!(runs[0].status(), Status::Failed);
    let why = runs[0].why().unwrap();
    assert!(why.contains("cannot be used"), "{why}");
    model.assert_copy_stays(&runs[0]);
    // A preparation that is no good would not even be in the list.
    let model = Model::new("torn preparation");
    model.go();
    model.ended_at("prepare 07", "ended");
    wait("the script", || !runs_on(&model.script()));
    let source = model.copies()[0].join("M.p07.tmp.hdf");
    let whole = fs::read(&source).unwrap();
    let kept = model.folder("p07").join("M.p07.tmp.hdf");
    fs::write(&kept, b"\x89HDF\r\n\x1a\n\0\0\0\0").unwrap();
    let listed = || Project::open(&model.project()).unwrap().hec_ras_runs;
    assert_eq!(listed()[0].status(), Status::Unknown);
    // As long as it says, and without the files that belong to it.
    fs::write(&kept, &whole).unwrap();
    assert_eq!(listed()[0].status(), Status::Unknown);
    fs::write(&kept, &whole[..12]).unwrap();
    assert!(model.open().1.is_empty());
    assert!(fs::read(&kept).unwrap() == whole);
    for file in ["M.b07", "M.x02"] {
        assert!(kept.with_file_name(file).exists());
    }
    model.assert_clean("torn preparation");
    // Nor does a record make it more.
    let model = Model::new("torn alone");
    model.ended_at("compute 07", "recorded");
    fs::write(model.folder("p07").join("M.p07.hdf"), "HALF").unwrap();
    let runs = Project::open(&model.project()).unwrap().hec_ras_runs;
    assert_eq!(runs[0].status(), Status::Unknown);
}

/// Whole results still count then. Without them nobody knows how the run ended.
#[test]
fn a_record_that_cannot_be_read() {
    let model = finished_alone("unreadable");
    model.assert_results(&model.open().1, "p07", "plan 07\n");
    let folder = model.folder("p07");
    for record in ["", "{", r#"{"schema": "of another program"}"#] {
        fs::write(folder.join("run.json"), record).unwrap();
        assert_eq!(model.list()[0].status(), Status::Written, "{record}");
    }
    let results = folder.join("M.p07.hdf");
    fs::write(&results, "broken").unwrap();
    let broken = model.list().remove(0);
    fs::remove_file(results).unwrap();
    for run in [broken, model.list().remove(0)] {
        let why = "The record of this run can't be read, so nobody knows how it ended.";
        assert_eq!((run.status(), run.why()), (Status::Unknown, Some(why)));
        // Nobody can say that it is over, and it keeps nothing from being started.
        assert!(!run.unresolved());
    }
}

/// The script doesn't wait for ever for a window. The next plan was not begun then.
#[test]
fn nobody_came_between_two_plans() {
    let model = Model::new("nobody");
    fs::write(model.0.join("nobody"), "").unwrap();
    model.go();
    model.ended_at("compute 07 04", "ended");
    wait("the script", || !runs_on(&model.script()));
    let (job, runs) = model.open();
    assert!(job.is_none() && runs.len() == 2);
    model.assert_results(&runs, "p07", "plan 07\n");
    assert_eq!(runs[1].status(), Status::Failed);
    assert!(runs[1].why().unwrap().contains("did not begin"), "{runs:?}");
    model.assert_clean("nobody");
}

/// The script never hears that it can go on.
#[test]
fn the_go_ahead_cannot_be_written() {
    let model = Model::new("go-ahead");
    let work = Work::start(model.order("compute 07 04"), || ());
    wait("HEC-RAS", || model.0.join("hec-ras.pid").exists());
    // Nobody can make new files there.
    rights(model.note().parent().unwrap(), &["/deny", "*S-1-1-0:(WD)"]);
    model.go();
    let (end, news) = ended(work);
    assert_eq!(end, Ok(()));
    assert!(news.contains(&Said::Ended("p07".into(), None)), "{news:?}");
    let Some(Said::Ended(plan, Some(why))) = news.last() else {
        panic!("{news:?}")
    };
    assert_eq!(plan, "p04");
    assert!(
        why.contains("did not begin") && why.contains("settings"),
        "{why}"
    );
    let (_, runs) = model.open();
    model.assert_results(&runs, "p07", "plan 07\n");
    model.assert_clean("go-ahead");
}

/// A plan's error is that plan's. Those after it were not begun, and say so.
#[test]
fn an_error_stays_with_its_plan() {
    let model = Model::new("error");
    let (end, news) = ended(Work::start(model.order("compute 09 04"), || ()));
    assert_eq!(end, Ok(()));
    let why = |news: &[Said], plan: &str| {
        let of = |s: &Said| match s {
            Said::Ended(p, why) if p == plan => Some(why.clone().unwrap_or_default()),
            _ => None,
        };
        news.iter()
            .find_map(of)
            .unwrap_or_else(|| panic!("{news:?}"))
    };
    assert!(why(&news, "p09").contains("out of memory"), "{news:?}");
    let next = why(&news, "p04");
    assert!(
        next.contains("did not begin") && !next.contains("memory"),
        "{next}"
    );
    model.assert_clean("error");
    // The same in a window that took it over from another one.
    let model = Model::new("error taken over");
    model.ended_at("rust 07 04", "identified");
    let job = model.open().0.unwrap();
    model.go();
    let (end, news) = ended(Work::resume(job, || ()));
    assert_eq!(end, Ok(()));
    let Said::Doing(first) = &news[0] else {
        panic!("{news:?}")
    };
    assert_eq!(first.text(), "Rust program, p07: Pre-compute");
    assert_eq!(why(&news, "p07"), "");
    assert!(why(&news, "p04").contains("did not begin"), "{news:?}");
    model.assert_clean("error taken over");
}

/// A person's word is written down as such, also for a job of this computer.
#[test]
fn a_person_settles_a_job_of_this_computer() {
    let model = Model::new("person here");
    model.ended_at("compute 07", "working");
    end(&model.script());
    let run = Project::open(&model.project())
        .unwrap()
        .hec_ras_runs
        .remove(0);
    let settled = run.settle(&model.notes());
    assert!(settled.why().unwrap().starts_with("You confirmed"));
    let record = read(&model.folder("p07").join("run.json"));
    assert!(record["settled_by_person_unix"].is_u64());
}

fn originals(model: &Model) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    use sha2::{Digest, Sha256};
    let mut before = std::collections::BTreeMap::new();
    let mut dirs = vec![model.0.join("model")];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.ends_with("fast-unsteady-runs") {
                continue;
            }
            if path.is_dir() {
                dirs.push(path.clone());
                before.insert(path, vec![]);
            } else {
                let hash = Sha256::digest(fs::read(&path).unwrap());
                before.insert(path, hash.to_vec());
            }
        }
    }
    before
}

fn terrain_model(name: &str) -> Model {
    let m = Model::new(name);
    let root = m.0.join("model");
    fs::create_dir(root.join("Terrain")).unwrap();
    fs::write(root.join("Terrain/t.tif"), "ground").unwrap();
    fs::write(root.join("cover.tif"), "cover").unwrap();
    fs::write(root.join("M.rasmap"),r#"<RASMapper><Layer Type="TerrainLayer" Filename="Terrain/t.tif"/><Layer Type="LandCover" Filename="cover.tif"/></RASMapper>"#).unwrap();
    fs::write(
        root.join("M.g02.hdf"),
        include_bytes!("../../tests/data/places-no-tables.hdf"),
    )
    .unwrap();
    fs::write(root.join("M.x02"), "HEC-RAS 6.6\nSection\n").unwrap();
    fs::write(root.join("M.c02"), "old").unwrap();
    // It has the name that this program gives the messages of HEC-RAS in the copy.
    fs::write(root.join("M.g02.messages.txt"), "of the person").unwrap();
    m
}

#[test]
fn geometry_once_for_two_plans() {
    let m = terrain_model("shared geometry");
    let before = originals(&m);
    let order = m.order("geometry 04 07");
    let plan = order.plans[1].clone();
    let dir = order.runs_dir.clone();
    assert!(
        GeometryFiles::new(&dir, &m.notes())
            .for_plan(&plan)
            .unwrap()
            .is_empty()
    );
    let work = Work::start(order, || ());
    let left = work.left.clone();
    let (end, _) = ended(work);
    assert_eq!(left, ["p04"]);
    end.unwrap();
    assert_eq!(m.records(), ["p04 written"]);
    let folder = m.folder("p04");
    let record = read(&folder.join("run.json"));
    assert_eq!(record["task"], "geometry");
    assert_eq!(record["hec_ras"], "6.6");
    assert_eq!(fs::read(folder.join("M.c02")).unwrap(), b"new");
    assert!(folder.join("M.x02").is_file());
    let files = GeometryFiles::new(&dir, &m.notes())
        .for_plan(&plan)
        .unwrap();
    assert_eq!(files.len(), 1);
    assert!(files[0].description.contains("6.6"));
    assert!(!files[0].changed);
    assert_eq!(files[0].path, folder.join("M.g02.hdf"));
    assert!(
        crate::tables::open(&files[0].path)
            .unwrap()
            .no_tables()
            .is_none()
    );
    assert!(
        files[0]
            .messages
            .as_deref()
            .unwrap()
            .contains("Warning in p04")
    );
    assert_eq!(before, originals(&m));
}

#[test]
fn geometry_refusal_and_box_keep_the_words() {
    for n in ["05", "08"] {
        let m = terrain_model(&format!("geometry {n}"));
        if n == "08" {
            fs::copy(
                m.project().with_extension("p04"),
                m.project().with_extension("p08"),
            )
            .unwrap();
        }
        let before = originals(&m);
        let (end, news) = ended(Work::start(m.order(&format!("geometry {n}")), || ()));
        end.unwrap();
        if n == "05" {
            assert!(m.list()[0].why().unwrap().contains("No boundary at A"));
        } else {
            assert!(news.iter().any(
                |s| matches!(s, Said::Doing(d) if d.asks() && d.what().contains("Which one?"))
            ));
            assert_eq!(m.records(), ["p08 written"]);
        }
        assert_eq!(before, originals(&m));
    }
}

#[test]
fn geometry_taken_over_stopped_or_changed() {
    for case in ["resume", "stop", "edit"] {
        let m = terrain_model(&format!("geometry {case}"));
        let before = originals(&m);
        m.ended_at("geometry 07", "working");
        wait("geometry", || m.0.join("hec-ras.pid").exists());
        let work = Work::resume(m.open().0.unwrap(), || ());
        let g = m.project().with_extension("g02");
        if case == "edit" {
            fs::write(&g, "Geom Title=Other\n").unwrap();
        }
        if case == "stop" {
            work.cancel()
        } else {
            m.go()
        }
        ended(work).0.unwrap();
        if case == "edit" {
            fs::write(g, "Geom Title=G\n").unwrap();
        }
        let expected = match case {
            "resume" => "p07 written",
            "stop" => "p07 cancelled",
            _ => "p07 failed",
        };
        assert_eq!(m.records(), [expected]);
        assert_eq!(before, originals(&m));
        m.assert_clean(case);
    }
}

/// It says its stage and what is in the way like the other tasks, computes nothing, and has no results.
#[test]
fn the_stage_of_the_geometry_step() {
    let m = terrain_model(&format!("stage of geometry {}", std::process::id()));
    m.ended_at("geometry 07", "working");
    // The stand-in says that too.
    m.said("computing");
    let job = m.open().0.unwrap();
    let stage = "HEC-RAS 6.6, p07: Geometry preprocessor";
    assert_eq!(job.doing().text(), stage);
    let mut work = Work::resume(job, || ());
    let mut news = Vec::new();
    // What is over at the first look is not told.
    wait("the first look", || {
        news.extend(work.news());
        // The first update is the saved stage, the next is from the running job.
        news.iter().filter(|s| matches!(s, Said::Doing(_))).count() >= 2
    });
    m.go();
    let (end, more) = ended(work);
    news.extend(more);
    assert_eq!(end, Ok(()));
    let mut told = doing(&news).concat();
    let kept = "Keeping the geometry tables that HEC-RAS 6.6 made for p07";
    assert_eq!(told.pop().unwrap(), kept);
    assert!(told.iter().all(|d| d == stage), "{told:?}");

    let m = terrain_model(&format!("stuck geometry {}", std::process::id()));
    m.ended_at("geometry 06", "working");
    m.said("quiet");
    let job = m.open().0.unwrap();
    let quiet =
        "HEC-RAS 6.6 is preprocessing the geometry of p06, but nothing has moved since 14:32";
    assert_eq!(job.doing().what(), quiet);
    let work = Work::resume(job, || ());
    work.cancel();
    let told = doing(&ended(work).1).concat();
    assert!(told.iter().all(|d| d.starts_with(quiet)), "{told:?}");
}

#[test]
fn geometry_cannot_write_the_project() {
    let m = terrain_model("geometry no writing");
    let order = m.order("geometry 04");
    fs::write(&order.runs_dir, "blocked").unwrap();
    let before = originals(&m);
    assert!(ended(Work::start(order, || ())).0.is_err());
    assert_eq!(before, originals(&m));
    assert_eq!(
        fs::read(m.order("geometry 04").runs_dir).unwrap(),
        b"blocked"
    );
}

#[test]
fn geometry_as_found_and_newer_text() {
    let m = terrain_model("as found");
    let order = m.order("geometry 04 07");
    let path = m.project().with_extension("g02.hdf");
    fs::write(&path, include_bytes!("../../tests/data/tables.hdf")).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    let before = originals(&m);
    let mut files = GeometryFiles::new(&order.runs_dir, &m.notes());
    for plan in &order.plans {
        let choices = files.for_plan(plan).unwrap();
        assert_eq!(choices.len(), 1);
        let f = &choices[0];
        assert_eq!(f.path, path);
        assert!(f.description.contains("newer (by date only)") && f.changed);
        assert!(f.version.is_some() && f.computed.is_some());
    }
    assert_eq!(before, originals(&m));
}

#[test]
fn geometry_rejects_bad_output() {
    for mode in ["omit x", "cut", "one line", "wrong", "old", "empty"] {
        let m = terrain_model(&format!("bad geometry {mode}"));
        fs::write(m.0.join("model/mode"), mode).unwrap();
        fs::write(
            m.project().with_extension("g02.hdf"),
            include_bytes!("../../tests/data/tables.hdf"),
        )
        .unwrap();
        let before = originals(&m);
        ended(Work::start(m.order("geometry 04"), || ())).0.unwrap();
        assert_eq!(m.records(), ["p04 failed"], "{mode}");
        let runs = m.list();
        let why = runs[0].why().unwrap();
        let file = if matches!(mode, "old" | "empty") {
            "M.g02.hdf"
        } else {
            "M.x02"
        };
        assert!(
            why.contains(file) && !why.contains(".hec-ras-copy"),
            "{mode}: {why}"
        );
        assert_eq!(before, originals(&m));
    }
}

#[test]
fn geometry_steady_is_refused_before_a_job_is_created() {
    let m = terrain_model("steady");
    fs::write(
        m.project().with_extension("p07"),
        "Geom File=g02\nFlow File=f01\n",
    )
    .unwrap();
    let result = ended(Work::start(m.order("geometry 04 07"), || ())).0;
    assert!(result.unwrap_err().contains("unsteady"));
    assert!(m.folders().is_empty());
}

fn set_time(path: &Path, time: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

#[test]
fn geometry_large_text_has_a_small_record_and_only_changes_on_new_content() {
    let m = terrain_model("large geometry");
    let order = m.order("geometry 04");
    let plan = order.plans[0].clone();
    let dir = order.runs_dir.clone();
    let g = plan.with_extension("g02");
    let mut data = b"Geom Title=G\n".to_vec();
    data.resize(5 * 1024 * 1024 - 1, b' ');
    data.push(b'\n');
    fs::write(&g, &data).unwrap();
    let date = g.metadata().unwrap().modified().unwrap();
    ended(Work::start(order, || ())).0.unwrap();
    assert_eq!(m.records(), ["p04 written"]);
    let record = m.folder("p04").join("run.json");
    let size = record.metadata().unwrap().len();
    assert!(size < 100_000, "run.json has {size} bytes");
    use sha2::{Digest, Sha256};
    let digest: [u8; 32] = Sha256::digest(&data).into();
    let inputs = &read(&record)["geometry"]["inputs"];
    assert_eq!(inputs["M.g02"]["sha256"], json!(digest));
    assert_eq!(inputs["M.prj"]["sha256"].as_array().unwrap().len(), 32);
    let changed = || {
        GeometryFiles::new(&dir, &m.notes())
            .for_plan(&plan)
            .unwrap()[0]
            .changed
    };
    let earlier = date - Duration::from_secs(2);
    set_time(&g, earlier);
    assert!(!changed());
    data[11] ^= 1;
    fs::write(&g, &data).unwrap();
    set_time(&g, date);
    assert!(!changed());
    set_time(&g, earlier);
    assert!(changed());
}

#[test]
fn geometry_selection_folds_windows_case() {
    let m = terrain_model("same geometry by case");
    let mut order = m.order("geometry 04 07");
    let first = order.plans[0].clone();
    order.plans[1] = first.with_file_name("m.p07");
    geometry::select(&mut order).unwrap();
    assert_eq!(order.plans, [first]);
}

#[test]
fn geometry_tracks_rasters_and_files_named_after_the_project() {
    let m = terrain_model("project namesakes");
    let order = m.order("geometry 04");
    let plan = order.plans[0].clone();
    let dir = order.runs_dir.clone();
    let root = plan.parent().unwrap();
    let files = [
        "Terrain/M.tif",
        "Terrain/M.hdf",
        "Terrain/M.vrt",
        "LandCover/M.hdf",
        "Projection/M.prj",
        "../M.hdf",
        "M.HdF",
        "M.tif",
        "M.TIFF",
        "m.VrT",
    ];
    for file in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "old").unwrap();
    }
    fs::write(
        root.join("M.g02"),
        "Geom Title=G\nPrior WS Filename=..\\M.hdf\n",
    )
    .unwrap();
    fs::write(root.join("M.extra.tif"), "sidecar").unwrap();
    ended(Work::start(order, || ())).0.unwrap();
    assert_eq!(m.records(), ["p04 written"]);
    let changed = || {
        GeometryFiles::new(&dir, &m.notes())
            .for_plan(&plan)
            .unwrap()[0]
            .changed
    };
    fs::write(root.join("M.extra.tif"), "rewritten").unwrap();
    assert!(!changed());
    let mut missed = Vec::new();
    for file in files {
        let path = root.join(file);
        let time = path.metadata().unwrap().modified().unwrap();
        fs::write(&path, "new data").unwrap();
        if !changed() {
            missed.push(file);
        }
        fs::write(&path, "old").unwrap();
        set_time(&path, time);
        assert!(!changed(), "{file}");
    }
    assert!(missed.is_empty(), "Missed changes to {missed:?}");
}

#[test]
fn geometry_inputs_and_project_file_are_independent() {
    let m = terrain_model("geometry inputs");
    let order = m.order("geometry 04");
    let plan = order.plans[0].clone();
    let dir = order.runs_dir.clone();
    let root = plan.parent().unwrap();
    for file in [
        "M.g03",
        "M.g03.hdf",
        "M.b04",
        "M.r04",
        "M.O04",
        "M.u01",
        "M.f09",
        "M.q03",
        "M.dss",
        "M.bco04",
        "M.p04.tmp.hdf",
        "M.p04.hdf",
        "run.log",
        "Map.dss",
    ] {
        fs::write(root.join(file), "old").unwrap();
    }
    fs::create_dir(root.join("Results")).unwrap();
    let excluded = [
        "M.u01.hdf",
        "M.F09.HDF",
        "M.q03.hdf",
        "Results\\PostProcessing.hdf",
        "M.rasmap",
        "M.rasmap.backup",
        "M.dsc",
        "M.p04.rst",
        "M.p04.blf",
        "M.g02.bak",
        "M.g03.tmp.hdf",
        "m.unlisted",
    ];
    for file in excluded {
        fs::write(root.join(file), "old").unwrap();
    }
    fs::write(root.join("M.rasmap"), b"<Map Name=\"R\xedo\"/>").unwrap();
    fs::write(root.join("cover.hdf"), "roughness").unwrap();
    fs::write(
        root.join("M.g02"),
        b"Geom Title=R\xedo\nPrior WS Filename=..\\prior.hdf\n",
    )
    .unwrap();
    fs::write(m.0.join("prior.hdf"), "prior").unwrap();
    let project = m.project();
    let base = fs::read_to_string(&project).unwrap();
    fs::write(&project, format!("{base}Current Plan=p04\n")).unwrap();
    ended(Work::start(order, || ())).0.unwrap();
    assert_eq!(m.records(), ["p04 written"]);
    let record = read(&m.folder("p04").join("run.json"));
    let inputs = record["geometry"]["inputs"].as_object().unwrap();
    for name in [
        "M.g02",
        "M.g02.hdf",
        "M.prj",
        "cover.tif",
        "cover.hdf",
        "Terrain\\t.tif",
    ] {
        assert!(inputs.contains_key(name), "{name}: {inputs:?}");
    }
    assert!(
        inputs
            .keys()
            .any(|p| Path::new(p).is_absolute() && p.ends_with("prior.hdf")),
        "{inputs:?}"
    );
    for file in excluded {
        assert!(!inputs.contains_key(file), "{file} should be excluded");
        fs::write(root.join(file), "rewritten").unwrap();
    }
    assert!(!inputs.contains_key("run.log") && !inputs.contains_key("Map.dss"));
    assert_eq!(inputs.len(), 7, "{inputs:?}");
    let list = || {
        GeometryFiles::new(&dir, &m.notes())
            .for_plan(&plan)
            .unwrap()
    };
    let date = project.metadata().unwrap().modified().unwrap();
    let earlier = date - Duration::from_secs(2);
    fs::write(&project, format!("{base}Current Plan=p07\n")).unwrap();
    set_time(&project, earlier);
    assert!(!list()[0].changed);
    fs::write(
        &project,
        format!("{}Current Plan=p04\n", base.replace("Title=T", "Title=U")),
    )
    .unwrap();
    set_time(&project, date);
    assert!(!list()[0].changed);
    set_time(&project, earlier);
    assert!(list()[0].changed);
    fs::write(&project, format!("{base}Current Plan=p04\n")).unwrap();
    assert!(!list()[0].changed);
    fs::write(&project, format!("{base}SI Units\n")).unwrap();
    assert!(list()[0].changed);
    fs::write(&project, base).unwrap();
    assert!(!list()[0].changed);
    let g = root.join("M.g02");
    let mut data = fs::read(&g).unwrap();
    let time = g.metadata().unwrap().modified().unwrap();
    data[11] ^= 1;
    fs::write(&g, &data).unwrap();
    set_time(&g, time - Duration::from_secs(2));
    assert!(list()[0].changed);
    data[11] ^= 1;
    fs::write(&g, &data).unwrap();
    assert!(!list()[0].changed);
    let cover = root.join("cover.hdf");
    let date = cover.metadata().unwrap().modified().unwrap();
    set_time(&cover, date - Duration::from_secs(2));
    assert!(list()[0].changed);
    set_time(&cover, date);
    assert!(!list()[0].changed);
    fs::write(&cover, "new").unwrap();
    set_time(&cover, date);
    assert!(list()[0].changed);
    fs::write(root.join("M.g02.hdf"), "broken").unwrap();
    let files = list();
    assert_eq!(files.len(), 2);
    assert!(files[0].attempt.is_some());
    assert!(files[1].description.contains("cannot be read"));
}

// Windows runners allow links. A local machine may need Developer Mode to make one.
fn file_link(target: &Path, link: &Path) -> bool {
    if let Err(e) = std::os::windows::fs::symlink_file(target, link) {
        assert!(
            std::env::var_os("CI").is_none() && e.raw_os_error() == Some(1314),
            "{e}"
        );
        return false;
    }
    true
}

#[test]
fn geometry_copy_checks_before_deleting_or_writing() {
    let m = terrain_model("check links");
    let plan = m.project().with_extension("p04");
    let copy = m.0.join("junction");
    let root = plan.parent().unwrap();
    junction(&copy, root);
    let before = originals(&m);
    assert!(geometry::Source::begin(&plan, &copy, &Default::default()).is_err());
    assert_eq!(before, originals(&m));
    assert!(geometry::check_parent(&copy, &copy.join("M.x02")).is_err());
    fs::remove_dir(&copy).unwrap();
    fs::create_dir(&copy).unwrap();
    junction(&copy.join("M.g02.hdf"), root);
    assert!(geometry::Source::begin(&plan, &copy, &Default::default()).is_err());
    fs::remove_dir(copy.join("M.g02.hdf")).unwrap();
    junction(&copy.join("M.c02"), root);
    assert!(geometry::Source::begin(&plan, &copy, &Default::default()).is_err());
    fs::remove_dir(copy.join("M.c02")).unwrap();
    junction(&copy.join("M.x02"), root);
    assert!(geometry::Source::begin(&plan, &copy, &Default::default()).is_err());
    fs::remove_dir(copy.join("M.x02")).unwrap();
    if file_link(&root.join("M.x02"), &copy.join("M.x02")) {
        assert!(geometry::Source::begin(&plan, &copy, &Default::default()).is_err());
    }
    assert_eq!(before, originals(&m));
}

#[test]
fn geometry_publish_checks_paths_and_can_retry() {
    let m = terrain_model("check publishing");
    let plan = m.project().with_extension("p04");
    let copy = m.0.join("copy");
    fs::create_dir(&copy).unwrap();
    let source = geometry::Source::begin(&plan, &copy, &Default::default()).unwrap();
    let to = m.0.join("a/b/kept");
    fs::create_dir_all(&to).unwrap();
    fs::write(
        copy.join("M.g02.hdf"),
        include_bytes!("../../tests/data/tables.hdf"),
    )
    .unwrap();
    fs::write(copy.join("M.x02"), "HEC-RAS 6.6\nSection\n").unwrap();
    let other = m.0.join("other");
    fs::create_dir(&other).unwrap();
    let mut extras = extras::Extras::new(&copy, Default::default());
    extras.messages.push("check this".into());
    let link = m.0.join("link");
    junction(&link, &copy);
    let linked = extras::Extras::new(&link, Default::default());
    assert!(matches!(
        source.publish(&plan, &to, &linked),
        Err(NotKept::NotYet(_))
    ));
    fs::remove_dir(&link).unwrap();
    let alias = m.0.join("a/b/alias");
    junction(&alias, &other);
    assert!(matches!(
        source.publish(&plan, &alias, &extras),
        Err(NotKept::NotYet(_))
    ));
    fs::remove_dir(&alias).unwrap();
    for p in [
        to.join("M.x02"),
        to.join("M.g02.hdf"),
        to.join(extras::MESSAGES),
        copy.join("M.g02.hdf.part"),
        copy.join("M.g02.messages.txt"),
    ] {
        // An earlier try can have written it.
        let _ = fs::remove_file(&p);
        junction(&p, &other);
        assert!(matches!(
            source.publish(&plan, &to, &extras),
            Err(NotKept::NotYet(why)) if why.contains("leads to another folder")
        ));
        fs::remove_dir(&p).unwrap();
    }
    assert!(contents(&other).is_empty());
    assert!(source.publish(&plan, &to, &extras).is_ok());
    assert_eq!(
        fs::read_to_string(to.join(extras::MESSAGES)).unwrap(),
        "check this"
    );
    assert!(!to.join("M.c02").exists());
    let made = copy.join("M.g02.hdf");
    let elsewhere = other.join("tables.hdf");
    fs::rename(&made, &elsewhere).unwrap();
    if file_link(&elsewhere, &made) {
        assert!(matches!(
            source.publish(&plan, &to, &extras),
            Err(NotKept::NotYet(why)) if why.contains("leads to another folder")
        ));
    }
}

#[test]
fn geometry_newest_first_and_no_link_out_of_the_record() {
    let m = terrain_model("newest");
    let dir = m.order("geometry 04").runs_dir;
    let plan = m.project().with_extension("p04");
    for n in ["04", "05"] {
        let mut o = m.order("geometry 04");
        if n == "05" {
            let next = plan.with_extension("p03");
            fs::copy(&plan, &next).unwrap();
            o.plans = vec![next];
        }
        ended(Work::start(o, || ())).0.unwrap();
    }
    let list = || {
        GeometryFiles::new(&dir, &m.notes())
            .for_plan(&plan)
            .unwrap()
    };
    let files = list();
    assert_eq!(files.len(), 2);
    assert!(files[0].path.starts_with(m.folder("p03")));
    let file = &files[0].path;
    let away = m.0.join("elsewhere.hdf");
    fs::rename(file, &away).unwrap();
    if file_link(&away, file) {
        assert_eq!(list().len(), 1);
        let project_file = plan.with_extension("g02.hdf");
        fs::remove_file(&project_file).unwrap();
        assert!(file_link(&away, &project_file));
        let choices = list();
        assert_eq!(choices.len(), 2);
        assert!(choices[1].description.contains("cannot be read"));
    }
}

#[test]
fn geometry_relative_plan() {
    let dir = Temporary::new(Path::new("."), "geometry-relative").unwrap();
    let plan = dir.0.join("Sample.p03");
    fs::write(&plan, "Geom File=g01\nFlow File=u01\n").unwrap();
    fs::write(
        plan.with_extension("g01.hdf"),
        include_bytes!("../../tests/data/tables.hdf"),
    )
    .unwrap();
    let choices = GeometryFiles::new(&dir.0.join("runs"), &dir.0)
        .for_plan(&plan)
        .unwrap();
    assert_eq!(choices.len(), 1);
    assert!(choices[0].description.contains("As found"));
}

#[test]
fn geometry_listing_hashes_once_after_cheap_checks() {
    let m = terrain_model("list changes");
    let order = m.order("geometry 04");
    let dir = order.runs_dir.clone();
    let plan = order.plans[0].clone();
    ended(Work::start(order, || ())).0.unwrap();
    let first = m.folder("p04");
    for i in 1..50 {
        let folder = first.with_file_name(format!("copy-{i}"));
        fs::create_dir(&folder).unwrap();
        for file in ["run.json", "M.g02.hdf"] {
            fs::hard_link(first.join(file), folder.join(file)).unwrap();
        }
    }
    let g = plan.with_extension("g02");
    let earlier = g.metadata().unwrap().modified().unwrap() - Duration::from_secs(2);
    let hashes = |changed| {
        geometry::HASHES.set(0);
        let files = GeometryFiles::new(&dir, &m.notes())
            .for_plan(&plan)
            .unwrap();
        assert_eq!(files.len(), 50);
        assert!(files.iter().all(|f| f.changed == changed));
        geometry::HASHES.get()
    };
    set_time(&g, earlier);
    let touched = hashes(false);
    fs::write(&g, "longer geometry").unwrap();
    let longer = hashes(true);
    fs::write(&g, "Geom Title=G\n").unwrap();
    set_time(&g, earlier);
    fs::write(g.with_file_name("cover.tif"), "changed").unwrap();
    assert_eq!((touched, longer, hashes(true)), (1, 0, 0));
}

#[test]
fn geometry_names_ignore_windows_case() {
    let m = terrain_model("case of geometry");
    let order = m.order("geometry 04");
    let dir = order.runs_dir.clone();
    let plan = order.plans[0].with_file_name("m.P04");
    ended(Work::start(order, || ())).0.unwrap();
    assert_eq!(
        GeometryFiles::new(&dir, &m.notes())
            .for_plan(&plan)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn geometry_a_blank_version_cannot_match() {
    let m = terrain_model("blank version");
    let x = m.project().with_extension("x02");
    fs::write(&x, "\nFirst\nSecond\n").unwrap();
    assert!(prepared::execution(&x, "").is_err());
}

#[test]
fn geometry_keeps_only_new_companions() {
    let m = terrain_model("old companion");
    let copy = m.0.join("copy");
    fs::create_dir(&copy).unwrap();
    let c = copy.join("M.c02");
    fs::write(&c, "old").unwrap();
    let date = c.metadata().unwrap().modified().unwrap();
    let plan = m.project().with_extension("p04");
    let source = geometry::Source::begin(&plan, &copy, &Default::default()).unwrap();
    assert_eq!(fs::read(&c).unwrap(), b"old");
    fs::write(
        copy.join("M.g02.hdf"),
        include_bytes!("../../tests/data/tables.hdf"),
    )
    .unwrap();
    fs::write(copy.join("M.x02"), "HEC-RAS 6.6\nSection\n").unwrap();
    let extras = extras::Extras::new(&copy, Default::default());
    for case in ["old", "date", "size"] {
        let to = m.0.join("a/b").join(case);
        fs::create_dir_all(&to).unwrap();
        if case == "date" {
            set_time(&c, date - Duration::from_secs(2));
        }
        if case == "size" {
            fs::write(&c, "longer").unwrap();
            set_time(&c, date);
        }
        source.publish(&plan, &to, &extras).unwrap();
        assert_eq!(to.join("M.c02").exists(), case != "old");
    }
}

fn missing_tables(label: &str, bytes: &[u8], reason: &str) {
    let m = terrain_model(label);
    let copy = m.0.join("copy");
    let to = m.0.join("a/b/kept");
    fs::create_dir(&copy).unwrap();
    fs::create_dir_all(&to).unwrap();
    let plan = m.project().with_extension("p04");
    let source = geometry::Source::begin(&plan, &copy, &Default::default()).unwrap();
    fs::write(copy.join("M.g02.hdf"), bytes).unwrap();
    fs::write(copy.join("M.x02"), "HEC-RAS 6.6\nSection\n").unwrap();
    let extras = extras::Extras::new(&copy, Default::default());
    let result = source.publish(&plan, &to, &extras);
    assert!(
        matches!(&result,Err(NotKept::Useless(why)) if why.contains(reason)),
        "{result:?}"
    );
}

#[test]
fn geometry_requires_cells_and_faces() {
    for key in ["Faces Area Elevation Info", "Cells Volume Elevation Values"] {
        let mut bytes = include_bytes!("../../tests/data/tables.hdf").to_vec();
        let i = bytes
            .windows(key.len())
            .position(|s| s == key.as_bytes())
            .unwrap();
        bytes[i + key.len() - 1] = b'x';
        missing_tables(key, &bytes, "Pool");
    }
}

#[test]
fn geometry_requires_section_tables_to_match() {
    missing_tables(
        "section count",
        include_bytes!("../../tests/data/short.hdf"),
        "1 tables for 2 cross sections",
    );
}

fn locked_geometry(file: &str) {
    let model = terrain_model(&format!("locked {file}"));
    model.go();
    model.ended_at("geometry 07", "ended");
    wait("the script", || !runs_on(&model.script()));
    let path = model.copies()[0].join(file);
    let held = File::open(&path).unwrap();
    held.lock().unwrap();
    let (job, runs) = model.open();
    assert!(job.is_none());
    assert!(runs[0].waits, "{:?}", runs[0].why());
    assert!(path.exists());
    drop(held);
    model.open();
    assert_eq!(model.records(), ["p07 written"]);
    assert!(model.folder("p07").join(file).is_file());
}

#[test]
fn geometry_retries_locked_tables() {
    locked_geometry("M.g02.hdf");
}
#[test]
fn geometry_retries_locked_execution() {
    locked_geometry("M.x02");
}

/// A geometry step that HEC-RAS has finished. Its window was ended by force at a step.
fn tables(what: &str, at: &str) -> Model {
    let model = terrain_model(&format!("tables, {what}"));
    model.go();
    model.ended_at("geometry 07", at);
    wait("the script", || !runs_on(&model.script()));
    model
}

/// How many files with tables the program offers that it made itself.
fn offered(model: &Model) -> usize {
    let order = model.order("geometry 07");
    let mut files = GeometryFiles::new(&order.runs_dir, &model.notes());
    files.for_plan(&order.plans[0]).unwrap().len()
}

/// Something else has the name of a file of the geometry step, or the file is there and can't be read.
#[test]
fn tables_wait_for_what_is_in_their_place() {
    for (what, file) in [
        ("other tables", "M.g02.hdf"),
        ("another execution file", "M.x02"),
        ("other messages", extras::MESSAGES),
        ("a folder", "M.g02.hdf"),
        ("held", "M.x02"),
    ] {
        for left in [true, false] {
            let model = tables(&format!("{what}, {left}"), "ended");
            let copy = model.copies().remove(0);
            let place = model.folder("p07").join(file);
            let mut held = None;
            match what {
                "a folder" => fs::create_dir(&place).unwrap(),
                "held" => {
                    fs::copy(copy.join(file), &place).unwrap();
                    held = Some(alone(&place));
                }
                _ => fs::write(&place, "of someone else").unwrap(),
            }
            let there = || match what {
                "a folder" => place.is_dir(),
                "held" => true,
                _ => fs::read(&place).unwrap() == b"of someone else",
            };
            for _ in 0..2 {
                let run = model.open().1.remove(0);
                let why = run.why().unwrap();
                assert!(run.waits && why.contains(&*outside::shown(&place)), "{why}");
                assert!(why.ends_with("Press F5 to try again."), "{why}");
                assert!(there() && offered(&model) == 0, "{what}");
            }
            if left {
                let run = model.list().remove(0).leave(&model.notes());
                assert_eq!(run.outcome(), Outcome::NotKept, "{what}: {run:?}");
                let why = run.why().unwrap();
                let own = why.split_once("has the same").map_or("", |(_, own)| own);
                assert!(!own.contains(file), "{why}");
                assert!(there() && copy.join("M.g02.hdf").is_file(), "{what}");
                drop(held);
                assert_eq!(model.open().1[0].outcome(), Outcome::NotKept);
                assert!(there() && offered(&model) == 0, "{what}");
                continue;
            }
            match what {
                "a folder" => fs::remove_dir(&place).unwrap(),
                "held" => drop(held),
                _ => fs::remove_file(&place).unwrap(),
            }
            assert!(model.open().1.is_empty(), "{what}");
            assert_eq!(
                (model.records(), offered(&model)),
                (vec!["p07 written".into()], 1)
            );
            assert!(place.is_file());
            model.assert_clean(what);
        }
    }
}

/// Only the note of the job says that all files of a geometry step are in their place.
#[test]
fn tables_count_when_all_of_them_have_arrived() {
    for what in ["as long and as old", "all, but not noted", "nothing"] {
        let model = tables(what, "ended");
        let copy = model.copies().remove(0);
        let folder = model.folder("p07");
        let source = copy.join("M.g02.hdf");
        let held = alone(&source);
        assert!(model.open().1[0].waits);
        drop(held);
        let place = folder.join("M.g02.hdf");
        match what {
            "as long and as old" => {
                let about = source.metadata().unwrap();
                fs::write(&place, vec![0; about.len() as usize]).unwrap();
                set_time(&place, about.modified().unwrap());
            }
            "nothing" => fs::remove_dir_all(&folder).unwrap(),
            _ => {
                for file in ["M.g02.hdf", "M.x02", "M.c02"] {
                    fs::copy(copy.join(file), folder.join(file)).unwrap();
                }
            }
        }
        let before = fs::read(&place).ok();
        fs::rename(&copy, model.0.join("elsewhere")).unwrap();
        let run = model.open().1.remove(0);
        assert_eq!(run.outcome(), Status::Failed.into(), "{what}");
        let why = run.why().unwrap();
        assert!(why.contains("not there any more"), "{why}");
        assert!(why.contains(&*outside::shown(&copy)), "{why}");
        assert!(!why.contains("is not in the copy"), "{why}");
        let named = why.contains(&*outside::shown(&folder)) && why.contains("M.g02.hdf");
        assert_eq!(named, what != "nothing", "{why}");
        assert!(fs::read(&place).ok() == before && offered(&model) == 0);
        // The folder of the run is made again with all that is known of it.
        assert!(read(&folder.join("run.json"))["geometry"].is_object());
        model.assert_clean(what);
    }
    // The copy stays as long as that can't be noted.
    let model = tables("no note", "ended");
    let held = for_reading(&model.note());
    model.open();
    assert!(model.copies()[0].join("M.g02.hdf").is_file());
    drop(held);
    assert!(model.open().1.is_empty());
    assert_eq!(
        (model.records(), offered(&model)),
        (vec!["p07 written".into()], 1)
    );
    model.assert_clean("no note");
    // From then on nobody needs the copy.
    for at in ["arrived", "written"] {
        for what in ["held", "gone", "read in its place"] {
            let model = tables(&format!("{at}, {what}"), at);
            let source = model.copies()[0].join("M.g02.hdf");
            let held = match what {
                "held" => Some(alone(&source)),
                "gone" => {
                    fs::remove_dir_all(&model.copies()[0]).unwrap();
                    None
                }
                _ => Some(for_reading(&model.folder("p07").join("M.g02.hdf"))),
            };
            assert!(model.open().1.is_empty());
            assert_eq!(
                (model.records(), offered(&model)),
                (vec!["p07 written".into()], 1)
            );
            drop(held);
            model.open();
            model.assert_clean(what);
        }
    }
}

/// Somebody takes the files away, or puts another one there, after they have arrived and before the program
/// has finished the run. The copy has them still.
fn went(what: &str, how: impl Fn(&Model, &Path)) {
    for at in ["arrived", "written"] {
        let model = tables(&format!("{what} after {at}"), at);
        let source = model.copies()[0].join("M.g02.hdf");
        let made = fs::read(&source).unwrap();
        let folder = model.folder("p07");
        let place = folder.join("M.g02.hdf");
        how(&model, &folder);
        let (_, runs) = model.open();
        if what == "replaced" {
            let why = runs[0].why().unwrap();
            assert!(
                runs[0].waits && why.contains(&*outside::shown(&place)),
                "{why}"
            );
            assert_eq!(fs::read(&place).unwrap(), b"twelve bytes");
            assert!(fs::read(&source).unwrap() == made && offered(&model) == 0);
            if at == "written" {
                let run = model.list().remove(0).leave(&model.notes());
                assert_eq!(run.outcome(), Outcome::NotKept, "{run:?}");
                assert!(model.open().1[0].left && offered(&model) == 0);
                assert_eq!(fs::read(&place).unwrap(), b"twelve bytes");
                assert!(fs::read(&source).unwrap() == made);
                continue;
            }
            fs::remove_file(&place).unwrap();
            model.open();
        }
        assert!(fs::read(&place).is_ok_and(|now| now == made), "{at}");
        assert!(folder.join("M.x02").is_file(), "{at}");
        assert_eq!(
            (model.records(), offered(&model)),
            (vec!["p07 written".into()], 1)
        );
        model.assert_clean(at);
    }
}

#[test]
fn tables_that_went_come_again() {
    went("removed", |_, folder| {
        fs::remove_file(folder.join("M.g02.hdf")).unwrap();
    });
}

#[test]
fn tables_that_were_replaced_are_in_the_way() {
    went("replaced", |_, folder| {
        fs::write(folder.join("M.g02.hdf"), "twelve bytes").unwrap();
    });
}

#[test]
fn tables_come_again_with_their_folder() {
    went("folder moved", |model, folder| {
        fs::rename(folder, model.0.join("elsewhere")).unwrap();
    });
}

#[test]
fn tables_come_again_into_an_empty_folder() {
    went("folder empty", |model, folder| {
        fs::rename(folder, model.0.join("elsewhere")).unwrap();
        fs::create_dir(folder).unwrap();
    });
}

/// Without the copy nobody can bring it again.
#[test]
fn tables_without_their_execution_file_do_not_count() {
    for at in ["arrived", "written"] {
        let model = tables(&format!("no execution file after {at}"), at);
        fs::remove_file(model.folder("p07").join("M.x02")).unwrap();
        fs::remove_dir_all(&model.copies()[0]).unwrap();
        let (_, runs) = model.open();
        assert_eq!(
            (model.records(), offered(&model)),
            (vec!["p07 failed".into()], 0)
        );
        let why = runs[0].why().unwrap();
        assert!(why.contains("not there any more"), "{why}");
        assert!(model.folder("p07").join("M.g02.hdf").is_file());
        model.assert_clean(at);
    }
}

/// A note from before there was a list of the files that have arrived is read all the same.
fn noted_earlier(what: &str, steps: [&str; 2]) {
    for at in steps {
        let model = terrain_model(&format!("noted earlier, {what}, {at}"));
        model.go();
        model.ended_at(what, at);
        wait("the script", || !runs_on(&model.script()));
        change(&model.note(), without_the_list);
        assert!(model.open().0.is_none());
        assert_eq!(model.records(), ["p07 written"], "{at}");
        model.assert_clean(at);
    }
}

fn without_the_list(job: &mut Value) {
    job["left"][0].as_object_mut().unwrap().remove("arrived");
}

#[test]
fn a_geometry_step_noted_earlier() {
    noted_earlier("geometry 07", ["ended", "arrived"]);
}

/// Without a list of files there is no step "arrived".
#[test]
fn a_prepared_plan_noted_earlier() {
    noted_earlier("prepare 07", ["ended", "written"]);
}

#[test]
fn a_computed_plan_noted_earlier() {
    noted_earlier("compute 07", ["ended", "written"]);
}

/// Without the list nobody knows that the files there are the right ones, also when the record says that the run is done.
#[test]
fn an_earlier_note_does_not_speak_for_other_tables() {
    let model = tables("noted earlier", "written");
    assert_eq!(model.records(), ["p07 written"]);
    let source = model.copies()[0].join("M.g02.hdf");
    let made = fs::read(&source).unwrap();
    let place = model.folder("p07").join("M.g02.hdf");
    fs::write(&place, "twelve bytes").unwrap();
    change(&model.note(), without_the_list);
    let (_, runs) = model.open();
    assert_eq!(offered(&model), 0);
    assert!(runs[0].waits, "{runs:?}");
    assert_eq!(fs::read(&place).unwrap(), b"twelve bytes");
    assert!(fs::read(&source).unwrap() == made);
}

/// The file that was in the way is gone and the right one is back, but the person decided first.
#[test]
fn tables_that_are_all_back_are_left_too() {
    let model = tables("all back", "arrived");
    let copy = model.copies().remove(0);
    let (place, aside) = (model.folder("p07").join("M.x02"), model.0.join("aside"));
    fs::rename(&place, &aside).unwrap();
    fs::write(&place, "of someone else").unwrap();
    let run = model.open().1.remove(0);
    assert!(run.waits);
    fs::remove_file(&place).unwrap();
    fs::rename(&aside, &place).unwrap();
    let before = contents(&copy);
    let run = run.leave(&model.notes());
    assert_eq!(run.outcome(), Outcome::NotKept, "{run:?}");
    let why = run.why().unwrap();
    assert!(
        why.contains("has the same M.x02, M.c02, M.g02.hdf"),
        "{why}"
    );
    assert_eq!(model.open().1[0].outcome(), Outcome::NotKept);
    assert!(contents(&copy) == before && offered(&model) == 0);
    assert!(fs::read_dir(model.notes()).unwrap().next().is_none());
}

/// A file is gone from the copy, and nobody knows whether HEC-RAS ever wrote it.
#[test]
fn a_file_that_is_not_in_the_copy() {
    let model = tables("one file is gone", "ended");
    fs::remove_file(model.copies()[0].join("M.x02")).unwrap();
    let run = model.open().1.remove(0);
    assert_eq!(run.outcome(), Status::Failed.into());
    let why = run.why().unwrap();
    assert!(
        why.starts_with("M.x02 is not in the copy of the project that HEC-RAS worked in."),
        "{why}"
    );
}

/// The record can say that a run is done while the note of its job still has it waiting.
#[test]
fn what_waits_is_in_the_list_whatever_the_record_says() {
    let model = tables("record", "ended");
    let held = alone(&model.copies()[0].join("M.g02.hdf"));
    assert!(model.open().1[0].waits);
    fs::copy(
        model.copies()[0].join("M.x02"),
        model.folder("p07").join("M.g02.hdf"),
    )
    .unwrap();
    change(&model.folder("p07").join("run.json"), |r| {
        (r["status"], r["ended"]) = (json!("written"), json!(true));
    });
    assert!(model.list()[0].waits);
    assert_eq!(offered(&model), 0);
    drop(held);
    // The same when the window is ended between the record and the note.
    for (task, file) in [("prepare 07", "M.p07.tmp.hdf"), ("compute 07", "M.p07.hdf")] {
        let model = Model::new(&format!("done and waits, {task}"));
        model.go();
        model.ended_at(task, "written");
        wait("the script", || !runs_on(&model.script()));
        assert_eq!(model.records(), ["p07 written"]);
        let held = alone(&model.folder("p07").join(file));
        for run in [model.open().1, model.list()] {
            assert_eq!(run.len(), 1, "{task}");
            assert!(run[0].waits && run[0].output.is_none(), "{run:?}");
        }
        drop(held);
        let (_, runs) = model.open();
        if task == "compute 07" {
            model.assert_results(&runs, "p07", "plan 07\n");
        } else {
            assert!(runs.is_empty());
        }
        model.assert_clean(task);
    }
}

/// A person can always end the waiting of a geometry step. What is said of its files is true.
#[test]
fn tables_are_left_whatever_is_in_the_way() {
    for what in ["messages", "a file of someone else", "the copy is gone"] {
        let model = tables(&format!("left, {what}"), "ended");
        let copy = model.copies().remove(0);
        let folder = model.folder("p07");
        let made = contents(&copy);
        let mut held = None;
        if what == "messages" {
            fs::create_dir(folder.join(extras::MESSAGES)).unwrap();
        } else {
            fs::write(folder.join("private.txt"), "private").unwrap();
            held = Some(alone(&copy.join("M.g02.hdf")));
        }
        let run = model.open().1.remove(0);
        assert!(run.waits);
        let why = run.why().unwrap();
        assert!(why.contains(&*outside::shown(&copy)), "{why}");
        if what == "the copy is gone" {
            drop(held.take());
            fs::remove_dir_all(&copy).unwrap();
            fs::write(folder.join("M.x02"), "HEC-RAS 6.6\n").unwrap();
        }
        let run = run.leave(&model.notes());
        assert_eq!(run.outcome(), Outcome::NotKept, "{what}: {run:?}");
        let why = run.why().unwrap();
        let (copied, in_folder) = why.split_once(&*outside::shown(&copy)).expect(why);
        assert!(copied.starts_with("HEC-RAS has finished"), "{why}");
        let (in_copy, in_folder) = match in_folder.split_once(&*outside::shown(&folder)) {
            Some(both) => both,
            None => (in_folder, ""),
        };
        let named = |text: &str| {
            let all = [
                "M.x02",
                "M.c02",
                "M.g02.hdf",
                "M.g02.messages.txt",
                "private",
            ];
            all.map(|file| text.contains(file))
        };
        let (wanted, delete) = match what {
            "messages" => ([[true; 4].as_slice(), &[false]].concat(), true),
            "a file of someone else" => (vec![true, true, true, false, false], true),
            _ => (vec![false; 5], false),
        };
        assert_eq!(named(in_copy).to_vec(), wanted, "{why}");
        assert_eq!(in_copy.contains("Delete that folder"), delete, "{why}");
        let wanted = match what {
            "messages" => [true, true, true, false, false],
            "a file of someone else" => [false; 5],
            _ => [true, false, false, false, false],
        };
        assert_eq!(named(in_folder), wanted, "{why}");
        drop(held);
        assert_eq!(model.open().1[0].outcome(), Outcome::NotKept);
        assert_eq!(offered(&model), 0);
        if delete {
            let there = contents(&copy);
            assert!(made.iter().all(|file| there.contains(file)));
        }
        assert!(fs::read_dir(model.notes()).unwrap().next().is_none());
    }
}

/// The folder of the run is gone when a person leaves its files.
#[test]
fn a_run_without_its_folder_can_be_left() {
    for (what, file) in [("geometry 07", "M.g02.hdf"), ("compute 07", "M.p07.hdf")] {
        let model = terrain_model(&format!("left without a folder, {what}"));
        model.go();
        model.ended_at(what, "ended");
        wait("the script", || !runs_on(&model.script()));
        let copy = model.copies().remove(0);
        let folder = model.folder("p07");
        let held = alone(&copy.join(file));
        let run = model.open().1.remove(0);
        assert!(run.waits);
        drop(held);
        // The drive with the project is away.
        let (project, away) = (model.0.join("model"), model.0.join("away"));
        fs::rename(&project, &away).unwrap();
        let run = run.leave(&model.notes());
        assert!(run.waits && !run.left, "{run:?}");
        let why = run.unsaved.as_deref().unwrap();
        assert!(why.contains("Nothing was decided"), "{why}");
        assert!(why.contains(&*outside::shown(&project)), "{why}");
        assert!(!project.exists());
        fs::rename(&away, &project).unwrap();
        fs::rename(&folder, model.0.join("elsewhere")).unwrap();
        // It can't be made again as long as something has its name.
        fs::write(&folder, "").unwrap();
        let run = run.leave(&model.notes());
        assert!(run.waits && !run.left, "{run:?}");
        let why = run.unsaved.as_deref().unwrap();
        assert!(why.contains("Nothing was decided"), "{why}");
        assert!(why.contains(&*outside::shown(&folder)), "{why}");
        fs::remove_file(&folder).unwrap();
        let before = contents(&copy);
        let run = run.leave(&model.notes());
        assert_eq!(run.outcome(), Outcome::NotKept, "{run:?}");
        assert_eq!(read(&folder.join("run.json"))["left"], true);
        let run = model.open().1.remove(0);
        assert_eq!(run.outcome(), Outcome::NotKept);
        assert!(contents(&copy) == before && !folder.join(file).exists());
    }
}

/// Another program can have put a file there since somebody looked. The path can be a long one.
#[test]
fn a_file_is_moved_only_to_a_name_that_is_free() {
    let model = Model::new("a free name");
    let dir = model.0.join("a".repeat(120)).join("b".repeat(120));
    fs::create_dir_all(&dir).unwrap();
    let (from, to) = (dir.join("from"), dir.join("to"));
    fs::write(&from, "new").unwrap();
    fs::write(&to, "of someone else").unwrap();
    assert!(attempt::move_new(&from, &to).is_err());
    assert_eq!(fs::read(&to).unwrap(), b"of someone else");
    assert_eq!(fs::read(&from).unwrap(), b"new");
    fs::remove_file(&to).unwrap();
    attempt::move_new(&from, &to).unwrap();
    assert!(fs::read(&to).unwrap() == b"new" && !from.exists());
}

#[test]
fn old_commander_before_copy() {
    let model = Model::new("old commander");
    let mut order = model.order("geometry 04");
    let old = model.0.join("old-python.exe");
    fs::copy(stand_in(), &old).unwrap();
    order.hec_ras.as_mut().unwrap().python = old;
    let (end, news) = ended(Work::start(order, || ()));
    assert!(
        !news
            .iter()
            .any(|s| matches!(s,Said::Doing(d) if d.text().contains("Copying"))),
        "{news:?}"
    );
    assert!(end.unwrap_err().contains("0.96.2"));
}

fn edit_first_plan(name: &str, plans: &str) -> (Result<(), String>, Vec<Said>) {
    let model = Model::new(name);
    let order = model.order(plans);
    let first = order.plans[0].clone();
    let mut work = Work::start(order, || ());
    wait("second plan", || {
        work.news()
            .iter()
            .any(|s| matches!(s,Said::Doing(d) if d.plan.as_deref()==Some("p07")))
    });
    fs::write(first, "Plan Title=Changed\n").unwrap();
    model.go();
    ended(work)
}

#[test]
fn an_edit_of_the_first_plan_stops_the_fallback_if_it_still_needs_preparation() {
    let (end, _) = edit_first_plan("left for later", "asked 05 04 07");
    assert_eq!(end, Err(CHANGED.into()));
}

#[test]
fn an_edit_of_a_prepared_plan_does_not_stop_the_fallback() {
    let (end, news) = edit_first_plan("already prepared", "asked 04 07 05");
    assert_eq!(end, Ok(()), "{news:?}");
    assert!(
        news.iter()
            .any(|s| matches!(s,Said::Ended(p,Some(why)) if p=="p05" && why.contains("no files"))),
        "{news:?}"
    );
}

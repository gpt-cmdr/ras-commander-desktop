//! Engine runs against `examples/fake_engine.rs`, which `cargo test` builds.

use ras_gui_core::engine::{
    Assessment, Choice, Description, Early, Engine, Event, LOG_LINES, OptIn, Record, Request,
    Running, Solver, Status, Version, history, run,
};
use ras_gui_core::native::made;
use ras_gui_core::native::{CHANGED, HecRas, NativeRun, Order, Release, Said, Task, Texts, Work};
use ras_gui_core::progress::Standing;
use ras_gui_core::project::{Companions, Project};
use ras_gui_core::refusals;
use ras_gui_core::stage::contents;
use sha2::{Digest, Sha256};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn fake() -> PathBuf {
    let deps = std::env::current_exe().unwrap();
    let dir = deps.parent().unwrap().parent().unwrap().join("examples");
    dir.join(format!("fake_engine{}", std::env::consts::EXE_SUFFIX))
}

fn request(test: &str, mode: &str) -> Request {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("M.p03.tmp.hdf");
    std::fs::write(&input, mode).unwrap();
    Request {
        engine: Engine::new(fake()),
        input,
        companions: Companions::default(),
        runs_dir: dir.join("runs"),
        notes: dir.join("notes"),
        plan: "p03".into(),
        choice: Choice {
            solver: Solver::Faer,
            version: None,
            opt_in: OptIn::default(),
            follow_ras: false,
        },
        threads: 1,
        progress: false,
        reports: None,
        looked_at: None,
        approved: None,
    }
}

fn assess(req: &Request, about: &Description, solver: Solver) -> Assessment {
    let none = OptIn::default();
    let answer = req
        .engine
        .assess_solver(&req.input, about, solver, None, &none, &|| true);
    answer.unwrap()
}

fn go(test: &str, mode: &str) -> Record {
    run(&request(test, mode), &AtomicBool::new(false), |_| {})
}

#[test]
fn a_finished_run_has_a_named_output_and_a_record() {
    let req = request("ok", "ok");
    let never = AtomicBool::new(false);
    let first = run(&req, &never, |_| {});
    let second = run(&req, &never, |_| {});
    assert_eq!(first.status, Status::Written);
    let out = first.output.clone().unwrap();
    assert_eq!(out.file_name().unwrap(), "M.p03.hdf");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "results");
    assert!(!first.folder.join("results.partial").exists());
    assert_ne!(first.folder, second.folder, "a run never reuses a folder");
    let runs = history(&req.runs_dir);
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().all(|r| r.output.is_some()));
    assert_eq!(runs[0].report["engine_report"]["solver"], "faer");
    assert_eq!(
        runs[0].result_sha256,
        Some(Sha256::digest(b"results").into())
    );
    assert_eq!(std::fs::read_to_string(&req.input).unwrap(), "ok");
}

/// Another plan was computed after this one. Returns what its file says.
fn shares_its_geometry(req: &mut Request) -> &'static str {
    let dir = req.input.parent().unwrap().to_owned();
    let boundary =
        "HEC-RAS 6.6\r\nProject Title, Plan Title and Plan ShortID\r\nA\r\nB\r\nMine  \r\n";
    let execution = "HEC-RAS 6.6\r\nSection - Arrays Sizes\r\nAnother plan   \r\n 1 2\r\n";
    req.companions = Companions {
        boundary: dir.join("M.b03"),
        execution: dir.join("M.x01"),
    };
    std::fs::write(&req.companions.boundary, boundary).unwrap();
    std::fs::write(&req.companions.execution, execution).unwrap();
    execution
}

/// HEC-RAS keeps one `.x##` per geometry, for the plan it computed last. The engine refuses it for
/// another plan, so that run reads a copy which names its own plan.
#[test]
fn a_plan_that_shares_its_geometry_gets_its_own_execution_file() {
    let mut req = request("shared", "ok");
    let execution = shares_its_geometry(&mut req);
    let r = run(&req, &AtomicBool::new(false), |_| {});
    assert_eq!(r.status, Status::Written);
    assert_eq!(r.input, req.input);
    let read = PathBuf::from(&r.arguments[1]);
    assert_eq!(read, r.folder.join("input").join("M.p03.tmp.hdf"));
    assert!(r.prepared.unwrap().contains("M.x01"));
    assert!(!r.folder.join("input").exists(), "the copies are not kept");
    assert_eq!(std::fs::read_to_string(&req.input).unwrap(), "ok");
    let kept = std::fs::read_to_string(&req.companions.execution).unwrap();
    assert_eq!(kept, execution, "the project's own file was changed");
}

#[test]
fn a_refusal_is_not_a_failure() {
    let r = go("refuse", "refuse");
    assert_eq!(r.status, Status::Refused);
    let why = "A structure in this plan breaches.";
    assert_eq!(r.message.as_deref(), Some(why));
    assert_eq!(r.refusals()[0].key, "plan.breach");
    assert!(r.output.is_none());
}

#[test]
fn a_crash_leaves_no_results_file() {
    let r = go("crash", "crash");
    assert_eq!(r.status, Status::Failed);
    assert_eq!(r.message.as_deref(), Some("engine says hello"));
    let files: Vec<_> = std::fs::read_dir(&r.folder)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(
        files.iter().all(|f| f == "run.json" || f == "engine.log"),
        "{files:?}"
    );
}

/// Nobody asks for what the engine says meanwhile, as when the window is minimized.
#[test]
fn a_long_log_is_whole_on_disk_and_only_its_end_is_kept_in_memory() {
    let mut running = Running::start(request("talk", "talk"), || {});
    let start = Instant::now();
    let r = loop {
        if let Some(r) = running.finished() {
            break r;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "never ended");
        std::thread::sleep(Duration::from_millis(20));
    };
    let lines = running.news().lines;
    assert_eq!(lines.len(), LOG_LINES);
    assert_eq!(lines.back().unwrap(), "stopped");
    assert!(lines.iter().all(|l| l.len() < 10_000), "a line has no end");
    assert!(running.news().lines.is_empty(), "told once");

    let log = std::fs::read_to_string(r.folder.join("engine.log")).unwrap();
    let steps: String = (0..5000).map(|i| format!("step {i}\n")).collect();
    let dots = ".".repeat(100_000);
    let all = format!("engine says hello\n{steps}{dots}\n\nno boundary at A\nstopped\n");
    assert!(log == all, "{} bytes, not {}", log.len(), all.len());
    let why = r.message.unwrap();
    assert!(why.ends_with("no boundary at A\nstopped"), "{why}");
    assert!(why.lines().count() <= 12, "{why}");
}

#[test]
fn the_log_can_be_read_while_the_engine_works() {
    let req = request("log now", "hang");
    let runs = req.runs_dir.clone();
    let running = Running::start(req, || {});
    let start = Instant::now();
    while running.news().lines.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(20), "never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    let run = std::fs::read_dir(&runs).unwrap().next().unwrap().unwrap();
    let log = std::fs::read_to_string(run.path().join("engine.log")).unwrap();
    assert_eq!(log, "engine says hello\n");
}

#[test]
fn an_invalid_bundle_names_the_failed_check() {
    assert_eq!(
        go("invalid", "invalid").message.as_deref(),
        Some("x-file: missing")
    );
}

#[test]
fn cancel_stops_the_engine_and_removes_its_partial_file() {
    let mut running = Running::start(request("cancel", "hang"), || {});
    let start = Instant::now();
    while running.news().lines.is_empty() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "engine never started"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    running.cancel();
    let record = loop {
        if let Some(r) = running.finished() {
            break r;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "cancel did nothing"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(record.status, Status::Cancelled);
    assert!(!record.folder.join("results.partial").exists());
    while !running.is_done() {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(running.finished().is_none(), "a second end");
}

/// It takes the place of the record. Without an end it would hold up every test after it.
#[test]
fn the_stand_in_ends_when_it_cannot_take_the_place_of_the_record() {
    let ends = |test: &str, taken: &dyn Fn(&Path) -> Option<std::fs::File>| {
        let req = request(test, "no record");
        let dir = req.input.parent().unwrap();
        let _held = taken(&dir.join("run.json"));
        let mut run = std::process::Command::new(fake())
            .arg("solve")
            .arg(&req.input)
            .arg("--out")
            .arg(dir.join("out.hdf"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        loop {
            if let Some(end) = run.try_wait().unwrap() {
                return end.success();
            }
            if start.elapsed() > Duration::from_secs(20) {
                run.kill().unwrap();
                run.wait().unwrap();
                panic!("{test}: it goes on for ever");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let there = |p: &Path| {
        std::fs::create_dir(p).unwrap();
        None
    };
    assert!(ends("taken", &there), "a folder of that name does as well");
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        let held = |p: &Path| {
            let mut file = std::fs::File::options();
            let file = file.write(true).create(true).truncate(true);
            Some(file.share_mode(0).open(p).unwrap())
        };
        assert!(
            !ends("held", &held),
            "nobody would see that it did not work"
        );
    }
}

#[test]
fn a_run_that_cannot_be_saved_or_started_is_still_reported() {
    let r = go("unsaved", "no record");
    assert_eq!(r.status, Status::Written);
    assert!(r.output.as_ref().unwrap().is_file());
    assert!(r.unsaved.unwrap().contains("record"));
    assert!(!r.folder.join("run.json.part").exists());

    // Neither the log nor the record is whole: both are said.
    let req = request("unsaved-twice", "no record");
    let r = run(&req, &AtomicBool::new(false), |_| panic!("on purpose"));
    let unsaved = r.unsaved.unwrap();
    assert!(
        unsaved.contains("log is not whole") && unsaved.contains("record"),
        "{unsaved}"
    );

    let mut req = request("no-engine", "ok");
    req.engine = Engine::new(PathBuf::from("no such engine"));
    let r = run(&req, &AtomicBool::new(false), |_| {});
    assert_eq!((r.status, r.asked()), (Status::Failed, Some("faer")));
    assert!(r.message.unwrap().contains("could not start"));
    assert_eq!(history(&req.runs_dir).len(), 1);
    // Nor does a run without a folder take the others with it.
    std::fs::remove_dir_all(&req.runs_dir).unwrap();
    std::fs::write(&req.runs_dir, "in the way").unwrap();
    let r = run(&req, &AtomicBool::new(false), |_| {});
    assert_eq!(r.status, Status::Failed);
    assert!(r.message.unwrap().contains("could not create"));
}

/// Exit code 4: the results are complete, but the engine does not write a DSS file.
#[test]
fn a_run_that_omits_an_output_keeps_its_results() {
    let mut req = request("omit", "omit");
    req.progress = true;
    let (tx, rx) = channel();
    let r = run(&req, &AtomicBool::new(false), move |e| {
        let _ = tx.send(e);
    });
    assert_eq!((r.status, r.exit_code), (Status::Written, Some(4)));
    assert_eq!(r.omitted, ["no DSS file"]);
    assert_eq!(r.unqualified(), ["plan.breach"]);
    let out = r.output.unwrap();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "results");
    assert!(r.folder.join("M.p03.hdf.omitted_outputs.json").is_file());
    assert_eq!(history(&req.runs_dir)[0].omitted, ["no DSS file"]);
    let events: Vec<Event> = rx.try_iter().collect();
    assert!(matches!(&events[0], Event::Reads(file, Some(_)) if *file == req.input));
    assert_eq!(events[1], Event::Line("engine says hello".into()));
    assert!(matches!(&events[2..], [Event::Progress(_)]));
    let log = std::fs::read_to_string(r.folder.join("engine.log")).unwrap();
    assert_eq!(log, "engine says hello\n");
}

/// A run whose engine says what [`Told::says`] gives it.
struct Told {
    run: Running,
    runs: PathBuf,
}

/// A plan that begins at `starts`, which is as long as what is there.
fn write_start(input: &Path, starts: &str) {
    let mut hdf = std::fs::read("tests/data/prepared.hdf").unwrap();
    let there = b"01Jan2024 00:00:00";
    let mut places = hdf.windows(there.len());
    let at = places.position(|w| w == there).unwrap();
    hdf[at..][..there.len()].copy_from_slice(starts.as_bytes());
    std::fs::write(input, [&hdf[..], b"\ntold"].concat()).unwrap();
}

impl Told {
    fn new(test: &str, reports: Option<bool>, starts: &str) -> Self {
        let req = request(test, "told");
        write_start(&req.input, starts);
        Self::start(req, reports)
    }

    fn start(mut req: Request, reports: Option<bool>) -> Self {
        (req.progress, req.reports) = (true, reports);
        let runs = req.runs_dir.clone();
        let run = Running::start(req, || {});
        Self { run, runs }
    }

    fn says(&self, line: &str) {
        let start = Instant::now();
        let folder = loop {
            let mut runs = std::fs::read_dir(&self.runs)
                .into_iter()
                .flatten()
                .flatten();
            if let Some(run) = runs.find(|r| r.path().join("results.partial").exists()) {
                break run.path();
            }
            assert!(
                start.elapsed() < Duration::from_secs(40),
                "it did not start"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        let file = std::fs::File::options()
            .append(true)
            .create(true)
            .open(folder.join("say"));
        file.unwrap()
            .write_all(format!("{line}\n").as_bytes())
            .unwrap();
    }

    /// Waits until this is said of it.
    fn is(&self, words: &str) {
        self.wait(words, |now| now.read() == words);
    }

    /// Waits until this is the moment. It is read beside the run.
    fn at(&self, moment: &str) {
        self.wait(moment, |now| now.moment() == moment);
    }

    fn wait(&self, what: &str, done: impl Fn(&Standing) -> bool) {
        let start = Instant::now();
        loop {
            let now = self.run.standing();
            if done(&now) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{what}: {now:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn ends(&mut self) -> Record {
        self.says("end");
        let start = Instant::now();
        loop {
            if let Some(record) = self.run.finished() {
                return record;
            }
            assert!(start.elapsed() < Duration::from_secs(40), "it did not end");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// An engine that names its phase, one that doesn't, and one that does so now and then.
#[test]
fn a_run_says_which_stage_it_is_in_and_what_each_took() {
    let ways = [
        ("named", [true; 4]),
        ("unnamed", [false; 4]),
        ("mixed", [true, false, true, false]),
    ];
    for (way, named) in ways {
        let mut told = Told::new(&format!("told-{way}"), Some(true), "01Jan2024 00:00:00");
        let line = |i: usize, phase: &str, hours: f64| {
            let more = match named[i] {
                true => format!(r#""phase":"{phase}""#),
                false => format!(r#""done":{}"#, phase == "write"),
            };
            told.says(&format!(
                r#"{{"schema":"fast-unsteady-progress/v1","sim_hours":{hours},"total_hours":36,{more}}}"#
            ));
        };
        // Without its phase, a line only comes once it computes.
        if named[0] {
            line(0, "read", 0.0);
        }
        told.says("an ordinary line");
        let start = Instant::now();
        let mut log = Vec::new();
        while log.len() < 2 {
            assert!(start.elapsed() < Duration::from_secs(40), "{way}: {log:?}");
            log.extend(told.run.news().lines);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(log, ["engine says hello", "an ordinary line"]);
        told.is("Reading the model");
        line(1, "solve", 0.0);
        told.is("Computing 0 %");
        told.at("01JAN2024 00:00");
        line(2, "solve", 25.5);
        told.is("Computing 70 %");
        told.at("02JAN2024 01:30");
        line(3, "write", 36.0);
        told.is("Writing the results");
        let record = told.ends();
        assert_eq!(record.status, Status::Written);
        let took = "reading 0.1 s, setup 0.0 s, computing 0.3 s, writing 0.1 s";
        assert_eq!(record.took().as_deref(), Some(took));
    }
    // Engines before that do not say.
    assert_eq!(go("told-nothing", "ok").took(), None);
}

/// The moment is only a label. A start that nobody can read leaves it out and ends no run.
#[test]
fn a_start_that_is_no_date_leaves_only_the_moment_out() {
    for (i, starts) in [
        "99Jan2024 00:00:00",
        "01Jan\u{e9}024 00:00:0",
        "01Jan0000 99:99:99",
    ]
    .iter()
    .enumerate()
    {
        let mut told = Told::new(&format!("told-no-date-{i}"), Some(true), starts);
        told.says(
            r#"{"schema":"fast-unsteady-progress/v1","phase":"solve","sim_hours":25.5,"total_hours":36}"#,
        );
        told.is("Computing 70 %");
        // Time enough to read the file.
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(told.run.standing().moment(), "", "{starts}");
        assert_eq!(told.ends().status, Status::Written, "{starts}");
    }
}

/// It has read its input when it first says how far it is. What has that name then can be another file.
#[test]
fn a_moment_is_that_of_the_file_the_engine_was_given() {
    for (way, moment) in [
        ("changed", ""),
        ("gone", ""),
        // The engine reads a second name of the file then.
        ("replaced", "01JAN2024 12:00"),
    ] {
        let mut req = request(&format!("told-{way}"), "told");
        let input = req.input.clone();
        write_start(&input, "01Jan2024 00:00:00");
        if way == "replaced" {
            shares_its_geometry(&mut req);
        }
        let mut told = Told::start(req, Some(true));
        told.says("an ordinary line");
        if way != "changed" {
            std::fs::remove_file(&input).unwrap();
        }
        if way != "gone" {
            write_start(&input, "01Jan2026 00:00:00");
        }
        told.says(
            r#"{"schema":"fast-unsteady-progress/v1","phase":"solve","sim_hours":12,"total_hours":36}"#,
        );
        told.is("Computing 30 %");
        // Time enough to read the file.
        std::thread::sleep(Duration::from_millis(300));
        told.at(moment);
        assert_eq!(told.ends().status, Status::Written, "{way}");
    }
}

/// Every plan asks for a DSS file. Only what else a plan asks for is about that plan.
#[test]
fn an_output_only_this_plan_asks_for_is_told_apart() {
    let req = request("own-output", "restart");
    let a = req
        .engine
        .assess(&req.input, &req.choice, &|| true)
        .unwrap();
    let omitted: Vec<_> = a.omitted.iter().map(|o| (&*o.what, o.usual)).collect();
    assert_eq!(omitted, [("no DSS file", true), ("no restart file", false)]);
    let r = run(&req, &AtomicBool::new(false), |_| {});
    assert_eq!(r.omissions(), a.omitted);
    // Those read from disk say the same.
    assert_eq!(history(&req.runs_dir)[0].omissions(), a.omitted);
}

#[test]
fn every_solver_in_the_build_gets_its_own_answer() {
    let req = request("solvers", "ok");
    let d = req.engine.describe().unwrap();
    assert_eq!(d.version, "9.9.9");
    assert!(d.progress);
    assert_eq!(d.default_solver(), Some(Solver::Faer));
    assert_eq!(d.gpu_plugin_problem.as_deref(), Some("no plugin"));
    assert_eq!(d.solver(Solver::Mkl).in_build, Some(false));
    for solver in &Solver::ALL[1..] {
        assert_eq!(d.solver(*solver).in_build, Some(true));
        let a = assess(&req, &d, *solver);
        // Choosing the whole-GPU solver gives the keys the engine wants for it.
        assert!(a.supported && a.opt_in.is_none(), "{solver:?}");
    }
    let own = |s| d.grants(s, &OptIn::default()).keys;
    assert_eq!(
        own(Solver::GpuAmgVram),
        ["solver.gpu_dw_vram", "solver.gpu_swe"]
    );
    assert!(own(Solver::GpuAmg).is_empty());
}

#[test]
fn a_solver_no_permission_can_help_says_why() {
    // Whichever of the solver's two keys gets past its own check, the reason is the same.
    for mode in ["route", "route, first key"] {
        let req = request("route", mode);
        let d = req.engine.describe().unwrap();
        let a = assess(&req, &d, Solver::GpuAmgVram);
        assert!(!a.supported && a.opt_in.is_none(), "{mode}");
        // Not "needs a key": the key would not make it run.
        let keys: Vec<_> = a.blocking.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, ["solver.route"], "{mode}");
    }
}

#[test]
fn a_refusal_names_the_permission_that_would_admit_the_plan() {
    let mut req = request("hint", "breach");
    let a = req
        .engine
        .assess(&req.input, &req.choice, &|| true)
        .unwrap();
    assert!(!a.supported);
    assert_eq!(a.blocking[0].key, "plan.breach");
    let known = (
        "plan.breach".to_owned(),
        "a breach is up to 0.10 ft off".to_owned(),
    );
    assert_eq!(a.differs, [known]);
    let need = a.opt_in.unwrap();
    assert_eq!(need.names(), ["plan.breach"]);
    let never = AtomicBool::new(false);
    let refused = run(&req, &never, |_| {});
    assert_eq!(refused.status, Status::Refused);
    req.choice.opt_in.add(&need);
    let a = req
        .engine
        .assess(&req.input, &req.choice, &|| true)
        .unwrap();
    assert!(a.supported && a.opt_in.is_none());
    assert!(matches!(&a.omitted[..], [o] if o.what == "no DSS file" && o.usual));
    let ran = run(&req, &never, |_| {});
    assert_eq!(ran.status, Status::Written);
    assert!(ran.arguments.contains(&"plan.breach".to_owned()));
}

/// The file is replaced by another one of the same size and time.
#[test]
fn a_run_starts_only_with_the_contents_that_were_looked_at() {
    let mut req = request("contents", "breach");
    req.companions = Companions {
        boundary: req.input.with_file_name("M.b03"),
        execution: req.input.with_file_name("M.x01"),
    };
    std::fs::write(&req.companions.execution, "one").unwrap();
    let look = |req: &Request| Some(contents(&req.input, &req.companions));
    req.looked_at = look(&req);
    let go = |req: &Request| run(req, &AtomicBool::new(false), |_| {});
    assert_eq!(go(&req).status, Status::Refused);

    let written = std::fs::metadata(&req.input).unwrap().modified().unwrap();
    std::fs::write(&req.input, "ok    ").unwrap();
    let file = std::fs::File::options().write(true).open(&req.input);
    file.unwrap().set_modified(written).unwrap();
    let not_started = |req: &Request| {
        let other = go(req);
        assert!(other.status == Status::Failed && other.exit_code.is_none());
        let why = other.message.unwrap();
        assert!(why.contains("changed after"), "{why}");
    };
    not_started(&req);

    req.looked_at = look(&req);
    assert_eq!(go(&req).status, Status::Written);
    // A file beside it counts too, also one that was not there.
    std::fs::write(&req.companions.execution, "two").unwrap();
    not_started(&req);
    req.looked_at = look(&req);
    std::fs::write(&req.companions.boundary, "new").unwrap();
    not_started(&req);
}

/// An engine that is not told a version has no rules for the files of some.
#[test]
fn a_version_without_rules_is_a_refusal_and_not_a_failure() {
    let req = request("version", "no rules");
    let a = req
        .engine
        .assess(&req.input, &req.choice, &|| true)
        .unwrap();
    assert!(!a.supported && a.opt_in.is_none());
    assert!(refusals::of_version("6.4.1", &a.blocking));
    // Another failed check says nothing about the version.
    let req = request("version-other", "invalid");
    let failed = req.engine.assess(&req.input, &req.choice, &|| true);
    assert_eq!(failed.unwrap_err(), "x-file: missing");
}

#[test]
fn an_engine_without_describe_still_works() {
    let mut req = request("old", "ok");
    let old = req
        .input
        .with_file_name(format!("old{}", std::env::consts::EXE_SUFFIX));
    // Not a copy: a program that another test starts while it is written holds it open for a
    // moment, and Linux starts no program that is open for writing.
    std::fs::hard_link(fake(), &old).unwrap();
    req.engine = Engine::new(old);
    let d = req.engine.describe().unwrap();
    assert!(d.version.is_empty() && !d.progress);
    assert_eq!(d.solver(Solver::Mkl).in_build, None);
    assert!(assess(&req, &d, Solver::Mkl).supported);
}

#[test]
fn assessment_reads_refusals_and_a_missing_engine_is_an_error() {
    let req = request("assess", "refuse");
    let a = req
        .engine
        .assess(&req.input, &req.choice, &|| true)
        .unwrap();
    assert!(!a.supported);
    assert_eq!(a.blocking.len(), 1);
    assert!(a.cleared_too.is_empty());
    assert!(a.opt_in.is_none());
    let none = Engine::new("no-such-engine".into());
    assert!(none.assess(&req.input, &req.choice, &|| true).is_err());
    assert!(none.describe().is_err());
}

#[test]
fn a_plan_can_be_run_as_a_named_hec_ras_version() {
    let mut req = request("version", "ok");
    let d = req.engine.describe().unwrap();
    assert_eq!(d.versions, Version::ALL);
    req.choice.version = Some(Version::V70);
    let r = run(&req, &AtomicBool::new(false), |_| {});
    assert_eq!(r.solved_as(), Some(Version::V70));
    let at = r.arguments.iter().position(|a| a == "--ruleset").unwrap();
    assert_eq!(r.arguments[at + 1], "7.0");
    assert!(
        r.arguments
            .iter()
            .any(|a| a == "--allow-unqualified-ruleset")
    );
}

#[test]
fn the_rust_pre_compute_engine_can_be_stopped() {
    let req = request("precompute", "ok");
    let beside = req.input.parent().unwrap().to_owned();
    let folder = beside.join("model");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("M.prj"), "Proj Title=T\n").unwrap();
    // Where the files are made, until all of them are there.
    let half_made = || {
        let all = std::fs::read_dir(&beside).unwrap().flatten();
        let mut all = all.map(|e| e.path().join("files"));
        all.any(|p| p.exists())
    };
    // The stand-in never ends with this one.
    let plan = folder.join("M.p06");
    std::fs::write(&plan, "Plan Title=Storm\nGeom File=g01\n").unwrap();
    let mut work = Work::start(
        Order {
            mesh: Default::default(),
            project: folder.join("M.prj"),
            runs_dir: req.runs_dir.clone(),
            notes: beside.join("notes"),
            plans: vec![plan.clone()],
            task: Task::Prepare,
            // HEC-RAS is not tried after a stop. That would be another error.
            hec_ras: Err("not here".into()),
            precompute: Some(fake()),
            named: None,
            texts: Texts::default(),
        },
        || (),
    );
    let start = Instant::now();
    while !half_made() {
        assert!(start.elapsed() < Duration::from_secs(20), "it never began");
        std::thread::sleep(Duration::from_millis(20));
    }
    work.cancel();
    let end = loop {
        if let Some(end) = work.finished() {
            break end;
        }
        assert!(start.elapsed() < Duration::from_secs(40), "it did not stop");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(end, Ok(()));
    assert!(!half_made() && made(&req.runs_dir, &plan).is_empty());
    while !work.is_done() {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(work.finished().is_none(), "a second end");
}

/// A project with plan 04 for an order, and the order to prepare it.
fn to_prepare(test: &str, more: &str) -> Order {
    let req = request(test, "ok");
    let folder = req.input.with_file_name("model");
    std::fs::create_dir(&folder).unwrap();
    let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
    write("M.prj", "Proj Title=M\nPlan File=p04\n");
    let plan = "Plan Title=P\nGeom File=g02\nFlow File=u01\n";
    write("M.p04", &format!("{plan}{more}"));
    write("M.g02", "Geom Title=G\n");
    write("M.u01", "Flow Title=F\n");
    let (project, plan) = (folder.join("M.prj"), folder.join("M.p04"));
    Order {
        mesh: Default::default(),
        texts: Texts::of(&project, &plan),
        project,
        runs_dir: folder.join("fast-unsteady-runs"),
        notes: folder.with_file_name("notes"),
        plans: vec![plan],
        task: Task::Prepare,
        hec_ras: Err("not here".into()),
        precompute: Some(fake()),
        named: None,
    }
}

/// How an order ends, and why plan 04 has no files, if so. It waits while `hear` is told what it does.
fn worked(order: Order, hear: impl Fn(&str)) -> (Result<(), String>, String) {
    let (woken, wakes) = channel();
    let mut work = Work::start(order, move || {
        let (seen, wait) = channel::<()>();
        let _ = woken.send(seen);
        let _ = wait.recv();
    });
    let mut why = String::new();
    let end = loop {
        let seen = wakes.recv_timeout(Duration::from_secs(40));
        let seen = seen.expect("it did not end");
        for said in work.news() {
            match said {
                Said::Ended(_, Some(e)) => why = e,
                Said::Ended(_, None) => {}
                Said::Doing(now) => hear(&now.text()),
            }
        }
        let end = work.finished();
        drop(seen);
        if let Some(end) = end {
            break end;
        }
    };
    // It clears up in the folder that the next one needs.
    while !work.is_done() {
        std::thread::sleep(Duration::from_millis(5));
    }
    (end, why)
}

fn hec_ras(name: &str) -> HecRas {
    HecRas {
        release: Release {
            name: name.into(),
            exe: name.into(),
        },
        python: fake(),
    }
}

/// What can be done with a plan: it is prepared or computed by HEC-RAS, or prepared by the pre-compute
/// program.
fn routes() -> [(Task, Option<PathBuf>); 3] {
    [
        (Task::Prepare, None),
        (Task::Compute, None),
        (Task::Prepare, Some(fake())),
    ]
}

fn nothing_is_kept(order: &Order) {
    assert!(made(&order.runs_dir, &order.plans[0]).is_empty());
    let project = Project::open(&order.project).unwrap();
    assert!(project.hec_ras_runs.is_empty());
}

/// Before the order begins, and while the project is copied.
#[test]
fn nothing_is_made_of_a_model_that_changed_since_a_person_was_asked() {
    let changed = Err(CHANGED.to_owned());
    let save = |order: &Order| {
        let geometry = order.project.with_extension("g02");
        std::fs::write(geometry, "Geom Title=H\n").unwrap();
    };

    // Nothing is tried then, not even what is missing here.
    let mut order = to_prepare("changed-before", "");
    order.precompute = None;
    save(&order);
    assert_eq!(worked(order.clone(), |_| ()).0, changed);
    nothing_is_kept(&order);

    for (task, precompute) in routes() {
        let mut order = to_prepare("changed-in-copy", "");
        (order.task, order.hec_ras, order.precompute) = (task, Ok(hec_ras("6.6")), precompute);
        // It says that it copies when it has the first of the files.
        assert_eq!(worked(order.clone(), |_| save(&order)).0, changed);
        nothing_is_kept(&order);
        order.texts = Texts::of(&order.project, &order.plans[0]);
        assert_eq!(worked(order.clone(), |_| ()).0, Ok(()));
        assert!(!made(&order.runs_dir, &order.plans[0]).is_empty());
    }
}

/// What the copy takes for a plan is noted when a person is asked, or it is not used.
#[test]
fn nothing_is_made_of_a_text_that_was_not_looked_at() {
    for (task, precompute) in routes() {
        let with = |name: &str, plan: &str| {
            let mut order = to_prepare(name, "");
            (order.task, order.hec_ras) = (task, Ok(hec_ras("6.6")));
            order.precompute = precompute.clone();
            std::fs::write(&order.plans[0], plan).unwrap();
            order.texts = Texts::of(&order.project, &order.plans[0]);
            order
        };
        let starts = std::cell::Cell::new(0);
        let ended = |order: &Order| {
            starts.set(0);
            let count = |step: &str| {
                if !step.starts_with("Copying") {
                    starts.set(starts.get() + 1);
                }
            };
            (worked(order.clone(), count).0, starts.get() > 0)
        };
        let changed = (Err(CHANGED.to_owned()), false);

        // UTF-8 can begin with a mark.
        let plan = "\u{feff}Flow File=u01\nPlan Title=P\nGeom File=g02\n";
        let mut order = with("marked", plan);
        std::fs::write(order.project.with_extension("u01"), "Flow Title=Z\n").unwrap();
        assert_eq!(ended(&order), changed, "{task:?}");
        nothing_is_kept(&order);
        order.texts = Texts::of(&order.project, &order.plans[0]);
        assert_eq!(ended(&order), (Ok(()), true), "{task:?}");

        // The project alone was noted, and it is as it was.
        let mut order = with("not-noted", plan);
        order.texts = Texts::of(&order.project, &order.project);
        assert!(!order.texts.changed());
        assert_eq!(ended(&order), changed, "{task:?}");
        nothing_is_kept(&order);
        // Nobody was asked, so there is nothing to compare.
        order.texts = Texts::default();
        assert_eq!(ended(&order), (Ok(()), true), "{task:?}");

        // The list of plans takes any number, and the name of a file in the project too.
        for flow in ["u1", "u100", "Other.u01"] {
            let plan = format!("Plan Title=P\nGeom File=g02\nFlow File={flow}\n");
            let mut order = with("other-name", &plan);
            let other = flow.contains('.');
            let name = if other {
                flow.into()
            } else {
                format!("M.{flow}")
            };
            let file = order.project.with_file_name(&name);
            std::fs::write(&file, "Flow Title=F\n").unwrap();
            let project = Project::open(&order.project).unwrap();
            assert_eq!(project.plans[0].flow, name);
            order.texts = Texts::of(&order.project, &order.plans[0]);
            std::fs::write(&file, "Flow Title=Z\n").unwrap();
            assert_eq!(ended(&order), changed, "{task:?} {flow}");
            nothing_is_kept(&order);
            // A file of another name is never compared, so it is not used either.
            order.texts = Texts::of(&order.project, &order.plans[0]);
            let again = if other {
                changed.clone()
            } else {
                (Ok(()), true)
            };
            assert_eq!(ended(&order), again, "{task:?} {flow}");
            order.texts = Texts::default();
            assert_eq!(ended(&order), (Ok(()), true), "{task:?} {flow}");
        }

        let order = with("no-flow", "Plan Title=P\nGeom File=g02\n");
        assert_eq!(ended(&order), (Ok(()), true), "{task:?}");
        assert!(!made(&order.runs_dir, &order.plans[0]).is_empty());
    }
}

/// Only `Geom File` says which geometry a plan has, and a description says nothing.
#[test]
fn a_plan_can_mention_other_geometries() {
    for (task, precompute) in routes() {
        let mut order = to_prepare("mentioned", "");
        (order.task, order.hec_ras, order.precompute) = (task, Ok(hec_ras("6.6")), precompute);
        let plan = &order.plans[0];
        let old = std::fs::read_to_string(plan).unwrap();
        let more = "BEGIN DESCRIPTION:\nPrevious File=g01\nEND DESCRIPTION:\nOld File=g03\n";
        std::fs::write(plan, more.to_owned() + &old).unwrap();
        order.texts = Texts::of(&order.project, plan);
        std::fs::write(plan.with_extension("g01"), "Geom Title=New\n").unwrap();
        assert_eq!(worked(order.clone(), |_| ()), (Ok(()), String::new()));
        let files = made(&order.runs_dir, plan);
        assert!(files[0].with_file_name("M.x02").is_file(), "{task:?}");
    }
}

/// Somebody saves the plan with another geometry when the copy is begun, and puts the old one back
/// before it is whole. The project then looks as if nothing had been, but the copy has the other one.
#[test]
fn a_model_that_was_another_one_only_while_it_was_copied_is_not_used() {
    // Only HEC-RAS gets a copy.
    for (task, precompute) in routes().into_iter().filter(|(_, rust)| rust.is_none()) {
        let mut order = to_prepare("changed-and-back", "");
        (order.task, order.hec_ras, order.precompute) = (task, Ok(hec_ras("6.6")), precompute);
        let (project, plan) = (order.project.clone(), order.plans[0].clone());
        // It is read before the plan, which leaves the time to save that.
        let long = std::fs::read_to_string(&project).unwrap() + &"Note=1\n".repeat(400_000);
        std::fs::write(&project, long).unwrap();
        order.texts = Texts::of(&project, &plan);
        // With these HEC-RAS would have run the other one.
        let execution = "HEC-RAS 6.6 September 2024\nSection - Arrays Sizes\nid 04\n1 2\n";
        for (name, text) in [("g01", "Geom Title=H\n"), ("x01", execution)] {
            std::fs::write(plan.with_extension(name), text).unwrap();
        }
        let old = std::fs::read_to_string(&plan).unwrap();
        let beside = project.parent().unwrap().parent().unwrap().to_owned();
        let other = beside.join("other");
        std::fs::write(&other, old.replace("g02", "g01")).unwrap();

        let saved = plan.clone();
        let writer = std::thread::spawn(move || {
            let begun = |e: std::io::Result<std::fs::DirEntry>| {
                let name = e.unwrap().file_name();
                name.to_string_lossy().starts_with(".hec-ras-copy-of-")
            };
            let start = Instant::now();
            while !std::fs::read_dir(&beside).unwrap().any(begun) {
                assert!(start.elapsed() < Duration::from_secs(20), "no copy");
                std::thread::sleep(Duration::from_millis(1));
            }
            std::fs::rename(other, saved).unwrap();
        });
        let starts = std::cell::Cell::new(0);
        let (end, _) = worked(order.clone(), |step| match step.starts_with("Copying") {
            true => std::fs::write(&plan, &old).unwrap(),
            false => starts.set(starts.get() + 1),
        });
        writer.join().unwrap();
        assert_eq!((end, starts.get()), (Err(CHANGED.into()), 0), "{task:?}");
        nothing_is_kept(&order);
    }
}

/// HEC-RAS has a copy by then. Rust reads the project, so an edit invalidates its output.
#[test]
fn a_model_that_changes_after_the_start_is_used_as_it_was() {
    for (task, precompute) in routes() {
        let mut order = to_prepare("changed-after", "");
        (order.task, order.hec_ras, order.precompute) = (task, Ok(hec_ras("6.6")), precompute);
        let plan = &order.plans[0];
        let old = std::fs::read_to_string(plan).unwrap();
        let end = worked(order.clone(), |step| {
            if !step.starts_with("Copying") {
                std::fs::write(plan, old.replace("g02", "g01")).unwrap();
            }
        });
        assert_ne!(std::fs::read_to_string(plan).unwrap(), old);
        if order.precompute.is_some() {
            assert_eq!(end.0, Err(CHANGED.into()));
            nothing_is_kept(&order);
            continue;
        }
        assert_eq!(end, (Ok(()), String::new()), "{task:?}");
        let made = made(&order.runs_dir, plan);
        assert!(made[0].with_file_name("M.x02").is_file());
    }
}

/// The program says in the files whose they are. The stand-in makes those of 6.6.
#[test]
fn the_pre_compute_program_does_the_work_only_for_the_release_it_names() {
    let by = |order: &Order| {
        Project::open(&order.project).unwrap().plans[0]
            .written_by
            .clone()
    };
    for named in [None, Some("6.6")] {
        let mut order = to_prepare("rust-names", "");
        order.named = named.map(Into::into);
        assert_eq!(worked(order.clone(), |_| ()), (Ok(()), String::new()));
        assert_eq!(by(&order), "6.6");
    }
    let mut order = to_prepare("rust-names", "");
    order.named = Some("7.0.2".into());
    order.hec_ras = Err("HEC-RAS 7.0.2 is not installed".into());
    let (end, why) = worked(order.clone(), |_| ());
    assert_eq!(end, Ok(()));
    assert!(why.contains("HEC-RAS 7.0.2 is not installed.\n"), "{why}");
    assert!(
        why.ends_with("it makes the files of 6.6, not of 7.0.2"),
        "{why}"
    );
    assert!(made(&order.runs_dir, &order.plans[0]).is_empty());
    order.hec_ras = Ok(hec_ras("7.0.2"));
    assert_eq!(worked(order.clone(), |_| ()), (Ok(()), String::new()));
    assert_eq!(by(&order), "7.0.2");
}

/// The stand-in engine under a name that makes it behave badly.
fn named(req: &Request, name: &str) -> Engine {
    let exe = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let exe = req.input.with_file_name(exe);
    std::fs::hard_link(fake(), &exe).unwrap();
    Engine::new(exe)
}

/// An engine that never answers, whatever it is asked.
fn silent(req: &Request) -> Engine {
    named(req, "hang")
}

#[test]
fn an_engine_whose_child_holds_its_pipes_is_given_up() {
    let req = request("leaves", "ok");
    let start = Instant::now();
    let wanted = || start.elapsed() < Duration::from_millis(500);
    let look = named(&req, "leaves").early_check(&req.input, None, &wanted);
    assert_eq!(look.err().as_deref(), Some("nobody waits for this"));
    assert!(start.elapsed() < Duration::from_secs(5), "waited for it");
}

#[test]
fn an_engine_nobody_waits_for_is_not_started() {
    let none = Engine::new("no-such-engine".into());
    let look = none.early_check("M.p04".as_ref(), None, &|| false);
    assert_eq!(look.err().as_deref(), Some("nobody waits for this"));
}

#[test]
fn an_engine_that_says_nothing_of_itself_is_given_up() {
    let engine = silent(&request("silent", "ok"));
    let start = Instant::now();
    let error = engine.describe().unwrap_err();
    assert_eq!(error, "the engine did not answer within 30 seconds");
    assert!(start.elapsed() < Duration::from_secs(60));
}

#[test]
fn a_look_that_nobody_waits_for_ends_its_engine() {
    let req = request("unwanted", "ok");
    let engine = silent(&req);
    let start = Instant::now();
    let wanted = || start.elapsed() < Duration::from_millis(200);
    let early = engine.early_check(&req.input, None, &wanted);
    assert_eq!(early.err().as_deref(), Some("nobody waits for this"));
    let look = engine.assess(&req.input, &req.choice, &wanted);
    assert_eq!(look.err().as_deref(), Some("nobody waits for this"));
    assert!(start.elapsed() < Duration::from_secs(20));
    // A program that still runs could not be deleted.
    #[cfg(windows)]
    std::fs::remove_file(&engine.exe).unwrap();
}

#[test]
fn a_plan_that_is_not_prepared_is_looked_at_for_a_version() {
    let req = request("early", "ok");
    let d = req.engine.describe().unwrap();
    assert!(d.early_check && d.follow_ras);
    let plan = req.input.with_file_name("M.p04");
    let look = |text: &str, version| {
        std::fs::write(&plan, text).unwrap();
        req.engine.early_check(&plan, version, &|| true).unwrap()
    };
    assert_eq!(look("Plan Title=A\n", None), Early::default());
    let never = look("Fake=never runs\n", Some(Version::V70));
    assert_eq!(never.refusals[0].key, "geometry.same_mesh_connection");
    assert!(never.geometry_edited_since);
    let as_66 = |v| !look("Fake=not as 6.6\n", v).refusals.is_empty();
    assert!(as_66(Some(Version::V66)) && !as_66(Some(Version::V70)));
    let none = Engine::new("no-such-engine".into());
    assert!(none.early_check(&plan, None, &|| true).is_err());
}

#[test]
fn only_a_run_is_told_to_follow_hec_ras() {
    let mut req = request("follow", "steps");
    let go = |req: &Request| run(req, &AtomicBool::new(false), |_| {});
    let r = go(&req);
    assert!(!r.follows_ras());
    assert_eq!((r.steps_redone(), r.steps_not_converged()), (3, 0));
    req.choice.follow_ras = true;
    let r = go(&req);
    assert!(r.follows_ras());
    assert_eq!((r.steps_redone(), r.steps_not_converged()), (0, 3));
}

/// The plans name a DSS file outside the project for their output, and each goes on with it. The one
/// between fails after it wrote, and what it leaves is not given to the next.
#[test]
fn what_hec_ras_writes_beside_the_results_is_kept_with_them() {
    let req = request("extras", "ok");
    let beside = req.input.parent().unwrap().to_owned();
    let folder = beside.join("model");
    let shared = beside.join("Shared");
    for dir in [&folder, &shared] {
        std::fs::create_dir(dir).unwrap();
    }
    std::fs::write(shared.join("Results.dss"), "last year\n").unwrap();
    let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
    write(
        "M.prj",
        "Proj Title=T\nGeom File=g02\nPlan File=p03\nPlan File=p05\nPlan File=p04\n",
    );
    write("M.g02", "Geom Title=G\n");
    write("M.dss", "not touched");
    let plans = ["03", "05", "04"].map(|n| {
        let name = format!("M.p{n}");
        let dss = "DSS File=..\\Shared\\Results.dss";
        write(
            &name,
            &format!("Plan Title={n}\nGeom File=g02\nFlow File=u01\n{dss}\n"),
        );
        folder.join(name)
    });
    let runs_dir = folder.join("fast-unsteady-runs");
    let mut work = Work::start(
        Order {
            mesh: Default::default(),
            project: folder.join("M.prj"),
            runs_dir: runs_dir.clone(),
            notes: beside.join("notes"),
            plans: plans.to_vec(),
            task: Task::Compute,
            hec_ras: Ok(HecRas {
                release: Release {
                    name: "6.6".into(),
                    exe: fake(),
                },
                python: fake(),
            }),
            precompute: None,
            named: None,
            texts: Texts::default(),
        },
        || (),
    );
    let start = Instant::now();
    let end = loop {
        if let Some(end) = work.finished() {
            break end;
        }
        assert!(start.elapsed() < Duration::from_secs(40), "it did not end");
        std::thread::sleep(Duration::from_millis(20));
    };
    let news = work.news();
    let ended = news.iter().filter(|n| matches!(n, Said::Ended(_, None)));
    assert_eq!((end, ended.count()), (Ok(()), 2), "{news:?}");
    let project = Project::open(&folder.join("M.prj")).unwrap();
    for (plan, row, (n, text)) in [
        (&plans[0], &project.plans[0], ("03", "plan 03\n")),
        (
            &plans[2],
            &project.plans[2],
            ("04", "plan 03\nplan 05\nplan 04\n"),
        ),
    ] {
        let kept = &made(&runs_dir, plan)[0];
        let files = ["Results.dss".into(), format!("M.p{n}.02JAN2000 0000.rst")];
        let mut files = files.map(|f| kept.with_file_name(f));
        assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), text);
        files.sort();
        assert_eq!(row.also_written, files);
        let said = format!("RAS: Warning in p{n}");
        assert_eq!(row.messages.as_deref(), Some(said.as_str()));
    }
    // All three are in the list of runs, the failed one with its reason.
    let mut runs = project.hec_ras_runs;
    runs.sort_by(|a, b| a.plan.cmp(&b.plan));
    let plans: Vec<&str> = runs.iter().map(|r| r.plan.as_str()).collect();
    assert_eq!(plans, ["p03", "p04", "p05"]);
    for r in &runs {
        assert!(r.hec_ras == "6.6" && r.seconds.is_some() && r.read_ms <= r.started_ms);
        assert_eq!(r.output.is_some(), r.plan != "p05");
        let digest = r
            .output
            .as_ref()
            .map(|p| Sha256::digest(std::fs::read(p).unwrap()).into());
        assert_eq!(r.result_sha256, digest);
        assert_eq!(r.messages.is_some(), r.output.is_some());
    }
    assert!(runs[2].why().unwrap().contains("No boundary at A"));
    assert_eq!((runs[0].why(), runs[0].status()), (None, Status::Written));
    assert_eq!(runs[2].status(), Status::Failed);
    // Results from before the list was kept are in it too. Prepared files are no run.
    std::fs::remove_file(runs[0].folder.join("run.json")).unwrap();
    let prepared = runs[0].folder.with_file_name("M.p03-5");
    std::fs::create_dir(&prepared).unwrap();
    std::fs::write(prepared.join("M.p03.tmp.hdf"), "x").unwrap();
    let again = Project::open(&folder.join("M.prj")).unwrap().hec_ras_runs;
    assert_eq!(again.len(), 3);
    let old = again.iter().find(|r| r.plan == "p03").unwrap();
    assert_eq!((old.hec_ras.as_str(), old.seconds), ("", None));
    assert_eq!(old.output, runs[0].output);
    // Half a record of the failed one, then one of a later version of this program, whose fields can mean
    // something else, and results that somebody took away.
    std::fs::remove_file(runs[1].output.as_ref().unwrap()).unwrap();
    let record = runs[2].folder.join("run.json");
    let later = std::fs::read_to_string(&record).unwrap();
    // The files are those of p05, whatever the record says.
    std::fs::write(&record, later.replace("\"p05\"", "\"p04\"")).unwrap();
    let wrong = Project::open(&folder.join("M.prj")).unwrap().hec_ras_runs;
    assert_eq!(wrong.iter().filter(|r| r.plan == "p05").count(), 1);
    let mut again = Vec::new();
    for text in ["{", &later.replace("-run/v1", "-run/v2")] {
        assert_ne!(text, later);
        std::fs::write(&record, text).unwrap();
        again = Project::open(&folder.join("M.prj")).unwrap().hec_ras_runs;
        let unknown = again.iter().find(|r| r.plan == "p05").unwrap();
        assert_eq!(unknown.status(), Status::Unknown);
        assert!(unknown.why().unwrap().contains("can't be read"));
    }
    let of = |plan: &str| again.iter().find(|r| r.plan == plan).unwrap();
    assert_eq!(of("p04").status(), Status::Written);
    assert!(of("p04").why().unwrap().contains("not there any more"));
    // Another project in the same folder has the same place for its runs, and none of these.
    write("N.prj", "Proj Title=N\nPlan File=p03\n");
    write("N.p03", "Plan Title=03\nGeom File=g02\nFlow File=u01\n");
    let other = Project::open(&folder.join("N.prj")).unwrap();
    assert_eq!(other.hec_ras_runs, []);

    let old = std::fs::read_to_string(shared.join("Results.dss")).unwrap();
    assert_eq!(old, "last year\n");
    assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 1);
}

type Computed = (Result<(), String>, Vec<Said>, Vec<NativeRun>);

/// Has the stand-in for HEC-RAS compute plans, and returns the end, the news and the list of runs. It is
/// stopped once it said it is at it, if asked to.
fn computed(name: &str, plans: &[&str], stop: bool) -> Computed {
    let folder = std::env::temp_dir().join(format!("ras-gui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let folder = folder.join("Model");
    std::fs::create_dir_all(&folder).unwrap();
    let project = folder.join("M.prj");
    let named: String = plans.iter().map(|p| format!("Plan File={p}\n")).collect();
    let text = format!("Proj Title=T\nGeom File=g02\n{named}");
    std::fs::write(&project, text).unwrap();
    std::fs::write(folder.join("M.g02"), "Geom Title=G\n").unwrap();
    let plans: Vec<_> = plans
        .iter()
        .map(|p| folder.join(format!("M.{p}")))
        .collect();
    for plan in &plans {
        std::fs::write(plan, "Plan Title=P\nGeom File=g02\nFlow File=u01\n").unwrap();
    }
    let release = Release {
        name: "6.6".into(),
        exe: fake(),
    };
    let order = Order {
        mesh: Default::default(),
        project: project.clone(),
        runs_dir: folder.join("fast-unsteady-runs"),
        notes: folder.with_file_name("notes"),
        plans,
        task: Task::Compute,
        hec_ras: Ok(HecRas {
            release,
            python: fake(),
        }),
        precompute: None,
        named: None,
        texts: Texts::default(),
    };
    let mut work = Work::start(order, || ());
    let start = Instant::now();
    let mut news = Vec::new();
    let end = loop {
        if let Some(end) = work.finished() {
            break end;
        }
        news.extend(work.news());
        let at_it = |n: &Said| matches!(n, Said::Doing(d) if d.text().contains("is working on"));
        if stop && news.iter().any(at_it) {
            work.cancel();
        }
        assert!(start.elapsed() < Duration::from_secs(40), "it did not end");
        std::thread::sleep(Duration::from_millis(20));
    };
    let runs = Project::open(&project).unwrap().hec_ras_runs;
    std::fs::remove_dir_all(folder.parent().unwrap()).unwrap();
    news.extend(work.news());
    (end, news, runs)
}

#[test]
fn a_run_of_hec_ras_that_was_stopped_or_broke_down_stays_in_the_list() {
    let (end, _, runs) = computed("stopped", &["p06"], true);
    assert_eq!(end, Ok(()));
    let [run] = &runs[..] else { panic!("{runs:?}") };
    assert_eq!(
        (run.plan.as_str(), run.status()),
        ("p06", Status::Cancelled)
    );
    assert!(run.name().starts_with("p06-2") && run.name().ends_with('Z'));

    let why = |news: &[Said], plan: &str| match news.last() {
        Some(Said::Ended(p, Some(why))) if p == plan => why.clone(),
        _ => panic!("{news:?}"),
    };
    let (end, news, runs) = computed("broke-down", &["p09"], false);
    assert_eq!(end, Ok(()));
    assert!(why(&news, "p09").contains("out of memory"));
    let [run] = &runs[..] else { panic!("{runs:?}") };
    assert_eq!(run.status(), Status::Failed);
    assert!(run.why().unwrap().contains("out of memory"), "{run:?}");

    // Before it began with a plan: that one was asked for and has no results. The one before has them.
    for plans in [&["p10"][..], &["p04", "p10", "p11"]] {
        let (end, news, runs) = computed("broke-down-before", plans, false);
        assert_eq!(end, Ok(()));
        let last = why(&news, plans.last().unwrap());
        let wanted = match plans.len() {
            1 => "out of memory",
            _ => "HEC-RAS did not begin with this plan",
        };
        assert!(last.contains(wanted), "{last}");
        let of = |plan: &str| runs.iter().filter(|r| r.plan == plan).collect::<Vec<_>>();
        let [run] = &of("p10")[..] else {
            panic!("{runs:?}")
        };
        assert_eq!(run.status(), Status::Failed);
        assert!(run.why().unwrap().contains("out of memory"), "{run:?}");
        assert_eq!(runs.len(), plans.len().min(2), "{runs:?}");
        assert!(of("p04").iter().all(|r| r.why().is_none()));
    }
}

#[test]
fn hec_ras_says_which_stage_a_plan_is_in() {
    let (end, news, _) = computed("stages", &["p11"], false);
    assert_eq!(end, Ok(()));
    let at = news.iter().filter_map(|n| match n {
        Said::Doing(d) if d.plan.is_some() => Some(d.text()),
        _ => None,
    });
    let asks = "HEC-RAS 6.6 is working on p11, but it shows a message that this program can't answer: \
                RAS: Which one? Answer it in its window, or stop it. Your project stays as it is.";
    assert_eq!(
        at.collect::<Vec<_>>(),
        [
            "HEC-RAS 6.6 is working on p11",
            "HEC-RAS 6.6, p11: Pre-compute",
            "HEC-RAS 6.6, p11: Geometry preprocessor",
            "HEC-RAS 6.6, p11: Computing 13 %, 01JAN2000 00:00",
            asks,
            // It computes on beneath the question, which stays until it is answered.
            asks,
            "HEC-RAS 6.6, p11: Computing 14 %, 01JAN2000 00:14",
            "HEC-RAS 6.6, p11: Keeping the results",
        ]
    );
}

#[test]
fn what_hec_ras_asks_is_said_at_once_and_with_the_failure() {
    let (end, news, _) = computed("asks", &["p08"], false);
    assert_eq!(end, Ok(()));
    let asks = |n: &Said| matches!(n, Said::Doing(d) if d.asks() && d.what().ends_with("answer: RAS: Which one?"));
    assert!(news.iter().any(asks), "{news:?}");
    let Some(Said::Ended(_, Some(why))) = news.last() else {
        panic!("{news:?}")
    };
    assert!(why.contains("No plan HDF"), "{why}");
    assert!(why.contains("It showed: RAS: Warning in p08"), "{why}");
}

#[test]
fn engine_072_delegation_survives_reopening_the_run() {
    let mut req = request("delegated", "delegated");
    req.choice.solver = Solver::GpuAmg;
    let r = run(&req, &AtomicBool::new(false), |_| {});
    assert_eq!(r.status, Status::Written);
    let saved = history(&req.runs_dir);
    let mut r = saved[0].clone();
    assert_eq!(
        r.execution().as_deref(),
        Some("The processor solved all 7 systems.")
    );
    assert_eq!(r.threads(), Some(2));
    r.report["threads"] = 0.into();
    assert_eq!(r.threads(), None);
    let steps = "1 computation step(s) did not converge and were taken again in smaller pieces, down to 1 s.";
    let balance = "Water balance off in cell 12 of main bridge";
    r.report["warnings"] = serde_json::json!([r.report["warnings"][0], balance, balance, steps]);
    let warnings = r.warnings();
    assert_eq!(warnings.len(), 2);
    assert_eq!(warnings[1].1, [balance, steps]);
    assert!(
        warnings[0]
            .0
            .starts_with("One or more culvert barrels carry no water")
    );
    assert!(warnings[0].1[0].contains("Drain: barrel 1"));
    r.report["engine_report"]["converged_steps"] = serde_json::json!({"steps_redone":1});
    assert_eq!(r.warnings()[1].1, [balance]);
    assert_eq!(
        saved[0].solver_text().unwrap(),
        "Multigrid, asked for GPU-assisted"
    );
}

#[test]
fn engine_072_limits_are_specific_to_the_plan() {
    for (mode, limit) in [
        ("one thread", Some(1)),
        ("four threads", Some(4)),
        ("no limit", None),
        ("unknown threads", None),
        ("ok", None),
    ] {
        let req = request("limits", mode);
        let a = req
            .engine
            .assess(&req.input, &req.choice, &|| true)
            .unwrap();
        assert_eq!(a.max_threads, limit);
        assert_eq!(a.thread_limit(1), None);
        assert_eq!(a.thread_limit(4).is_some(), limit == Some(1));
        assert_eq!(a.thread_limit(8).is_some(), limit.is_some());
    }
}

#[test]
fn native_rust_checks_the_plan_being_prepared_and_its_shared_files() {
    for changed in ["prj", "g02", "u01", "p07", "p04"] {
        let mut order = to_prepare(&format!("edit-{changed}"), "");
        let project = &order.project;
        let second = project.with_extension("p07");
        std::fs::write(project, "Proj Title=M\nPlan File=p04\nPlan File=p07\n").unwrap();
        std::fs::copy(&order.plans[0], &second).unwrap();
        order.plans.push(second);
        let texts = order
            .plans
            .iter()
            .map(|p| Texts::of(project, p))
            .collect::<Vec<_>>();
        order.texts = Texts::all(&texts);
        let go = project.parent().unwrap().with_file_name("go");
        let edited = std::cell::Cell::new(false);
        let end = worked(order.clone(), |step| {
            if step.contains("p07") && !edited.replace(true) {
                let path = project.with_extension(changed);
                let old = std::fs::read_to_string(&path).unwrap();
                std::fs::write(path, old.replace("Title=", "Title=Edited ")).unwrap();
                std::fs::write(&go, "").unwrap();
            }
        });
        assert!(edited.get());
        let ok = changed == "p04";
        assert_eq!(
            end.0,
            if ok { Ok(()) } else { Err(CHANGED.into()) },
            "{changed}"
        );
        assert_eq!(made(&order.runs_dir, &order.plans[0]).len(), 1);
        assert_eq!(
            made(&order.runs_dir, &order.plans[1]).len(),
            usize::from(ok)
        );
    }
}

#[test]
fn native_refused_lock_names_the_plan_that_failed() {
    let mut order = to_prepare("refused-second", "");
    let second = order.project.with_extension("p03");
    let text = std::fs::read_to_string(&order.plans[0]).unwrap();
    std::fs::write(&second, text + "Fake=refusal\n").unwrap();
    std::fs::write(
        &order.project,
        "Proj Title=M\nPlan File=p03\nPlan File=p04\n",
    )
    .unwrap();
    order.plans.push(second);
    (order.task, order.hec_ras, order.precompute) = (Task::Compute, Ok(hec_ras("6.6")), None);
    order.texts = Texts::default();
    let errors = std::cell::RefCell::new(Vec::new());
    let end = worked(order, |s| {
        assert!(!s.contains("ended with an error"), "{s}");
        if s.contains("can't be kept") {
            errors.borrow_mut().push(s.to_owned());
        }
    });
    assert!(end.1.contains("can't be kept"), "{end:?}");
    let errors = errors.into_inner();
    assert!(
        !errors.is_empty()
            && errors
                .iter()
                .all(|s| s.contains("p03") && s.contains("HEC-RAS was not started")),
        "{errors:?}"
    );
}

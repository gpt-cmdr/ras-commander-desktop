use super::{PLAN, Values, pure, texts};
use ras_gui_core::engine::{self, Engine, Request, Solver::*, Status, Version};
use ras_gui_core::solvers::{Availability, Comparison, Options, Reference, assess, run};
use ras_gui_core::validate::{self, Numbers, Quantity};
use std::fs;
use std::path::PathBuf;
use std::sync::{
    Mutex, MutexGuard,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

struct Trial(Request, Options, MutexGuard<'static, ()>);

fn request(root: PathBuf) -> Request {
    let bin = std::env::current_exe().unwrap();
    let exe = bin
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples/fake_solvers")
        .with_extension(std::env::consts::EXE_EXTENSION);
    Request {
        engine: Engine::new(exe),
        input: root.join("M.p01.hdf"),
        companions: ras_gui_core::project::Companions {
            boundary: root.join("M.b01"),
            execution: root.join("M.x01"),
        },
        runs_dir: root.join("runs"),
        notes: root.join("notes"),
        plan: "p01".into(),
        choice: engine::Choice {
            version: Some(Version::V66),
            follow_ras: true,
            ..Default::default()
        },
        threads: 2,
        progress: true,
    }
}

fn options() -> Options {
    Options {
        solvers: vec![Mkl, Faer, Amg],
        ..Default::default()
    }
}

fn setup(case: &str) -> Trial {
    static SERIAL: Mutex<()> = Mutex::new(());
    let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("solver-table-{:x}", getrandom::u64().unwrap()));
    fs::create_dir(&root).unwrap();
    let r = request(root.clone());
    fs::write(&r.input, format!("compare {case}")).unwrap();
    fs::write(&r.companions.boundary, "abc").unwrap();
    fs::write(&r.companions.execution, "xyz").unwrap();
    for (name, value) in [("a", 2.), ("b", 1.5)] {
        let mut f = pure([1., value, 3.]);
        f.say(PLAN, "Plan Filename", &[], Values::Text(texts(&["M.p01"])));
        f.say(
            "Results/Unsteady/Summary",
            "Computation Time Total",
            &[],
            Values::Text(texts(&["00:01:03"])),
        );
        fs::write(root.join(name), f.bytes()).unwrap();
    }
    Trial(r, options(), guard)
}

impl Drop for Trial {
    fn drop(&mut self) {
        let _ = &self.2;
        fs::remove_dir_all(self.0.input.parent().unwrap()).unwrap();
    }
}

impl Trial {
    fn go(&self) -> Comparison {
        run(&self.0, &self.1, &AtomicBool::new(false), |_| {}).unwrap()
    }
    fn starts(&self) -> String {
        fs::read_to_string(self.0.input.with_file_name("starts")).unwrap()
    }
}

#[test]
fn all_five_keep_the_same_options_and_ordinary_records() {
    let mut t = setup("all");
    t.1.solvers = vec![Faer, Mkl, Amg, GpuAmg, GpuAmgVram];
    let answer = assess(&t.0, &AtomicBool::new(false)).unwrap();
    assert_eq!(answer.len(), 5);
    assert!(answer.iter().all(|(_, a)| *a == Availability::Ready));
    let c = t.go();
    assert_eq!(t.starts(), "faer\nmkl\namg\ngpu-amg\ngpu-amg-vram\n");
    assert_eq!(c.reference.as_deref(), Some("mkl"));
    assert_eq!(c.rows.len(), 5);
    assert_eq!(c.engine_version, "9.9.9");
    assert!(!c.engine_hash.is_empty() && !c.processor.is_empty());
    assert_eq!(c.cores, 2);
    assert_eq!(c.graphics_card.as_deref(), Some("Test device"));
    let runs = engine::history(&t.0.runs_dir);
    assert_eq!(runs.len(), 5);
    for a in &c.attempts {
        let r = runs.iter().find(|r| r.asked() == Some(&a.solver)).unwrap();
        assert_eq!(r.folder.file_name().unwrap().to_str(), a.record.as_deref());
        assert_eq!(r.solved_as(), Some(Version::V66));
        assert!(r.follows_ras());
        assert_eq!(
            r.arguments.iter().any(|a| a == "solver.gpu_swe"),
            a.solver == "gpu-amg-vram"
        );
        assert!((r.wall_seconds.unwrap() - a.total.unwrap()).abs() < 1e-9);
    }
    assert_eq!(Comparison::read(&c.path).unwrap().text(), c.text());
    let raw = fs::read_to_string(&c.path).unwrap();
    assert!(!raw.contains("solver-table-"));
    for word in ["best", "winner", "correct", "validated"] {
        assert!(!c.text().to_lowercase().contains(word));
    }
}

#[test]
fn a_permission_is_never_assumed() {
    let mut t = setup("permission");
    let answers = assess(&t.0, &AtomicBool::new(false)).unwrap();
    let Availability::Needs(keys) = &answers[1].1 else {
        panic!()
    };
    assert_eq!(keys.keys, ["plan.breach"]);
    assert!(t.go().text().contains("plan.breach"));
    assert_eq!(t.starts(), "mkl\namg\n");
    t.0.choice.opt_in.add(keys);
    assert_eq!(
        assess(&t.0, &AtomicBool::new(false)).unwrap()[1].1,
        Availability::Ready
    );
}

#[test]
fn a_blocked_solver_does_not_start() {
    let t = setup("blocked");
    assert!(matches!(
        assess(&t.0, &AtomicBool::new(false)).unwrap()[1].1,
        Availability::Cannot(_)
    ));
    assert!(!t.go().rows[1].notes.is_empty());
    assert_eq!(t.starts(), "mkl\namg\n");
}

#[test]
fn refusal_or_failure_does_not_take_the_next_run_with_it() {
    for (case, status) in [("refuse", Status::Refused), ("fail", Status::Failed)] {
        let t = setup(case);
        let c = t.go();
        assert_eq!(c.attempts[1].status, status);
        assert!(c.rows[1].computing.is_none() && !c.rows[1].notes.is_empty());
        assert_eq!(c.attempts[2].status, Status::Written);
        assert!(c.rows[2].largest.is_some());
    }
}

fn wait(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn stop_during_the_second_ends_the_list() {
    let t = setup("stop");
    let stop = AtomicBool::new(false);
    let r = &t.0;
    let c = std::thread::scope(|s| {
        s.spawn(|| {
            wait(|| {
                fs::read_to_string(r.input.with_file_name("starts"))
                    .is_ok_and(|a| a.contains("faer"))
            });
            stop.store(true, Ordering::Relaxed);
        });
        run(r, &t.1, &stop, |_| {}).unwrap()
    });
    assert_eq!(t.starts(), "mkl\nfaer\n");
    assert_eq!(c.attempts.len(), 2);
    assert_eq!(c.attempts[1].status, Status::Cancelled);
    assert!(c.text().to_lowercase().contains("stopped"));
}

#[test]
fn changed_bytes_even_with_the_same_size_and_time_end_the_list() {
    let t = setup("change");
    let file = &t.0.companions.boundary;
    let stamp = fs::metadata(file).unwrap().modified().unwrap();
    let c = run(&t.0, &t.1, &AtomicBool::new(false), |c| {
        if c.attempts.len() == 1 && c.attempts[0].status == Status::Written {
            fs::write(file, "abd").unwrap();
            fs::File::options()
                .write(true)
                .open(file)
                .unwrap()
                .set_modified(stamp)
                .unwrap();
        }
    })
    .unwrap();
    assert_eq!(t.starts(), "mkl\n");
    assert!(
        Comparison::read(&c.path)
            .unwrap()
            .text()
            .contains("changed")
    );
}

#[test]
fn the_second_comparison_and_an_ordinary_job_cannot_overlap_the_first() {
    let t = setup("busy");
    let stop = AtomicBool::new(false);
    let mut tried = false;
    run(&t.0, &t.1, &stop, |_| {
        if !tried {
            tried = true;
            assert!(run(&t.0, &t.1, &stop, |_| {}).is_err());
            assert_eq!(engine::run(&t.0, &stop, |_| {}).status, Status::Failed);
        }
    })
    .unwrap();
    assert!(tried);
    assert_eq!(t.starts(), "mkl\nfaer\namg\n");
}

#[test]
fn reopening_during_the_second_never_resumes_the_list() {
    if let Some(root) = std::env::var_os("COMPARE_TEST_ROOT") {
        let r = request(root.into());
        let marker = r.input.with_file_name("starts");
        std::thread::spawn(move || {
            wait(|| fs::read_to_string(&marker).is_ok_and(|s| s.contains("faer")));
            std::process::exit(17);
        });
        run(&r, &options(), &AtomicBool::new(false), |_| {}).unwrap();
        panic!("the second did not start");
    }
    let t = setup("close");
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "solvers::reopening_during_the_second_never_resumes_the_list",
        ])
        .env("COMPARE_TEST_ROOT", t.0.input.parent().unwrap())
        .status()
        .unwrap();
    assert_eq!(result.code(), Some(17));
    wait(|| t.0.input.with_file_name("ended").exists());
    let file = fs::read_dir(&t.0.runs_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.is_file() && p.extension().unwrap() == "json")
        .unwrap();
    let c = Comparison::read(&file).unwrap();
    assert_eq!(c.attempts.len(), 2);
    assert_eq!(c.attempts[0].status, Status::Written);
    assert!(c.rows[0].computing.is_some());
    assert_eq!(c.attempts[1].status, Status::Unknown);
    assert!(c.attempts[1].record.is_some());
    // A different window without the local note cannot establish that it ended.
    let mut other = t.0.clone();
    other.notes = other.notes.with_file_name("other");
    let history = engine::reopen(&other.runs_dir, &other.notes);
    assert!(history.iter().any(engine::Record::unresolved));
    assert!(run(&other, &t.1, &AtomicBool::new(false), |_| {}).is_err());
    assert_eq!(t.starts(), "mkl\nfaer\n");
}

#[test]
fn three_turns_use_the_median_and_range() {
    let mut t = setup("repeat");
    t.1.repeats = 2;
    assert!(run(&t.0, &t.1, &AtomicBool::new(false), |_| {}).is_err());
    t.1.repeats = 3;
    t.1.reference = Some(Reference::Solver(Faer));
    let c = t.go();
    assert_eq!(t.starts(), "mkl\nfaer\namg\n".repeat(3));
    let time = c.rows[0].computing.as_ref().unwrap();
    assert_eq!((time.min, time.median, time.max), (2., 6., 9.));
    assert_eq!(c.rows[0].factor, Some(2.));
    assert!(c.rows[0].total.is_some());
}

#[test]
fn missing_computing_time_is_not_wall_time_or_zero() {
    let t = setup("missing");
    let c = t.go();
    let row = &c.rows[1];
    assert!(row.computing.is_none() && row.factor.is_none() && row.total.is_some());
    assert!(row.notes.iter().any(|n| n.contains("Computing")));
}

#[test]
fn an_external_reference_has_no_factor_and_never_falls_back() {
    let mut t = setup("reference");
    let file = t.0.input.with_file_name("reference.hdf");
    t.1.reference = Some(Reference::HecRas(file.clone()));
    let c = t.go();
    assert!(c.rows[0].largest.is_none() && !c.rows[0].notes.is_empty());
    let mut other = pure([1., 2., 3.]);
    other.say("", "Units System", &[], Values::Text(texts(&["SI"])));
    fs::write(&file, other.bytes()).unwrap();
    let c = t.go();
    assert!(
        c.rows[0].largest.is_none() && c.text().contains("metres"),
        "{}",
        c.text()
    );
    other.say(PLAN, "Plan Filename", &[], Values::Text(texts(&["M.p02"])));
    fs::write(&file, other.bytes()).unwrap();
    let c = t.go();
    assert!(c.rows[0].largest.is_none() && c.text().contains("another plan"));
    fs::copy(t.0.input.with_file_name("a"), file).unwrap();
    let c = t.go();
    assert_eq!(c.reference_seconds, Some(63.));
    assert!(
        c.text()
            .contains("time from the result file, computer not known")
    );
    assert!(c.rows[0].largest.is_some() && c.rows.iter().all(|r| r.factor.is_none()));
}

#[test]
fn the_table_agrees_with_validate_including_sign_place_and_tolerance() {
    let mut t = setup("numbers");
    t.1.solvers = vec![Amg, Faer];
    let c = t.go();
    assert_eq!(c.reference.as_deref(), Some("amg"));
    let row = &c.rows[1];
    let direct = validate::compare(
        &t.0.input.with_file_name("a"),
        &t.0.input.with_file_name("b"),
        None,
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap()
    .unwrap();
    let mut outside = 0;
    for r in direct.rows {
        match r.numbers {
            Some(Numbers::Differences(d))
                if matches!(
                    r.quantity,
                    Quantity::WaterSurface | Quantity::HighestWaterSurface
                ) =>
            {
                let here = row.largest.as_ref().unwrap();
                let actual = d.largest.unwrap();
                assert_eq!(here.difference, actual.difference);
                assert!(here.place.contains(&actual.place.to_string()));
                assert_eq!(here.tolerance, actual.tolerance);
                outside += d.outside;
            }
            Some(Numbers::Volume(v)) if r.kind == validate::Kind::WholeModel => {
                assert_eq!(row.volume_percent, v[1].percent)
            }
            _ => {}
        }
    }
    assert_eq!(outside, 5);
    assert_eq!(row.outside, Some(outside));
    assert!(c.text().contains("-0.5") && c.text().contains("0.125"));
}

#[test]
fn a_solver_result_is_not_a_hec_ras_reference() {
    let mut t = setup("placeholder");
    let mut other = pure([1., 2., 3.]);
    other.say(
        "Results/Unsteady/Summary",
        "Run Time Window",
        &[],
        Values::Text(texts(&["not recorded (placeholder)"])),
    );
    let path = t.0.input.with_file_name("solver.hdf");
    fs::write(&path, other.bytes()).unwrap();
    t.1.reference = Some(Reference::HecRas(path));
    let c = t.go();
    assert!(
        c.rows
            .iter()
            .all(|r| r.largest.is_none() && r.factor.is_none())
    );
    assert!(c.text().contains("solver result"));
}

#[test]
fn a_job_already_running_keeps_the_comparison_out() {
    let mut t = setup("stop");
    t.0.choice.solver = Faer;
    let mut running = engine::Running::start(t.0.clone(), || {});
    wait(|| t.0.input.with_file_name("starts").is_file());
    assert_eq!(
        run(&t.0, &t.1, &AtomicBool::new(false), |_| {}).unwrap_err(),
        "Another job is running."
    );
    running.cancel();
    let mut record = None;
    wait(|| {
        record = running.finished();
        record.is_some()
    });
    assert_eq!(record.unwrap().status, Status::Cancelled);
    assert_eq!(t.starts(), "faer\n");
}

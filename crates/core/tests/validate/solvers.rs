use super::{PLAN, Values, pure, texts};
use ras_gui_core::engine::{self, Engine, Request, Solver::*, Status, Version};
use ras_gui_core::solvers::{Comparison, Options, Reference, run};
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
        reports: None,
        looked_at: None,
        approved: None,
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
    let c = t.go();
    assert_eq!(t.starts(), "faer\nmkl\namg\ngpu-amg\ngpu-amg-vram\n");
    assert_eq!(c.reference.as_deref(), Some("mkl"));
    assert_eq!(c.rows.len(), 5);
    assert_eq!(c.engine_version, "9.9.9");
    assert!(!c.engine_hash.is_empty() && !c.processor.is_empty());
    assert_eq!(serde_json::to_value(&c).unwrap()["cores_requested"], 2);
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
    let raw = fs::read_to_string(&c.path).unwrap();
    let saved: Comparison = serde_json::from_str(&raw).unwrap();
    assert!(saved.finished && saved.attempts.len() == 5);
    assert_eq!(Comparison::read(&c.path).unwrap().text(), saved.text());
    assert!(!raw.contains("solver-table-"));
    for word in ["best", "winner", "correct", "validated"] {
        assert!(!c.text().to_lowercase().contains(word));
    }
    // The table has the names of the window, and the files keep the engine's words.
    let table = c.text();
    for name in [
        "Pure Rust",
        "Intel MKL",
        "Multigrid",
        "GPU-assisted",
        "Full GPU",
    ] {
        assert!(table.contains(&format!("\n{name} | ")), "{name} in {table}");
    }
    assert!(table.contains("\nReference Intel MKL | "), "{table}");
    assert!(c.attempts.iter().all(|a| !table.contains(&a.solver)));
}

#[test]
fn a_permission_is_never_assumed() {
    let mut t = setup("permission");
    let blocked = t.go();
    assert!(
        blocked
            .text()
            .contains("A structure in this plan breaches.")
    );
    assert!(!blocked.text().contains("plan.breach"));
    assert_eq!(t.starts(), "mkl\namg\n");
    t.0.choice.opt_in.keys.push("plan.breach".into());
    let allowed = t.go();
    assert_eq!(allowed.attempts[1].solver, "faer");
    assert_eq!(allowed.attempts[1].status, Status::Written);
    assert_eq!(t.starts(), "mkl\namg\nmkl\nfaer\namg\n");
}

#[test]
fn a_blocked_solver_does_not_start() {
    let t = setup("blocked");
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
    assert_eq!(c.rows[0].largest.as_ref().unwrap().difference, 0.5);
    assert_eq!(c.rows[0].highest.as_ref().unwrap().values, 3);
    assert_eq!(c.rows[0].over_time.as_ref().unwrap().values, 12);
    assert!(c.rows[1].largest.is_none());
    assert!(c.text().contains("first run"));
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
    assert!(run(&t.0, &t.1, &AtomicBool::new(false), |_| {}).is_err());
    assert!(!t.0.input.with_file_name("starts").exists());
    let mut other = pure([1., 2., 3.]);
    other.say("", "Units System", &[], Values::Text(texts(&["SI Units"])));
    fs::write(&file, other.bytes()).unwrap();
    let c = t.go();
    assert!(
        c.rows[0].largest.is_none()
            && c.text().contains("metres")
            && !c.text().contains("the second")
            && c.text().contains(&format!("{} in feet", Mkl.label())),
        "{}",
        c.text()
    );
    other.say(PLAN, "Plan Filename", &[], Values::Text(texts(&["M.p02"])));
    fs::write(&file, other.bytes()).unwrap();
    let before = t.starts();
    assert!(
        run(&t.0, &t.1, &AtomicBool::new(false), |_| {})
            .unwrap_err()
            .contains("another plan")
    );
    assert_eq!(t.starts(), before);
    fs::copy(t.0.input.with_file_name("a"), file).unwrap();
    let c = t.go();
    assert_eq!(c.reference_seconds, Some(63.));
    assert!(c.text().contains("reference.hdf"));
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
    let counts = serde_json::to_value(row).unwrap();
    assert_eq!(
        counts["highest"],
        serde_json::json!({"outside":1,"values":3})
    );
    assert_eq!(
        counts["over_time"],
        serde_json::json!({"outside":4,"values":12})
    );
    assert!(c.text().contains("1 of 3") && c.text().contains("4 of 12"));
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
    assert!(
        run(&t.0, &t.1, &AtomicBool::new(false), |_| {})
            .unwrap_err()
            .contains("solver result")
    );
    assert!(!t.0.input.with_file_name("starts").exists());
}

#[test]
fn a_job_already_running_keeps_the_comparison_out() {
    let mut t = setup("stop");
    t.0.choice.solver = Faer;
    let mut running = engine::Running::start(t.0.clone(), || {});
    wait(|| t.0.input.with_file_name("starts").is_file());
    assert_eq!(
        run(&t.0, &t.1, &AtomicBool::new(false), |_| {}).unwrap_err(),
        "A solver comparison or another run is going on, perhaps in another window."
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

#[test]
fn engine_threads_and_choices_are_in_the_saved_table() {
    let mut t = setup("cores");
    t.0.choice.opt_in.keys.push("plan.breach".into());
    let c = t.go();
    let v: serde_json::Value = serde_json::from_slice(&fs::read(&c.path).unwrap()).unwrap();
    assert_eq!(v["attempts"][0]["threads"], 1);
    assert_eq!(v["attempts"][0]["mkl_threads"], 1);
    assert!(v["attempts"][1]["mkl_threads"].is_null());
    assert!(!c.rows[0].notes.join(" ").contains("thread"));
    assert!(v["started"].as_str().unwrap().ends_with(" UTC"));
    assert!(!c.text().contains("plan.breach") && !c.text().contains(" UTC"));
    let date = c.text().split(" | ").nth(1).unwrap().to_owned();
    let offset = date.split_whitespace().last().unwrap();
    assert!(offset.starts_with(['+', '-']) && offset.len() == 6 && offset.contains(':'));
    assert_eq!(v["engine_hash"].as_str().unwrap().len(), 64);
    assert_eq!(
        v["input_hashes"][1],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    for word in [
        "9.9.9",
        "6.6",
        "A structure in this plan breaches.",
        "Follow HEC-RAS exactly",
        Mkl.label(),
        &c.processor,
        "asked for 2 threads",
        "how many times as fast as the reference",
        "9.0 |",
        "-0.5000 ft",
        "+0.1250",
        "tolerance 0.01 ft",
    ] {
        assert!(c.text().contains(word), "{word} in {}", c.text());
    }
}

#[test]
fn unmatched_times_and_places_are_counted_on_both_sides() {
    let t = setup("left-out");
    let [all, mut half] = super::thinned();
    let path = "Geometry/Cross Sections/Attributes";
    let Values::Columns(names) = &mut half.table(path).values else {
        panic!()
    };
    names[2].1[1] = "850".into();
    fs::write(t.0.input.with_file_name("a"), all.bytes()).unwrap();
    fs::write(t.0.input.with_file_name("b"), half.bytes()).unwrap();
    let notes = t.go().rows[1].notes.join(" ");
    for expected in [
        "reference 2",
        "reference 1",
        &format!("{} 0", Faer.label()),
        &format!("{} 1", Faer.label()),
    ] {
        assert!(notes.contains(expected), "{notes}");
    }
}

#[test]
fn largest_by_size_and_reference_has_no_difference() {
    let t = setup("sign");
    let mut b = pure([1., 2.125, 3.]);
    b.set(
        &super::time(&super::area("Area", super::LEVEL)),
        [0, 2],
        12.,
    );
    fs::write(t.0.input.with_file_name("b"), b.bytes()).unwrap();
    let c = t.go();
    let largest = c.rows[1].largest.as_ref().unwrap();
    assert_eq!(largest.difference, -1.);
    assert!(largest.place.contains("cell 2"));
    assert!(c.text().contains("solver minus reference"));
    assert!(c.rows[0].largest.is_none());
    assert_eq!(c.rows[0].volume_percent, Some(0.125));
}

#[test]
fn another_window_with_the_same_notes_cannot_start_a_solver() {
    if let Some(root) = std::env::var_os("OTHER_SOLVER_WINDOW") {
        let req = request(root.into());
        let record = engine::run(&req, &AtomicBool::new(false), |_| {});
        assert_eq!(
            record.message.as_deref(),
            Some("A solver comparison or another run is going on, perhaps in another window.")
        );
        return;
    }
    let t = setup("windows");
    let mut tried = None;
    run(&t.0, &t.1, &AtomicBool::new(false), |_| {
        tried.get_or_insert_with(|| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "solvers::another_window_with_the_same_notes_cannot_start_a_solver",
                ])
                .env("OTHER_SOLVER_WINDOW", t.0.input.parent().unwrap())
                .status()
                .unwrap()
                .success()
        });
    })
    .unwrap();
    assert_eq!(tried, Some(true));
    assert_eq!(t.starts(), "mkl\nfaer\namg\n");
}

#[test]
fn the_table_stays_in_memory_if_later_saves_fail() {
    let t = setup("save");
    let mut blocked = false;
    let c = run(&t.0, &t.1, &AtomicBool::new(false), |c| {
        if !blocked && c.attempts.is_empty() {
            fs::rename(&c.path, c.path.with_extension("previous")).unwrap();
            fs::create_dir(&c.path).unwrap();
            blocked = true;
        }
    })
    .unwrap();
    assert!(blocked);
    assert!(c.text().contains("not saved") && !c.text().contains("os error"));
    assert!(c.rows[1].largest.is_some());
    assert_eq!(t.starts(), "mkl\nfaer\namg\n");
}

#[test]
fn a_panic_does_not_leave_the_program_busy() {
    let t = setup("panic");
    assert!(
        std::panic::catch_unwind(|| {
            let _ = run(&t.0, &t.1, &AtomicBool::new(false), |_| {
                panic!("window gone")
            });
        })
        .is_err()
    );
    assert_eq!(t.go().attempts.len(), 3);
}

#[test]
fn the_last_run_is_checked_afterwards_too() {
    let t = setup("last");
    let c = run(&t.0, &t.1, &AtomicBool::new(false), |c| {
        if c.attempts.len() == 3 && c.attempts[2].status == Status::Running {
            fs::write(&t.0.companions.execution, "xyq").unwrap();
        }
    })
    .unwrap();
    assert!(c.rows[2].notes.join(" ").contains("changed"));
    assert!(c.rows[2].factor.is_none() && c.rows[2].largest.is_none());
}

#[test]
fn a_changed_engine_stops_the_list() {
    let mut t = setup("exe");
    let exe =
        t.0.input
            .with_file_name(t.0.engine.exe.file_name().unwrap());
    fs::copy(&t.0.engine.exe, &exe).unwrap();
    t.0.engine.exe = exe.clone();
    let c = run(&t.0, &t.1, &AtomicBool::new(false), |c| {
        if c.attempts.len() == 1 && c.attempts[0].status == Status::Written {
            use std::io::Write;
            fs::File::options()
                .append(true)
                .open(&exe)
                .unwrap()
                .write_all(b"x")
                .unwrap();
        }
    })
    .unwrap();
    assert!(c.message.unwrap().contains("changed"));
    assert_eq!(c.attempts.len(), 1);
}

#[test]
fn a_reference_solver_must_be_selected() {
    let mut t = setup("unselected");
    t.1.reference = Some(Reference::Solver(GpuAmg));
    assert!(run(&t.0, &t.1, &AtomicBool::new(false), |_| {}).is_err());
    assert!(!t.0.input.with_file_name("starts").exists());
}

#[test]
fn no_folders_from_engine_or_validate_in_a_table() {
    for case in ["path", "damaged"] {
        let t = setup(case);
        if case == "damaged" {
            fs::write(t.0.input.with_file_name("b"), "cut").unwrap();
        }
        let c = t.go();
        let words = c.rows[1].notes.join(" ");
        assert!(!words.is_empty());
        assert!(!words.contains("solver-table-"), "{words}");
        assert!(
            !fs::read_to_string(&c.path)
                .unwrap()
                .contains("solver-table-")
        );
    }
}

#[test]
fn a_solver_substitution_names_the_solver_used() {
    let t = setup("other");
    assert!(
        t.go().rows[1]
            .notes
            .join(" ")
            .contains(&format!("The engine used {}", Amg.label()))
    );
}

#[test]
fn stop_leaves_finished_runs_compared() {
    let t = setup("stop-last");
    let stop = AtomicBool::new(false);
    let c = run(&t.0, &t.1, &stop, |c| {
        if c.attempts.len() == 3 {
            stop.store(true, Ordering::Relaxed);
        }
    })
    .unwrap();
    assert_eq!(c.attempts[2].status, Status::Cancelled);
    assert!(c.rows[1].largest.is_some());
}

#[test]
fn read_distinguishes_a_live_table_a_finished_one_and_bad_files() {
    let t = setup("read");
    let mut live = None;
    let c = run(&t.0, &t.1, &AtomicBool::new(false), |c| {
        if c.attempts.len() == 1 && c.attempts[0].status == Status::Running {
            live = Some(Comparison::read(&c.path).unwrap().attempts[0].status);
        }
    })
    .unwrap();
    assert_eq!(live, Some(Status::Running));
    assert_eq!(serde_json::to_value(&c).unwrap()["finished"], true);
    fs::write(&c.path, r#"{"schema":"future","attempts":42}"#).unwrap();
    assert!(
        Comparison::read(&c.path)
            .unwrap_err()
            .contains("another version")
    );
    fs::write(&c.path, "{").unwrap();
    assert!(!Comparison::read(&c.path).unwrap_err().contains("column"));
}

#[test]
fn no_more_turns_or_median_after_failure() {
    let mut t = setup("partial");
    t.1.repeats = 3;
    let c = t.go();
    let row = &c.rows[1];
    assert_eq!(t.starts().matches("faer").count(), 2);
    assert!(row.computing.is_none() && row.total.is_none() && row.factor.is_none());
    assert_eq!(
        row.notes.iter().filter(|s| s.contains("boundary")).count(),
        1
    );
    assert!(c.rows[2].computing.is_some());
}

#[test]
fn native_and_copy_workers_respect_the_comparison() {
    use ras_gui_core::{copy, native};
    let t = setup("jobs");
    let mut errors = vec![];
    run(&t.0, &t.1, &AtomicBool::new(false), |_| {
        if !errors.is_empty() {
            return;
        }
        let mut job = native::Work::start(
            native::Order {
                mesh: Default::default(),
                project: t.0.input.clone(),
                runs_dir: t.0.runs_dir.clone(),
                notes: t.0.notes.clone(),
                plans: vec![t.0.input.clone()],
                task: native::Task::Compute,
                hec_ras: Err("not installed".into()),
                precompute: None,
                named: None,
                texts: native::Texts::default(),
            },
            || {},
        );
        wait(|| job.is_done());
        errors.push(job.finished().unwrap().unwrap_err());
        let mut copy = copy::Work::start(
            t.0.input.with_file_name("absent"),
            copy::Request {
                project: t.0.input.clone(),
                plans: None,
                full: false,
                destination: None,
                reviewed: None,
                make_anyway: false,
            },
        );
        wait(|| copy.is_done());
        errors.push(copy.finished().unwrap().unwrap_err());
    })
    .unwrap();
    assert_eq!(
        errors,
        ["A solver comparison or another run is going on, perhaps in another window."; 2]
    );
}

#[cfg(windows)]
#[test]
fn stop_reaches_a_recovered_solver_during_a_comparison() {
    if let Some(root) = std::env::var_os("COMPARE_RECOVERY") {
        let mut r = request(root.into());
        r.choice.solver = Faer;
        let starts = r.input.with_file_name("starts");
        std::thread::spawn(move || {
            wait(|| starts.exists());
            std::thread::sleep(Duration::from_millis(150));
            std::process::exit(17);
        });
        engine::run(&r, &AtomicBool::new(false), |_| {});
        panic!("did not reach the running solver");
    }
    let (t, record) = abandoned();
    let mut found = Some(record);
    let mut other = t.0.clone();
    other.runs_dir = t.0.runs_dir.with_file_name("other");
    let stop = AtomicBool::new(false);
    let mut warning = false;
    let mut resumed = None;
    let mut ended = false;
    run(&other, &t.1, &stop, |c| {
        warning |= c.text().contains("another project");
        if let Some(record) = found.take() {
            let running = engine::Running::resume(record, t.0.notes.clone(), || {});
            running.cancel();
            let start = Instant::now();
            while !running.is_done() && start.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(10));
            }
            ended = running.is_done();
            resumed = Some(running);
            stop.store(true, Ordering::Relaxed);
        }
    })
    .unwrap();
    let mut running = resumed.unwrap();
    wait(|| running.is_done());
    assert_eq!(running.finished().unwrap().status, Status::Cancelled);
    assert!(ended, "Stop had to wait for the comparison");
    assert!(warning);
}

#[test]
fn a_short_save_failure_is_retried_before_reporting_progress() {
    let t = setup("retry");
    let mut release = None;
    let mut persisted = false;
    run(&t.0, &t.1, &AtomicBool::new(false), |c| {
        if c.attempts.is_empty() {
            let path = c.path.clone();
            fs::rename(&path, path.with_extension("old")).unwrap();
            fs::create_dir(&path).unwrap();
            release = Some(std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(60));
                fs::remove_dir(path).unwrap();
            }));
        } else if c.attempts.len() == 1 && c.attempts[0].status == Status::Running {
            persisted = Comparison::read(&c.path).is_ok();
        }
    })
    .unwrap();
    release.unwrap().join().unwrap();
    assert!(persisted);
}

#[test]
fn stop_before_the_default_reference_keeps_the_first_two_results() {
    let mut t = setup("last-reference");
    t.1.solvers = vec![Faer, Amg, Mkl];
    let stop = AtomicBool::new(false);
    let c = run(&t.0, &t.1, &stop, |c| {
        if c.attempts.len() == 3 {
            stop.store(true, Ordering::Relaxed);
        }
    })
    .unwrap();
    assert_eq!(c.reference.as_deref(), Some("faer"));
    assert_eq!(c.rows[1].largest.as_ref().unwrap().difference, 0.5);
}

#[test]
fn a_connection_is_not_a_folder() {
    let t = setup("connection");
    let c = t.go();
    assert!(c.rows[1].notes.join(" ").contains("An SA/2D connection"));
    assert_eq!(t.starts(), "mkl\namg\n");
}

#[test]
fn different_windows_name_the_reference_and_the_solver() {
    let t = setup("windows");
    let earlier = super::on(&super::TIMES, "01Jan2024 21:00:00", "02Jan2024 01:00:00");
    fs::write(t.0.input.with_file_name("a"), super::mixed().bytes()).unwrap();
    fs::write(t.0.input.with_file_name("b"), earlier.bytes()).unwrap();
    let notes = t.go().rows[1].notes.join(" ");
    assert!(
        notes.contains("different times")
            && notes.contains("the reference 2024")
            && notes.contains(&format!("{} 2024", Faer.label())),
        "{notes}"
    );
}

#[test]
fn stop_before_any_solver_starts() {
    let t = setup("early");
    assert_eq!(
        run(&t.0, &t.1, &AtomicBool::new(true), |_| {}).unwrap_err(),
        "Stopped."
    );
}

#[test]
fn stop_during_engine_checks_precedes_reference_selection() {
    let mut t = setup("stop-check");
    t.1.reference = Some(Reference::Solver(Faer));
    let stop = AtomicBool::new(false);
    let file = t.0.input.with_file_name("checking");
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            wait(|| file.exists());
            stop.store(true, Ordering::Relaxed);
        });
        run(&t.0, &t.1, &stop, |_| {})
    });
    assert_eq!(result.unwrap_err(), "Stopped.");
    assert!(!t.0.input.with_file_name("starts").exists());
}

#[test]
fn settings_failure_identifies_the_folder() {
    let t = setup("settings");
    fs::write(&t.0.notes, "file").unwrap();
    let message = engine::run(&t.0, &AtomicBool::new(false), |_| {})
        .message
        .unwrap();
    assert!(
        message.contains("This run could not be noted in your settings."),
        "{message}"
    );
}

#[cfg(windows)]
#[test]
fn another_program_can_release_the_settings_file_during_retry() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = setup("retry-lock");
    fs::create_dir(&t.0.notes).unwrap();
    let file = fs::File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(t.0.notes.join("solvers.lock"))
        .unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(40));
        drop(file);
    });
    let result = run(&t.0, &t.1, &AtomicBool::new(false), |_| {});
    release.join().unwrap();
    assert!(result.is_ok(), "{:?}", result.err());
}

#[test]
fn later_success_clears_the_unsaved_warning() {
    let t = setup("intermittent");
    let mut warned = false;
    let c = run(&t.0, &t.1, &AtomicBool::new(false), |c| {
        if c.attempts.is_empty() {
            fs::rename(&c.path, c.path.with_extension("old")).unwrap();
            fs::create_dir(&c.path).unwrap();
        } else if !warned && c.unsaved.is_some() {
            fs::remove_dir(&c.path).unwrap();
            warned = true;
        }
    })
    .unwrap();
    assert!(warned && c.unsaved.is_none());
    assert!(Comparison::read(&c.path).unwrap().finished);
}

#[test]
fn a_reader_rechecks_before_calling_a_running_attempt_unknown() {
    let t = setup("look-again");
    let mut seen = None;
    run(&t.0, &t.1, &AtomicBool::new(false), |c| {
        if seen.is_none() && c.attempts.len() == 1 && c.attempts[0].status == Status::Running {
            let path = c.path.with_extension("copy");
            fs::write(&path, serde_json::to_vec(c).unwrap()).unwrap();
            let file = fs::File::open(&path).unwrap();
            let relock = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(10));
                file.try_lock_shared().unwrap();
                file
            });
            seen = Some(Comparison::read(&path).unwrap().attempts[0].status);
            drop(relock.join().unwrap());
        }
    })
    .unwrap();
    assert_eq!(seen, Some(Status::Running));
}

#[cfg(windows)]
fn abandoned() -> (Trial, engine::Record) {
    let t = setup("stop");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "solvers::stop_reaches_a_recovered_solver_during_a_comparison",
        ])
        .env("COMPARE_RECOVERY", t.0.input.parent().unwrap())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(17));
    let found = engine::reopen(&t.0.runs_dir, &t.0.notes).pop();
    assert_eq!(found.as_ref().unwrap().status, Status::Running);
    (t, found.unwrap())
}

#[cfg(windows)]
#[test]
fn a_recovered_solver_reserves_the_slot_until_it_ends() {
    let (t, record) = abandoned();
    let mut watcher = engine::Running::resume(record, t.0.notes.clone(), || {});
    let file = fs::File::open(t.0.notes.join("solvers.lock")).unwrap();
    let start = Instant::now();
    let locked = loop {
        match file.try_lock() {
            Err(fs::TryLockError::WouldBlock) => break true,
            Ok(()) => file.unlock().unwrap(),
            Err(e) => panic!("{e}"),
        }
        if start.elapsed() > Duration::from_secs(2) {
            break false;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    watcher.cancel();
    wait(|| watcher.is_done());
    assert_eq!(watcher.finished().unwrap().status, Status::Cancelled);
    assert!(locked);
    file.try_lock().unwrap();
}

#[test]
fn engine_072_reports_execution_in_the_comparison() {
    let cases: Vec<(serde_json::Value, Option<String>, Option<String>)> =
        serde_json::from_str(include_str!("../data/execution.json")).unwrap();
    for (report, what, card) in cases {
        let mut t = setup(&report.to_string());
        t.1.solvers = vec![GpuAmg];
        let c = t.go();
        assert_eq!(c.graphics_card, card, "{report}");
        assert_eq!(c.attempts[0].threads, Some(2));
        assert_eq!(
            c.attempts[0].execution_backend.as_deref(),
            report["execution_backend"].as_str()
        );
        let text = Comparison::read(&c.path).unwrap().text();
        if let Some(what) = what {
            assert!(text.contains(&what), "{text}");
        } else {
            assert!(!text.contains(" solved "), "{text}");
        }
    }
}

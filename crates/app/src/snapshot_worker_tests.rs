use super::*;
use crate::{
    snapshot_tests::project,
    tests::{one_window, with_hec_ras},
};
use ras_gui_core::native::{CHANGED, HecRas, Release, Texts};
use std::time::Duration;

impl Service {
    /// What the snapshots say that were made so far.
    pub(crate) fn texts(&self) -> Vec<String> {
        let (tx, rx) = channel();
        self.send(move |w| {
            let numbers = 1..=w.store.state().0.unwrap_or(0);
            let texts =
                numbers.filter_map(|n| Some(w.store.get(n).ok()?.value["text"].to_string()));
            tx.send(texts.collect()).unwrap();
        });
        rx.recv_timeout(Duration::from_secs(20)).unwrap()
    }

    /// What a snapshot says of a plan now.
    pub(crate) fn of_plan(&self, plan: &str) -> String {
        let (tx, rx) = channel();
        let r = Request::parse(json!({"kind": "run", "plan": plan})).unwrap();
        self.send(move |w| {
            let said = w.request(&r).map(|a| a.value["text"].to_string());
            tx.send(said).unwrap()
        });
        rx.recv_timeout(Duration::from_secs(20)).unwrap().unwrap()
    }
}

/// A run can be silent for long, and then nobody else tells how it stands by now.
#[test]
fn a_snapshot_says_what_is_so_when_it_is_made() {
    let _window = one_window();
    let app = project("snapshot-now");
    let service = &app.agent.snapshots;
    let silent = Arc::new(Mutex::new("Computing 34 %"));
    let now = silent.clone();
    service.send(move |w| {
        w.start("p01-mkl", "p01", "Requested Intel MKL", "", 0);
        w.progress("p01-mkl", move || (*now.lock().unwrap()).into(), false);
    });
    assert!(service.of_plan("p01").contains("Computing 34 %"));
    *silent.lock().unwrap() = "Computing 34 %, No news for 5 min";
    assert!(service.of_plan("p01").contains("No news for 5 min"));
}

/// Has HEC-RAS compute plans of a project from [`with_hec_ras`].
fn order(app: &crate::App, dir: &Path, plans: &[&str]) -> Order {
    let plans: Vec<_> = plans.iter().map(|n| dir.join(format!("M.{n}"))).collect();
    let project = dir.join("M.prj");
    Order {
        mesh: Default::default(),
        texts: Texts::of(&project, &plans[0]),
        project,
        runs_dir: dir.join("fast-unsteady-runs"),
        // HEC-RAS gets a copy of all that is in the project's folder.
        notes: dir.with_extension("notes"),
        plans,
        task: Task::Compute,
        hec_ras: Ok(HecRas {
            release: Release {
                name: "6.6".into(),
                exe: PathBuf::new(),
            },
            python: app.engine.as_ref().unwrap().exe.clone(),
        }),
        precompute: None,
        named: None,
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn end_of(mut work: native::Work) -> Result<(), String> {
    let mut end = None;
    wait("its end", || {
        end = work.finished();
        end.is_some()
    });
    wait("it clears up", || work.is_done());
    end.unwrap()
}

/// Something is in the way of the files of the first plan, so HEC-RAS does not begin with those after it.
#[cfg(windows)]
#[test]
fn a_plan_whose_files_wait_is_told_once_and_with_the_reason() {
    let _window = one_window();
    for (plans, told) in [
        (
            &["p07"][..],
            &["The files of the run could not be kept yet."][..],
        ),
        (
            &["p07", "p04", "p05"],
            &[
                "did not begin",
                "3 runs ended. 0 completed, 2 failed, 0 refused, 0 stopped, 0 unknown, 1 not kept yet. \
                 HEC-RAS showed 0 message boxes. Files that are not kept yet need attention: see Runs.",
            ],
        ),
    ] {
        let beside = std::env::temp_dir().join("ras-gui-snapshot-waits");
        let _ = std::fs::remove_dir_all(&beside);
        let (app, dir) = with_hec_ras("snapshot-waits/model");
        let text = std::fs::read_to_string(dir.join("M.p04")).unwrap();
        std::fs::write(dir.join("M.p07"), text.replace("04", "07")).unwrap();
        let service = &app.agent.snapshots;
        service.group(plans.iter().map(|p| native_key(p)).collect());
        let mut order = order(&app, &dir, plans);
        order.texts = Texts::default();
        let (runs_dir, project) = (order.runs_dir.clone(), order.project.clone());
        let notes = order.notes.clone();
        let made = runs_dir.join("hec-ras");
        let work = service.native(order, &egui::Context::default());
        wait("HEC-RAS", || beside.join("hec-ras.pid").exists());
        let mut folders = std::fs::read_dir(&made).unwrap().flatten();
        let first = |name: &std::ffi::OsStr| name.to_string_lossy().starts_with("M.p07-");
        let folder = folders.find(|e| first(&e.file_name())).unwrap().path();
        std::fs::create_dir(folder.join("M.p07.hdf")).unwrap();
        // Another window computes the plan too, begins later and is done before.
        let record = std::fs::read(folder.join("run.json")).unwrap();
        let mut other: Value = serde_json::from_slice(&record).unwrap();
        let job = other["attempt"].as_str().unwrap()[..32].to_owned();
        other["attempt"] = format!("{}-p07", "b".repeat(32)).into();
        other["started_ms"] = 9_999_999_999_999_u64.into();
        (other["status"], other["ended"], other["error"]) =
            ("written".into(), true.into(), Value::Null);
        let its = made.join("M.p07-9999999999999");
        std::fs::create_dir(&its).unwrap();
        std::fs::write(its.join("run.json"), other.to_string()).unwrap();
        std::fs::write(beside.join("go"), "").unwrap();
        assert_eq!(end_of(work), Ok(()));
        let texts = service.texts();
        assert_eq!(texts.len(), told.len(), "{texts:?}");
        for (text, words) in texts.iter().zip(told) {
            assert!(text.contains(words), "{text}");
        }
        // The way is free at the very end, but nobody has finished the run.
        let place = folder.join("M.p07.hdf");
        std::fs::remove_dir(&place).unwrap();
        let copies = std::fs::read_dir(&beside).unwrap().flatten();
        let mut made = copies.map(|e| e.path().join("M.p07.hdf"));
        let made = made.find(|p| p.is_file()).unwrap();
        std::fs::copy(made, &place).unwrap();
        let runs = listed(&runs_dir, &project, &notes);
        service.group([native_key("p07")].into());
        service.send(move |w| w.native_end("p07", &job, None, runs));
        let texts = service.texts();
        assert_eq!(texts.len(), told.len() + 1);
        let last = texts.last().unwrap();
        assert!(
            last.contains("The files of the run could not be kept yet."),
            "{last}"
        );
        std::fs::remove_file(place).unwrap();
        // A person doesn't want to wait for them.
        let mut runs = listed(&runs_dir, &project, &notes);
        let left = runs.remove(runs.iter().position(|r| r.waits).unwrap());
        let left = left.leave(&notes);
        let (tx, rx) = channel();
        service.send(move |w| tx.send(w.hec(&left).outcome).unwrap());
        let outcome = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(outcome, "The files of the run were not kept.");
        drop(app);
        crate::tests::remove(beside);
    }
}

/// Nothing was begun then, and the window asks about the plan again.
#[test]
fn a_model_that_was_changed_is_no_failed_run() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("snapshot-changed");
    let service = &app.agent.snapshots;
    let plan = dir.join("M.p04");
    let mut order = order(&app, &dir, &["p04"]);
    let text = std::fs::read_to_string(&plan).unwrap();
    std::fs::write(&plan, text + "Changed=1\n").unwrap();
    let begin = |order: &Order| end_of(service.native(order.clone(), &egui::Context::default()));
    let (changed, other) = (native_key("p04"), "p01-mkl");
    let ends = || {
        service.send(move |w| {
            w.finish(other, Status::Written, Facts::default(), None, None);
        })
    };

    service.group([changed.clone()].into());
    assert_eq!(begin(&order), Err(CHANGED.into()));
    assert_eq!(service.texts(), Vec::<String>::new());
    // With another run, whichever is over first.
    for before in [true, false] {
        service.group([changed.clone(), other.into()].into());
        if before {
            ends();
        }
        assert_eq!(begin(&order), Err(CHANGED.into()));
        if !before {
            ends();
        }
    }
    let texts = service.texts();
    assert_eq!(texts.len(), 2, "{texts:?}");
    for text in texts {
        assert!(
            text.contains("1 runs ended. 1 completed, 0 failed, 0 refused, 0 stopped, 0 unknown."),
            "{text}"
        );
    }

    // The plan is asked for again, and is over, before the first time is looked at.
    let (go, wait) = channel::<()>();
    service.send(move |_| {
        let _ = wait.recv_timeout(Duration::from_secs(40));
    });
    for end in [Err(CHANGED.into()), Ok(())] {
        service.group([changed.clone(), other.into()].into());
        assert_eq!(begin(&order), end);
        ends();
        order.texts = Texts::of(&order.project, &plan);
    }
    go.send(()).unwrap();
    let texts = service.texts();
    assert_eq!(texts.len(), 4, "{texts:?}");
    for (text, runs) in texts[2..].iter().zip([1, 2]) {
        let counted = format!("{runs} runs ended. {runs} completed, 0 failed");
        assert!(text.contains(&counted), "{text}");
    }
    drop(app);
    crate::tests::remove(order.notes);
    crate::tests::remove(dir);
}

#[test]
fn access_and_project_are_checked_again_before_answering() {
    let _window = one_window();
    let app = project("snapshot-access");
    let service = &app.agent.snapshots;
    for reason in ["access", "changed", "opening"] {
        let route = service.route();
        let (reply, rx) = channel();
        let (resume, hold) = channel();
        service.send(move |_| {
            let _ = hold.recv_timeout(Duration::from_secs(15));
        });
        service.opening(reason == "opening");
        assert!(route(&Message::Call {
            command: Command::Snapshot(Box::new(Request::parse(json!({"kind":"list"})).unwrap())),
            arguments: json!({}),
            name: "snapshot".into(),
            reply,
        }));
        match reason {
            "access" => service.disconnect(),
            "changed" => service.0.lock().unwrap().generation += 1,
            _ => service.opening(false),
        }
        resume.send(()).unwrap();
        assert!(
            rx.recv_timeout(Duration::from_secs(20)).unwrap().is_err(),
            "{reason}"
        );
    }
}

#[test]
fn a_run_with_a_record_also_reports_a_save_failure_immediately() {
    let _window = one_window();
    let app = project("snapshot-notice");
    let service = &app.agent.snapshots;
    let (tx, rx) = channel();
    service.send(move |w| {
        let folder = w.runs[0].folder.clone();
        w.auto(
            Facts::default(),
            Some(folder.join("missing.hdf")),
            Some(&folder),
        );
    });
    service.send(move |_| tx.send(()).unwrap());
    rx.recv_timeout(Duration::from_secs(20)).unwrap();
    assert!(
        service
            .reports()
            .iter()
            .any(|(name, r)| name == "automatic snapshot" && r.is_err())
    );
}

#[test]
fn the_velocity_explanation_is_our_own() {
    let _window = one_window();
    let app = project("snapshot-speed");
    let (tx, rx) = channel();
    app.agent.snapshots.send(move |w| {
        let r = Request::parse(json!({"kind":"map","run":"turned","quantity":"velocity"})).unwrap();
        let answer = w.request(&r).unwrap();
        tx.send(answer.value["text"].clone()).unwrap();
    });
    let text = rx.recv_timeout(Duration::from_secs(20)).unwrap();
    assert!(
        text.as_str()
            .unwrap()
            .contains("\nVelocity is the highest speed")
    );
}

#[test]
fn opening_elsewhere_does_not_end_a_running_list() {
    use crate::{App, Settings, tests::open};
    let _window = one_window();
    let history = |service: &Service| {
        let (tx, rx) = channel();
        service.send(move |w| {
            let list = w.store.list(None).unwrap();
            tx.send(list.value["items"].clone()).unwrap();
        });
        rx.recv_timeout(Duration::from_secs(20)).unwrap()
    };
    if let Some(file) = std::env::var_os("SNAPSHOT_OTHER_WINDOW") {
        let mut app = App::new(Settings::default());
        open(&mut app, Path::new(&file));
        assert_eq!(history(&app.agent.snapshots), json!([]));
        return;
    }
    let app = project("snapshot-active-list");
    let service = &app.agent.snapshots;
    let keys = ["p11-mkl", "p12-mkl", "p13-mkl"];
    service.group(keys.map(String::from).into());
    assert_eq!(history(service), json!([]));
    let project = app.project.as_ref().unwrap();
    let temp = project.dir().join("other-temp");
    std::fs::create_dir(&temp).unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "snapshots::tests::opening_elsewhere_does_not_end_a_running_list",
        ])
        .env("SNAPSHOT_OTHER_WINDOW", &project.path)
        .env("COMPUTERNAME", format!("test-{}", std::process::id()))
        .env("TEMP", &temp)
        .env("TMP", &temp)
        .env("TMPDIR", &temp)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&child.stdout);
    assert!(child.status.success() && log.contains("1 passed"), "{log}");
    assert_eq!(history(service), json!([]));
    service.send(move |w| {
        for key in keys {
            w.finish(key, Status::Written, Facts::default(), None, None);
        }
    });
    let items = history(service);
    assert_eq!(items.as_array().unwrap().len(), 1);
    let (tx, rx) = channel();
    service.send(move |w| {
        let end = w.store.get(1).unwrap();
        tx.send(end.value["facts"]["counts"]["completed"].clone())
            .unwrap();
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(20)).unwrap(), 3);
}

#[test]
fn engine_072_execution_in_runs_snapshots_and_agent_answers() {
    use egui_kittest::kittest::Queryable as _;
    let _window = one_window();
    let mut app = project("execution");
    app.runs.retain(|r| r.folder.ends_with("turned"));
    app.below = Some(crate::Tab::Runs);
    let mut h = crate::tests::harness(app);
    let cases: Vec<(Value, Option<String>, Option<String>)> =
        serde_json::from_str(include_str!("../../core/tests/data/execution.json")).unwrap();
    for (report, what, _) in cases {
        let r = &mut h.state_mut().runs[0];
        r.report = report;
        r.arguments = vec!["--solver".into(), "gpu-amg".into()];
        let r = r.clone();
        let run = name(&r.folder);
        let name = r.solver_text().unwrap();
        assert!(!name.contains("solved"), "{name}");
        h.run_steps(4);
        h.get_by_label(&results_panel::run_name(&r));
        let ctx = h.ctx.clone();
        let mut ask = |command| h.state_mut().perform(command, &ctx).unwrap().value;
        let status = ask(Command::RunStatus { run: Some(run) });
        let state = ask(Command::ProjectState);
        assert_eq!(status["execution"], json!(what));
        assert_eq!(state["runs"][0]["execution"], json!(what));
        let (tx, rx) = channel();
        h.state()
            .agent
            .snapshots
            .send(move |w| tx.send(w.engine_facts(&r)).unwrap());
        let f = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(f.solver, name);
        assert_eq!(
            f.notes
                .iter()
                .filter(|s| s.contains("solved"))
                .collect::<Vec<_>>(),
            what.iter().collect::<Vec<_>>()
        );
        if let Some(what) = what {
            assert_eq!(h.query_all_by_label(&what).count(), 1);
            if what.contains("all 7") {
                crate::tests::picture(&mut h, "processor only");
            }
        }
    }
}

#[test]
fn refusal_reasons_keep_their_order() {
    let _window = one_window();
    let app = project("snapshot-refused");
    let (tx, rx) = channel();
    app.agent.snapshots.send(move |w| {
        let mut record = w
            .runs
            .iter()
            .find(|r| r.folder.ends_with("failure"))
            .unwrap()
            .clone();
        record.status = Status::Refused;
        record.message = Some("An SA/2D connection has a weir.\nA structure breaches.".into());
        tx.send(w.engine_facts(&record)).unwrap();
    });
    let facts = rx.recv_timeout(Duration::from_secs(20)).unwrap();
    assert!(facts.lines.is_empty(), "{:?}", facts.lines);
    assert_eq!(
        facts.reason,
        "An SA/2D connection has a weir. A structure breaches."
    );
}

#[test]
fn a_list_keeps_the_first_snapshot_even_if_another_window_tries_to_save() {
    let _window = one_window();
    let app = project("snapshot-reserve");
    let service = &app.agent.snapshots;
    let keys = ["p11-mkl", "p12-mkl"];
    service.group(keys.map(String::from).into());
    let (tx, rx) = channel();
    service.send(move |w| {
        let mut other = Store::open(&w.project.path);
        let saved = other.save(1, "other", &json!({}), b"image").is_ok();
        for key in keys {
            w.finish(key, Status::Written, Facts::default(), None, None);
        }
        let record = w.store.get(1).unwrap();
        tx.send((saved, record.value["facts"]["counts"]["completed"].clone()))
            .unwrap();
        drop(other);
    });
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(20)).unwrap(),
        (false, json!(2))
    );
}

#[cfg(windows)]
#[test]
fn a_run_found_again_gets_its_own_snapshot() {
    let _window = one_window();
    let mut app = project("snapshot-recovered");
    let record = app
        .runs
        .iter_mut()
        .find(|r| r.folder.ends_with("failure"))
        .unwrap();
    record.status = Status::Running;
    app.watch_runs(&egui::Context::default());
    let start = std::time::Instant::now();
    while app.running[0].run.finished().is_none() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(10));
    }
    let (tx, rx) = channel();
    app.agent.snapshots.send(move |w| {
        tx.send(w.store.list(None).unwrap().value["items"].clone())
            .unwrap();
    });
    let items = rx.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["run"], "failure");
}

#[test]
fn automatic_snapshot_ignores_project_move_after_save() {
    let _window = one_window();
    let app = project("snapshot-moved-after-save");
    let dir = app.project.as_ref().unwrap().dir().to_owned();
    let moved = dir.with_file_name(format!(
        "{}-moved",
        dir.file_name().unwrap().to_string_lossy()
    ));
    let _ = std::fs::remove_dir_all(&moved);
    let (tx, rx) = channel();
    let (from, to) = (dir.clone(), moved.clone());
    app.agent.snapshots.send(move |w| {
        w.after_save = Some(Box::new(move || {
            std::fs::rename(&from, &to).unwrap();
        }));
        let f = w.base("p01", "p01-faer".into(), "faer", "0.7", 1, Status::Failed);
        w.auto(f, None, None);
        tx.send(w.notice.clone()).unwrap();
    });
    let notice = rx.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(
        notice, None,
        "moving the project after saving an automatic snapshot must not raise a notice"
    );
    let saved = Store::open(&moved.join("M.prj")).get(1);
    assert!(
        saved.is_ok(),
        "saved snapshot should exist in the moved folder: {saved:?}"
    );
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&moved);
}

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
}

/// Nothing was begun then, and the window asks about the plan again.
#[test]
fn a_model_that_was_changed_is_no_failed_run() {
    let _window = one_window();
    let (app, dir) = with_hec_ras("snapshot-changed");
    let service = &app.agent.snapshots;
    let [project, plan] = ["M.prj", "M.p04"].map(|f| dir.join(f));
    let mut order = Order {
        texts: Texts::of(&project, &plan),
        project,
        runs_dir: dir.join("fast-unsteady-runs"),
        plans: vec![plan.clone()],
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
    };
    let text = std::fs::read_to_string(&plan).unwrap();
    std::fs::write(&plan, text + "Changed=1\n").unwrap();
    let begin = |order: &Order| {
        let mut work = service.native(order.clone(), &egui::Context::default());
        let start = std::time::Instant::now();
        let end = loop {
            if let Some(end) = work.finished() {
                break end;
            }
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(10));
        };
        while !work.is_done() {
            std::thread::sleep(Duration::from_millis(10));
        }
        end
    };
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
    std::fs::remove_dir_all(dir).unwrap();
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

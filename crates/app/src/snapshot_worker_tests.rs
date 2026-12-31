use super::*;
use crate::{snapshot_tests::project, tests::one_window};
use std::time::Duration;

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
fn earlier_runs_do_not_finish_a_restarted_list() {
    let _window = one_window();
    let app = project("snapshot-previous");
    let (tx, rx) = channel();
    app.agent.snapshots.send(move |w| {
        let old = w.project.runs_dir().join("hec-ras/M.p02-10");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("run.json"), "unreadable").unwrap();
        for r in &mut w.runs {
            r.started_unix = 1;
        }
        w.jobs.begin(["p01-mkl".into(), native_key("p02")].into());
        w.recover();
        let end = w.store.get(w.store.state().0.unwrap()).unwrap();
        tx.send(end.value["facts"]["counts"]["unknown"].clone())
            .unwrap();
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(20)).unwrap(), 2);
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
        let mut record = w.runs[0].clone();
        record.status = Status::Refused;
        record.message = Some("An SA/2D connection has a weir.\nA structure breaches.".into());
        tx.send(w.engine_facts(&record).reason).unwrap();
    });
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(20)).unwrap(),
        "An SA/2D connection has a weir. A structure breaches."
    );
}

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
        w.jobs
            .begin(["p01-mkl".into(), native_key("p02")].into(), true);
        w.recover();
        let end = w.store.get(w.store.state().0.unwrap()).unwrap();
        tx.send(end.value["facts"]["counts"]["unknown"].clone())
            .unwrap();
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(20)).unwrap(), 2);
}

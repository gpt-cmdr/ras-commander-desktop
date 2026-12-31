use super::*;
use std::fs;

pub(super) fn pause(at: &str, req: &Request) {
    if std::env::var("RECORD_TEST").as_deref() == Ok(at) {
        fs::write(req.input.with_extension("ready"), at).unwrap();
        std::thread::sleep(Duration::from_secs(30));
    }
}
fn request(root: PathBuf) -> Request {
    let exe = std::env::current_exe().unwrap();
    Request {
        engine: Engine::new(
            exe.parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("examples/fake_engine.exe"),
        ),
        input: root.join("M.p01.tmp.hdf"),
        companions: Companions::default(),
        runs_dir: root.join("runs"),
        notes: root.join("notes"),
        plan: "p01".into(),
        choice: Choice {
            solver: Solver::Faer,
            version: None,
            opt_in: OptIn::default(),
            follow_ras: false,
        },
        threads: 1,
        progress: false,
    }
}
#[test]
fn helper() {
    if let Some(dir) = std::env::var_os("RECORD_ROOT") {
        run(&request(dir.into()), &AtomicBool::new(false), |_| {});
    }
}
fn setup(name: &str) -> Request {
    let root = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("forced end {name}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir(&root).unwrap();
    let req = request(root);
    fs::write(&req.input, "ok").unwrap();
    req
}
fn wait(done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(30));
    }
}
fn interrupted(at: &str) -> Request {
    let req = setup(at);
    let at = at.split_once('-').map_or(at, |(step, _)| step);
    if matches!(at, "working" | "spawned") {
        fs::write(&req.input, "hold").unwrap();
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "engine::crash_tests::helper"])
        .env("RECORD_TEST", at)
        .env("RECORD_ROOT", req.input.parent().unwrap())
        .spawn()
        .unwrap();
    wait(|| req.input.with_extension("ready").exists());
    child.kill().unwrap();
    child.wait().unwrap();
    req
}
fn folder(req: &Request) -> PathBuf {
    fs::read_dir(&req.runs_dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
}
fn read(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}
fn state(req: &Request) -> Value {
    let runs = reopen(&req.runs_dir, &req.notes);
    assert_eq!(runs.len(), 1);
    serde_json::to_value(&runs[0]).unwrap()
}
#[test]
fn before() {
    let req = interrupted("before");
    assert!(history(&req.runs_dir).is_empty());
    assert!(!folder(&req).join(PARTIAL).exists());
}
#[test]
fn starting() {
    let req = interrupted("starting");
    let p = folder(&req).join("run.json");
    assert_eq!(read(&p)["status"], "starting");
    assert_eq!(fs::read_dir(&req.notes).unwrap().count(), 1);
    assert_eq!(state(&req)["status"], "unknown");
    assert!(!folder(&req).join(PARTIAL).exists());
}
#[test]
fn complete() {
    let req = interrupted("complete");
    let p = folder(&req).join("run.json");
    let mut r = read(&p);
    r["later"] = json!({"x":42});
    fs::write(&p, r.to_string()).unwrap();
    let s = state(&req);
    assert_eq!(s["status"], "written");
    assert!(s["exit_code"].is_null());
    assert_eq!(read(&p)["later"], r["later"]);
    assert!(s["message"].is_string());
}
#[test]
fn spawned() {
    live("spawned");
}
#[test]
fn working() {
    live("working");
}
fn live(at: &str) {
    let req = interrupted(at);
    let dir = folder(&req);
    let p = dir.join("run.json");
    wait(|| dir.join(PARTIAL).exists());
    let original = read(&p);
    assert_eq!(
        original["status"],
        if at == "working" {
            "running"
        } else {
            "starting"
        }
    );
    let copy = dir
        .parent()
        .unwrap()
        .with_file_name("copy")
        .join(dir.file_name().unwrap());
    fs::create_dir_all(&copy).unwrap();
    fs::copy(&p, copy.join("run.json")).unwrap();
    let mut other = req.clone();
    other.runs_dir = copy.parent().unwrap().into();
    assert_eq!(state(&other)["status"], "unknown");
    other.runs_dir = req.runs_dir.clone();
    other.notes = copy;
    assert_eq!(state(&other)["status"], "unknown");
    if at == "working" {
        for (name, val) in [
            ("created", json!(1)),
            ("program", json!(dir.join("fake_engine.exe"))),
            ("computer", json!("elsewhere")),
        ] {
            let mut r = original.clone();
            r[name] = val;
            fs::write(&p, r.to_string()).unwrap();
            let unknown = state(&req);
            assert_eq!(unknown["status"], "unknown");
            assert!(unknown["output"].is_null());
        }
        fs::write(&p, original.to_string()).unwrap();
    }
    assert_eq!(state(&req)["status"], "running");
    fs::write(dir.join("go"), "").unwrap();
    wait(|| state(&req)["status"] == "written");
}
#[test]
fn future() {
    let req = setup("future");
    let r = run(&req, &AtomicBool::new(false), |_| {});
    let p = r.folder.join("run.json");
    let mut v = read(&p);
    v["status"] = json!("later");
    assert!(v["wall_seconds"].is_number());
    fs::write(p, v.to_string()).unwrap();
    let bad = req.runs_dir.join("bad");
    fs::create_dir(&bad).unwrap();
    fs::write(bad.join("run.json"), "{").unwrap();
    let s = state(&req);
    assert_eq!(s["status"], "unknown");
    assert!(s["output"].is_null());
    assert!(s["wall_seconds"].is_null());
}
#[test]
fn linked() {
    let req = setup("linked");
    let other = req.runs_dir.with_file_name("elsewhere");
    fs::create_dir(&other).unwrap();
    assert!(
        Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&req.runs_dir)
            .arg(&other)
            .status()
            .unwrap()
            .success()
    );
    let r = run(&req, &AtomicBool::new(false), |_| {});
    assert_eq!(r.status, Status::Failed);
    assert_eq!(fs::read_dir(other).unwrap().count(), 0);
}
#[test]
fn note_cannot_be_written() {
    let req = setup("blocked");
    fs::write(&req.notes, "").unwrap();
    let r = run(&req, &AtomicBool::new(false), |_| {});
    assert_eq!(r.status, Status::Failed);
    assert!(!r.folder.join("engine.log").exists());
}
#[test]
#[ignore = "timing"]
fn timing() {
    let req = setup("timing");
    let r = run(&req, &AtomicBool::new(false), |_| {});
    let data = fs::read(r.folder.join("run.json")).unwrap();
    for n in 1..2000 {
        let dir = req.runs_dir.join(n.to_string());
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("run.json"), &data).unwrap();
    }
    for _ in 0..7 {
        let start = Instant::now();
        assert_eq!(reopen(&req.runs_dir, &req.notes).len(), 2000);
        println!("2000 runs {:?}", start.elapsed());
    }
}

#[test]
fn stop_rechecks_the_process_and_keeps_the_partial_files() {
    let req = interrupted("working-stop");
    let dir = folder(&req);
    wait(|| dir.join(PARTIAL).exists());
    let record = reopen(&req.runs_dir, &req.notes).pop().unwrap();
    assert_eq!(record.status, Status::Running);
    let note = recovery::note_path(&record, &req.notes).unwrap();
    let local = read(&note);
    for (field, wrong) in [
        ("created", json!(1)),
        ("program", json!(dir.join("fake_engine.exe"))),
    ] {
        let mut forged = record.clone();
        forged.extra.insert(field.into(), wrong.clone());
        let mut altered = local.clone();
        altered["identity"][field] = wrong;
        fs::write(&note, altered.to_string()).unwrap();
        let mut run = Running::resume(forged, req.notes.clone(), || {});
        run.cancel();
        wait(|| run.is_done());
        assert_eq!(run.finished().unwrap().status, Status::Unknown);
        fs::write(&note, local.to_string()).unwrap();
        assert_eq!(state(&req)["status"], "running");
    }
    let mut run = Running::resume(record, req.notes.clone(), || {});
    run.cancel();
    wait(|| run.is_done());
    assert_eq!(run.finished().unwrap().status, Status::Cancelled);
    assert!(dir.join(PARTIAL).is_file());
    assert!(!note.exists());
}
#[test]
fn read_only_record_is_whole_and_retried() {
    let req = interrupted("complete-readonly");
    let p = folder(&req).join("run.json");
    let old = fs::metadata(&p).unwrap().permissions();
    let mut ro = old.clone();
    ro.set_readonly(true);
    fs::set_permissions(&p, ro).unwrap();
    let r = reopen(&req.runs_dir, &req.notes).pop().unwrap();
    fs::set_permissions(&p, old).unwrap();
    assert!(r.unsaved.is_some());
    assert_eq!(read(&p)["status"], "running");
    assert_eq!(state(&req)["status"], "written");
    assert_eq!(fs::read_dir(req.notes).unwrap().count(), 0);
}
#[test]
fn unfinished_files_stay() {
    let req = interrupted("complete-half");
    let dir = folder(&req);
    fs::write(dir.join("report.json"), "{").unwrap();
    let s = state(&req);
    assert_eq!(s["status"], "unknown");
    assert!(s["output"].is_null());
    assert!(dir.join("report.json").exists());
}
#[test]
fn cannot_write_first_record() {
    let req = setup("first");
    let mut r = begun(&req);
    r.folder = new_folder(&req, r.started_unix).unwrap();
    fs::create_dir(r.folder.join("run.json")).unwrap();
    let why = solve(&req, &AtomicBool::new(false), |_| {}, &mut r).unwrap_err();
    assert!(why.contains("record"));
    assert!(!r.folder.join("report.json").exists());
    assert!(!r.folder.join(PARTIAL).exists());
}

#[test]
fn reported_before_rename() {
    let req = interrupted("reported");
    let dir = folder(&req);
    assert!(dir.join(PARTIAL).exists());
    assert_eq!(state(&req)["status"], "written");
    assert!(dir.join("M.p01.hdf").exists());
    assert!(!dir.join(PARTIAL).exists());
}
#[test]
fn attempt_junction_does_not_publish() {
    let req = interrupted("reported-link");
    let dir = folder(&req);
    let other = req.runs_dir.with_file_name("outside");
    fs::rename(&dir, &other).unwrap();
    assert!(
        Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&dir)
            .arg(&other)
            .status()
            .unwrap()
            .success()
    );
    let record = fs::read(other.join("run.json")).unwrap();
    assert_eq!(state(&req)["status"], "unknown");
    assert_eq!(fs::read(other.join("run.json")).unwrap(), record);
    assert!(other.join(PARTIAL).exists());
}

#[test]
fn no_write_access_to_attempt_folder() {
    let req = interrupted("complete-protected");
    let dir = folder(&req);
    let access = |args: &[&str]| {
        assert!(
            Command::new("icacls")
                .arg(&dir)
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        )
    };
    access(&["/deny", "*S-1-1-0:(WD)"]);
    let record = reopen(&req.runs_dir, &req.notes).pop().unwrap();
    access(&["/remove:d", "*S-1-1-0"]);
    assert_eq!(record.status, Status::Written);
    let notice = record.unsaved.unwrap();
    assert!(
        notice.contains("record") && !notice.contains("os error"),
        "{notice}"
    );
    assert_eq!(state(&req)["status"], "written");
}

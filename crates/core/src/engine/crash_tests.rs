use super::*;
use crate::attempt::save;
use std::fs;

fn no_run_notes(notes: &Path) {
    assert!(
        fs::read_dir(notes)
            .unwrap()
            .all(|e| e.unwrap().file_name() == "solvers.lock")
    );
}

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
        reports: None,
        looked_at: None,
        approved: None,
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
/// A solver that goes on without a window, and the file that lets it end.
pub(crate) fn without_window(name: &str) -> (attempt::Identity, PathBuf) {
    let req = interrupted(name);
    let record = reopen(&req.runs_dir, &req.notes).pop().unwrap();
    let id = attempt::identify(record.extra["pid"].as_u64().unwrap() as u32);
    (id.unwrap(), folder(&req).join("go"))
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
    assert_eq!(
        fs::read_dir(&req.notes)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_none())
            .count(),
        1
    );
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
    assert!(s["result_sha256"].is_null());
    assert_eq!(read(&p)["later"], r["later"]);
    assert!(!s["message"].as_str().unwrap().contains("exit code"));
}
#[test]
fn spawned() {
    live("spawned");
}
#[test]
fn spawned_in_path_with_spaces_and_accents() {
    live("spawned-café naïve Δέλτα");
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
    let created = local["identity"]["created"].as_u64().unwrap();
    for (field, wrong) in [
        ("created", json!(created - 1)),
        ("created", json!(created + 1)),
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
        assert_eq!(
            attempt::identify(local["identity"]["pid"].as_u64().unwrap() as u32)
                .unwrap()
                .created,
            created
        );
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
    no_run_notes(&req.notes);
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

#[test]
fn recycled_number_that_windows_will_not_open() {
    let req = interrupted("complete-recycled");
    let record = folder(&req).join("run.json");
    let mut v = read(&record);
    let note = req.notes.join(v["attempt"].as_str().unwrap());
    let mut n = read(&note);
    v["pid"] = json!(4);
    n["identity"]["pid"] = json!(4);
    fs::write(note, n.to_string()).unwrap();
    fs::write(record, v.to_string()).unwrap();
    assert_eq!(state(&req)["status"], "written");
}
#[test]
fn casing_and_short_name() {
    let mut req = setup("spelling");
    let mixed = req.runs_dir.with_file_name("Fast-Unsteady-Runs");
    fs::create_dir(&mixed).unwrap();
    req.runs_dir = mixed.with_file_name("fast-unsteady-runs");
    let record = run(&req, &AtomicBool::new(false), |_| {});
    assert_eq!(record.status, Status::Written, "{:?}", record.message);

    let short = Command::new("cmd")
        .current_dir(mixed.parent().unwrap())
        .args(["/d", "/c", "for %I in (Fast-Unsteady-Runs) do @echo %~snxI"])
        .output()
        .unwrap();
    let leaf = String::from_utf8(short.stdout).unwrap();
    assert!(!leaf.trim().is_empty());
    req.runs_dir = mixed.with_file_name(leaf.trim());
    assert_eq!(
        run(&req, &AtomicBool::new(false), |_| {}).status,
        Status::Written
    );
    let mut req = interrupted("complete-spelling");
    req.runs_dir = req.runs_dir.with_file_name("RUNS");
    assert_eq!(state(&req)["status"], "written");
}

#[test]
fn copied_history_is_free() {
    let req = interrupted("complete-copy");
    let dir = folder(&req);
    let copy = req.runs_dir.with_file_name("copy");
    let other = copy.join(dir.file_name().unwrap());
    fs::create_dir_all(&other).unwrap();
    fs::copy(dir.join("run.json"), other.join("run.json")).unwrap();
    let r = reopen(&copy, &req.notes).pop().unwrap();
    assert!(!r.unresolved());
    assert!(r.message.unwrap().contains("another copy"));
    assert_eq!(state(&req)["status"], "written");
}

#[test]
fn one_owner_until_the_window_dies() {
    let req = setup("two-owners");
    fs::write(&req.input, "hold").unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "engine::crash_tests::helper"])
        .env("RECORD_TEST", "working")
        .env("RECORD_ROOT", req.input.parent().unwrap())
        .spawn()
        .unwrap();
    wait(|| req.input.with_extension("ready").exists());
    let path = folder(&req).join("run.json");
    let before = fs::read(&path).unwrap();
    let other = reopen(&req.runs_dir, &req.notes).pop().unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    assert_ne!(other.status, Status::Running);
    assert!(other.unresolved());
    assert!(other.message.as_deref().unwrap().contains("another window"));
    assert_eq!(fs::read(&path).unwrap(), before);
    let r = other.recheck(&req.notes);
    assert_eq!(r.status, Status::Running);
    let mut owner = Running::resume(r, req.notes.clone(), || {});
    let waiting = reopen(&req.runs_dir, &req.notes).pop().unwrap();
    assert!(waiting.other_window);
    fs::write(folder(&req).join("go"), "").unwrap();
    wait(|| owner.is_done());
    assert_eq!(owner.finished().unwrap().status, Status::Written);
    let finished = waiting.recheck(&req.notes);
    assert_eq!(finished.status, Status::Written);
    assert!(finished.output.unwrap().is_file());
}
#[test]
fn resumed_error_and_log() {
    for blocked in [false, true] {
        let req = interrupted(if blocked {
            "working-blocklog"
        } else {
            "working-log"
        });
        let dir = folder(&req);
        wait(|| dir.join(PARTIAL).exists());
        if blocked {
            fs::remove_file(dir.join("engine.log")).unwrap();
            fs::create_dir(dir.join("engine.log")).unwrap();
        }
        let record = reopen(&req.runs_dir, &req.notes).pop().unwrap();
        let mut run = Running::resume(record, req.notes.clone(), || {});
        std::thread::sleep(Duration::from_millis(250));
        fs::write(dir.join("action"), "fail").unwrap();
        fs::rename(dir.join("action"), dir.join("go")).unwrap();
        wait(|| run.is_done());
        let r = run.finished().unwrap();
        assert_eq!(r.status, Status::Failed);
        assert!(r.message.unwrap().contains("no boundary at A"));
        let name = if blocked {
            "engine.stderr"
        } else {
            "engine.log"
        };
        assert!(
            fs::read_to_string(dir.join(name))
                .unwrap()
                .contains("no boundary at A")
        );
    }
}
#[test]
fn a_running_record_cannot_offer_output() {
    let req = interrupted("complete-forged");
    let dir = folder(&req);
    let p = dir.join("run.json");
    let mut v = read(&p);
    v["output"] = json!(dir.join("M.p01.hdf"));
    fs::write(p, v.to_string()).unwrap();
    let record = history(&req.runs_dir).pop().unwrap();
    assert_eq!(record.status, Status::Unknown);
    assert!(record.output.is_none());
}
#[test]
fn a_deep_engine_path_starts_without_process_identification() {
    let mut req = setup("deep");
    let dir = req
        .input
        .parent()
        .unwrap()
        .join("long".repeat(48))
        .join("bin".repeat(24));
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("fake_engine.exe");
    fs::copy(&req.engine.exe, &exe).unwrap();
    req.engine.exe = exe;
    let record = run(&req, &AtomicBool::new(false), |_| {});
    assert_eq!(record.status, Status::Written);
    assert_eq!(
        record.unsaved.as_deref(),
        Some("Windows could not identify the solver. Keep the window open until the run ends.")
    );
}
#[test]
fn reader_never_sees_part_of_a_record() {
    let req = setup("atomic");
    let mut r = run(&req, &AtomicBool::new(false), |_| {});
    let path = r.folder.join("run.json");
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            for _ in 0..128 {
                assert_eq!(read(&path)["status"], "written");
            }
        });
        start.wait();
        for i in 0..24 {
            r.message = Some("x".repeat(5000 + i));
            save(&r.folder, 2, &r).unwrap();
        }
    });
}

#[test]
fn settlement_when_read_only_lasts_for_this_session() {
    let req = interrupted("complete-settle");
    fs::remove_file(folder(&req).join("report.json")).unwrap();
    let path = folder(&req).join("run.json");
    let record = history(&req.runs_dir).pop().unwrap();
    assert!(record.unresolved());
    let old = fs::metadata(&path).unwrap().permissions();
    let mut ro = old.clone();
    ro.set_readonly(true);
    fs::set_permissions(&path, ro).unwrap();
    let settled = record.clone().settle(&req.notes);
    fs::set_permissions(&path, old).unwrap();
    assert!(!settled.unresolved());
    assert_eq!(settled.status, Status::Unknown);
    assert!(settled.output.is_none());
    assert!(settled.unsaved.unwrap().contains("this session"));
    assert_eq!(read(&path)["status"], "running");
    assert!(record.settle(&req.notes).unsaved.is_none());
    let saved = read(&path);
    assert_eq!(saved["status"], "unknown");
    assert!(saved["settled_by_person_unix"].as_u64().unwrap() > 0);
    assert!(!reopen(&req.runs_dir, &req.notes)[0].unresolved());
    no_run_notes(&req.notes);
}

#[test]
fn resumed_threads_and_lost_watcher() {
    let req = setup("watcher");
    let mut record = begun(&req);
    record.folder = req.runs_dir;
    record.arguments = vec!["--threads".into(), "7".into()];
    let mut run = Running::resume(record, req.notes, || {});
    assert_eq!(run.threads, 7);
    wait(|| run.is_done());
    let (sender, receiver) = std::sync::mpsc::channel();
    drop(sender);
    run.done = Some(receiver);
    let lost = run.finished().unwrap();
    assert_eq!(lost.status, Status::Unknown);
    assert!(lost.wall_seconds.is_none());
}

#[test]
fn settle_live() {
    let req = interrupted("spawned-confirm");
    let r = history(&req.runs_dir).pop().unwrap().settle(&req.notes);
    fs::write(folder(&req).join("go"), "").unwrap();
    assert_eq!(r.status, Status::Running);
    assert!(r.message.unwrap().contains("still running"));
}
#[test]
fn settle_results() {
    for local in [true, false] {
        let req = interrupted(if local {
            "reported-local"
        } else {
            "reported-away"
        });
        let notes = if local {
            req.notes.clone()
        } else {
            req.notes.with_file_name("elsewhere")
        };
        let r = history(&req.runs_dir).pop().unwrap().settle(&notes);
        assert_eq!(r.status, Status::Written);
        assert!(r.output.unwrap().exists());
        if local {
            no_run_notes(&req.notes);
        }
    }
}
#[test]
fn settle_locked() {
    let req = interrupted("complete-locked");
    let r = history(&req.runs_dir).pop().unwrap();
    let lock = fs::File::open(
        recovery::note_path(&r, &req.notes)
            .unwrap()
            .with_extension("lock"),
    )
    .unwrap();
    lock.try_lock().unwrap();
    assert!(r.settle(&req.notes).other_window);
}
#[test]
fn settle_changed() {
    let req = interrupted("reported-changed");
    let r = history(&req.runs_dir).pop().unwrap();
    let path = folder(&req).join("run.json");
    let mut data = read(&path);
    data["attempt"] = json!("0".repeat(32));
    fs::write(&path, data.to_string()).unwrap();
    assert!(r.settle(&req.notes).unresolved());
    assert_eq!(read(&path), data);
}
#[test]
fn held_note() {
    use std::os::windows::fs::OpenOptionsExt;
    let req = interrupted("reported-held");
    let path = folder(&req).join("run.json");
    let mut stale: Record = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    stale.folder = folder(&req);
    let _held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(recovery::note_path(&stale, &req.notes).unwrap())
        .unwrap();
    assert_eq!(state(&req)["status"], "written");
    recovery::recover(&mut stale, &req.notes, None);
    assert_eq!(read(&path)["status"], "written");
}
#[test]
fn stale_log() {
    let req = interrupted("reported-log");
    fs::write(folder(&req).join("engine.log.recovering"), "half").unwrap();
    assert!(reopen(&req.runs_dir, &req.notes)[0].unsaved.is_none());
}

#[test]
fn settle_after_finish() {
    let req = interrupted("reported-already");
    let stale = history(&req.runs_dir).pop().unwrap();
    assert_eq!(state(&req)["status"], "written");
    let path = folder(&req).join("run.json");
    let bytes = fs::read(&path).unwrap();
    assert_eq!(stale.settle(&req.notes).status, Status::Written);
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn stop_when_hashing_preserves_the_solver_time_and_records_why() {
    let req = setup("stop-at-hash");
    crate::validate::stop_on_hash(|cancel| {
        let record = run(&req, cancel, |_| {});
        let saved = state(&req);
        assert_eq!(saved["status"], "written");
        assert_eq!(saved["result_hash_issue"], "stopped");
        assert!(saved["result_sha256"].is_null());
        record.wall_seconds
    });
}

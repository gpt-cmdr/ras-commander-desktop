use super::*;
use std::path::PathBuf;

fn folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "snap-{:032x}",
        u128::from_le_bytes({
            let mut b = [0; 16];
            getrandom::fill(&mut b).unwrap();
            b
        })
    ));
    fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn snapshot_command_is_strict() {
    use crate::commands::Command;
    assert!(Command::parse("snapshot", &json!({"kind":"run","run":"test"})).is_ok());
    for args in [
        json!({"kind":"get"}),
        json!({"kind":"map","place":{"cell":1,"face":2}}),
        json!({"kind":"list","run":"x"}),
        json!({"kind":"map","quantity":"rain"}),
        json!({"kind":"run","time":5}),
        json!({"kind":"map","streets":true}),
    ] {
        assert!(Command::parse("snapshot", &args).is_err());
    }
}

#[test]
fn list_at_restart_and_when_only_the_last_fails() {
    let mut list = List::default();
    let mut shots = vec![];
    for i in 0..10_000 {
        if i == 1500 {
            list = serde_json::from_value(json!(list)).unwrap();
        }
        let state = if i < 3000 {
            Status::Failed
        } else {
            Status::Written
        };
        if list.finish(state, &format!("Reason {}", i % 3)) {
            shots.push(i);
        }
    }
    assert_eq!(shots, [0, 1, 2]);
    assert_eq!((list.done, list.failed), (10_000, 3000));
    for end in [Status::Written, Status::Cancelled, Status::Failed] {
        let mut list = List::default();
        for _ in 0..99 {
            assert!(!list.finish(Status::Written, ""));
        }
        assert_eq!(list.finish(end, "last"), end == Status::Failed);
        assert_eq!(list.done, 100);
        assert_eq!(list.stopped, usize::from(end == Status::Cancelled));
    }
}

#[test]
fn a_box_for_an_hour_and_eight_boxes_with_one_failure() {
    let mut list = List::default();
    assert!(list.waiting("box 1"));
    list = serde_json::from_value(json!(list)).unwrap();
    for _ in 0..3600 {
        assert!(!list.waiting("box 1"));
    }
    for i in 2..=8 {
        assert!(!list.waiting(&format!("box {i}")));
    }
    assert!(list.finish(Status::Failed, "first"));
    assert_eq!(list.boxes, 8);
    assert_eq!(
        (0..10)
            .filter(|i| list.finish(Status::Failed, &i.to_string()))
            .count(),
        4
    );
}

#[test]
fn changed_while_drawing_is_refused() {
    let dir = folder();
    let file = dir.join("result");
    fs::write(&file, b"first").unwrap();
    let before = file.metadata().unwrap().modified().unwrap();
    let answer = unchanged(&file, |_| {
        fs::write(&file, b"other").unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(before)
            .unwrap();
        Ok(())
    });
    assert!(answer.unwrap_err().contains("changed"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn one_writer_two_projects_and_an_interrupted_pair() {
    let dir = folder();
    let a = dir.join("a.prj");
    let b = dir.join("b.prj");
    fs::write(&a, "").unwrap();
    fs::write(&b, "").unwrap();
    let mut first = Store::open(&a);
    first.save(1, "first", &json!({}), b"image").unwrap();
    let mut second = Store::open(&a);
    assert!(second.save(2, "other", &json!({}), b"other").is_err());
    assert_eq!(second.get(1).unwrap().value["text"], "first");
    let mut other = Store::open(&b);
    assert!(other.get(1).is_err());
    other.save(1, "second", &json!({}), b"image").unwrap();
    let file = first.get(1).unwrap().value["text_file"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::remove_file(file).unwrap();
    assert!(Store::open(&a).get(1).is_err());
    drop((first, second, other));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn oldest_pictures_then_texts_and_never_an_unlisted_file() {
    let dir = folder();
    let project = dir.join("a.prj");
    fs::write(&project, "").unwrap();
    let mut store = Store::open(&project);
    store.limit = 10_000;
    let png = vec![1; 6000];
    store.save(1, "first", &json!({}), &png).unwrap();
    let path = store.get(1).unwrap().value["text_file"]
        .as_str()
        .unwrap()
        .to_owned();
    let mine = Path::new(&path).with_file_name("mine.png");
    fs::write(&mine, b"mine").unwrap();
    store.save(2, "second", &json!({}), &png).unwrap();
    let old = store.get(1).unwrap();
    assert!(old.png.is_none() && old.value["picture_file"].is_null());
    assert!(old.value["text"].as_str().unwrap().contains("picture"));
    assert_eq!(fs::read_to_string(&path).unwrap(), old.value["text"]);
    assert_eq!(store.get(2).unwrap().png.unwrap(), png);
    for n in 3..20 {
        store.save(n, &"x".repeat(1500), &json!({}), b"x").unwrap();
    }
    assert!(store.get(1).is_err());
    assert!(store.save(20, "full", &json!({}), &[1; 10000]).is_err());
    assert_eq!(fs::read(mine).unwrap(), b"mine");
    drop(store);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn messages_leave_out_folders_computer_and_user() {
    let project = Path::new(r"D:\Private Site\Project");
    for line in [
        r"Failure in D:\Private Site\Project\work\file",
        &format!(
            r"Access denied: {}SecretHost\private\a",
            std::path::MAIN_SEPARATOR_STR.repeat(2)
        ),
        r"Failed at D:\Secret Site\file with error",
        r"Error in /secret/folder/a",
    ] {
        let safe = clean(project, line).to_lowercase();
        assert!(
            !safe.contains("secret") && !safe.contains("private"),
            "{safe}"
        );
    }
    assert!(
        clean(project, r"Failure in D:\Private Site\Project\work").contains("the project's folder")
    );
    for var in ["COMPUTERNAME", "USERNAME"] {
        if let Ok(name) = std::env::var(var) {
            assert!(!clean(project, &format!("User {name} failed")).contains(&name));
        }
    }
}

#[test]
fn known_areas_cells_and_faces() {
    for name in ["turned", "metric-grid", "two-areas", "shifted"] {
        let file = PathBuf::from(format!("tests/data/{name}.hdf"));
        let map = Map::read(&file, &Request::default()).unwrap();
        assert_eq!(map.facts.count, if name == "two-areas" { 32 } else { 16 });
        let r = Request::parse(json!({"quantity":"velocity","place":{"area":"West","face":5}}))
            .unwrap();
        assert!(Map::read(&file, &r).is_ok());
    }
}

#[test]
fn exactly_one_end_and_a_first_failure_for_each_list() {
    let mut jobs = Jobs::default();
    jobs.begin((0..8).map(|i| i.to_string()).collect(), true);
    let mut pictures = 0;
    for n in 0..8 {
        if n == 4 {
            jobs = serde_json::from_value(json!(jobs)).unwrap();
        }
        let key = n.to_string();
        pictures += usize::from(jobs.waiting(&key, "box"));
        assert!(!jobs.waiting(&key, "box"));
        let status = if n == 7 {
            Status::Failed
        } else {
            Status::Written
        };
        let (one, end) = jobs.finish(&key, status, "failure");
        pictures += usize::from(one) + usize::from(end.is_some());
        if let Some(totals) = end {
            assert_eq!(
                (n, totals.failed, totals.completed, totals.boxes),
                (7, 1, 7, 8)
            );
        }
    }
    assert_eq!(pictures, 3);
    for state in [
        Status::Written,
        Status::Unknown,
        Status::Cancelled,
        Status::Failed,
    ] {
        jobs.begin(["single".into()].into(), false);
        assert!(jobs.waiting("single", "first"));
        assert!(!jobs.waiting("single", "first"));
        jobs.moving("single");
        assert!(jobs.waiting("single", "first"));
        assert!(jobs.waiting("single", "second"));
        let (one, end) = jobs.finish("single", state, "why");
        assert!(one && end.is_none());
        assert!(!jobs.finish("single", state, "why").0);
    }
}

#[test]
fn a_link_in_place_of_the_snapshot_folder_is_never_followed() {
    let dir = folder();
    let runs = dir.join("fast-unsteady-runs");
    fs::create_dir(&runs).unwrap();
    let target = dir.join("outside");
    fs::create_dir(&target).unwrap();
    let link = runs.join("snapshots");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    #[cfg(windows)]
    assert!(
        std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .status()
            .unwrap()
            .success()
    );
    let mut s = Store::open(&dir.join("a.prj"));
    assert!(s.save(1, "never", &json!({}), b"no").is_err());
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn copying_keeps_only_this_projects_listed_pairs() {
    let dir = folder();
    let src = dir.join("a.prj");
    fs::write(&src, "").unwrap();
    let mut store = Store::open(&src);
    store
        .save(1, "first", &json!({"plan":"p01"}), b"picture")
        .unwrap();
    assert!(Store::size(&src) > 10);
    let to = dir.join("copy");
    fs::create_dir(&to).unwrap();
    let file = to.join("a.prj");
    fs::write(&file, "").unwrap();
    assert_eq!(Store::size(&file), 0);
    Store::copy_to(&src, &file).unwrap();
    let copy = Store::open(&file);
    assert_eq!(copy.get(1).unwrap().value["facts"]["plan"], "p01");
    drop((store, copy));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_cross_section_uses_the_right_station() {
    let file = Path::new("tests/data/sections.hdf");
    let at = |station| {
        Request::parse(
            json!({"kind":"map","place":{"river":"River","reach":"Upper","station":station}}),
        )
        .unwrap()
    };
    assert_eq!(Map::read(file, &at("100")).unwrap().facts.value, Some(7.5));
    assert!(Map::read(file, &at("300")).is_err());
}

#[test]
fn looking_and_listing_do_not_create_a_folder() {
    let dir = folder();
    let project = dir.join("a.prj");
    fs::write(&project, "").unwrap();
    let s = Store::open(&project);
    assert_eq!(s.list(None).unwrap().value["left"], 0);
    assert!(!dir.join("fast-unsteady-runs").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn no_room_for_a_picture_leaves_the_run_and_its_record_alone() {
    let dir = folder();
    let project = dir.join("a.prj");
    fs::write(&project, "").unwrap();
    let mut store = Store::open(&project);
    let mut jobs = Jobs::default();
    jobs.begin(["p01".into(), "p02".into()].into(), true);
    assert!(jobs.waiting("p01", "question"));
    store.keep_jobs(&jobs).unwrap();
    drop(store);
    let mut store = Store::open(&project);
    let mut jobs: Jobs = store.load_jobs().unwrap();
    assert!(!jobs.waiting("p01", "question"));
    let run = dir.join("fast-unsteady-runs/run");
    fs::create_dir(&run).unwrap();
    fs::write(run.join("run.json"), "completed").unwrap();
    store.limit = 1;
    let why = store.save(1, "details", &json!({}), b"image").unwrap_err();
    store.problem(Some(&run), &why).unwrap();
    assert!(Store::problem_in(&run).unwrap().contains("full"));
    assert_eq!(
        fs::read_to_string(run.join("run.json")).unwrap(),
        "completed"
    );
    assert_eq!(store.state(), (None, 0));
    drop(store);
    fs::remove_dir_all(dir).unwrap();
}

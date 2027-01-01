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
fn counts_for_a_long_list_and_when_only_the_last_fails() {
    let mut list = List::default();
    let mut shots = vec![];
    for i in 0..10_000 {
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
    assert_eq!((list.counts.done, list.counts.failed), (10_000, 3000));
    for end in [Status::Written, Status::Cancelled, Status::Failed] {
        let mut list = List::default();
        for _ in 0..99 {
            assert!(!list.finish(Status::Written, ""));
        }
        assert_eq!(list.finish(end, "last"), end == Status::Failed);
        assert_eq!(list.counts.done, 100);
        assert_eq!(list.counts.stopped, usize::from(end == Status::Cancelled));
    }
}

/// Snapshots from before these had a number of their own called them unknown, and still do.
#[test]
fn runs_whose_files_wait_are_counted_as_such() {
    let mut list = List::default();
    list.finish(Status::Unknown, "");
    let before = "1 runs ended. 0 completed, 0 failed, 0 refused, 0 stopped, 1 unknown. HEC-RAS \
                  showed 0 message boxes.";
    assert_eq!(list.summary(), before);
    let mut old = json!(list.counts);
    old.as_object_mut().unwrap().remove("not_kept_yet").unwrap();
    let old: Counts = serde_json::from_value(old).unwrap();
    assert_eq!((old.done, old.unknown, old.not_kept_yet), (1, 1, 0));
    assert!(!list.finish(Outcome::NotKeptYet, "It is in use."));
    assert_eq!(
        list.summary(),
        "2 runs ended. 0 completed, 0 failed, 0 refused, 0 stopped, 1 unknown, 1 not kept yet. HEC-RAS \
         showed 0 message boxes. Files that are not kept yet need attention: see Runs."
    );
}

#[test]
fn a_box_for_an_hour_and_eight_boxes_with_one_failure() {
    let mut list = List::default();
    assert!(list.waiting("box 1"));
    for _ in 0..3600 {
        assert!(!list.waiting("box 1"));
    }
    for i in 2..=8 {
        assert!(!list.waiting(&format!("box {i}")));
    }
    assert!(list.finish(Status::Failed, "first"));
    assert_eq!(list.counts.boxes, 8);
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
    let answer = unchanged(&file, || {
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

/// A program can be started without the variables that name the user and the computer.
#[cfg(windows)]
#[test]
fn names_stay_out_also_if_no_variable_holds_them() {
    const TEXT: &str = "RAS_GUI_TEST_NAMES";
    const VARIABLES: [&str; 4] = ["USERNAME", "COMPUTERNAME", "USER", "HOSTNAME"];
    if let Ok(text) = std::env::var(TEXT) {
        assert!(VARIABLES.iter().all(|v| std::env::var_os(v).is_none()));
        println!("<{}>", clean(Path::new("none"), &text));
        return;
    }
    let names = ["USERNAME", "COMPUTERNAME"].map(|v| std::env::var(v).unwrap());
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args([
        "names_stay_out_also_if_no_variable_holds_them",
        "--nocapture",
    ]);
    child.env(TEXT, format!("It was {} on {}", names[0], names[1]));
    for v in VARIABLES {
        child.env_remove(v);
    }
    let said = child.output().unwrap();
    let said = String::from_utf8_lossy(&said.stdout);
    assert!(said.contains("<It was … on …>"), "{said}");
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
    jobs.begin((0..8).map(|i| i.to_string()).collect());
    let mut pictures = 0;
    for n in 0..8 {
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
                (
                    n,
                    totals.counts.failed,
                    totals.counts.completed,
                    totals.counts.boxes
                ),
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
        jobs.begin(["single".into()].into());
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
    assert!(Store::copy_to(&src, &file).is_err());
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
    // The HDF reader rejects duplicate river, reach and station triples.
    assert!(Map::read(Path::new("tests/data/repeated.hdf"), &at("200")).is_err());
}

#[test]
fn looking_and_listing_do_not_create_a_folder() {
    let dir = folder();
    let project = dir.join("a.prj");
    fs::write(&project, "").unwrap();
    let mut s = Store::open(&project);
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
    let run = dir.join("fast-unsteady-runs/run");
    fs::create_dir_all(&run).unwrap();
    fs::write(run.join("run.json"), "completed").unwrap();
    store.limit = 1;
    let why = store.save(1, "details", &json!({}), b"image").unwrap_err();
    store.problem(Some(&run), &why).unwrap();
    assert!(Store::problem_in(&run).unwrap().contains("no room"));
    assert_eq!(
        fs::read_to_string(run.join("run.json")).unwrap(),
        "completed"
    );
    assert_eq!(store.state(), (None, 0));
    drop(store);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn slashes_in_a_reason_and_paths_on_separate_lines() {
    let project = Path::new(r"D:\Hidden Site\Project");
    for (input, expected) in [
        (
            r"read error: D:\Site's Dam\Example.b03: first line is not a HEC-RAS release header",
            "read error: [path omitted]: first line is not a HEC-RAS release header",
        ),
        (
            r"D:\Hidden Site\Project\M.dss: could not copy to C:\Other Site\M.dss: disk full",
            "the project's folder: could not copy to [path omitted]: disk full",
        ),
        (r"Read D:\Private\M.dss:", "Read [path omitted]"),
        (
            r"D:\Private\M.dss: file: M.dss is missing on drive D: try again",
            "[path omitted]: file: M.dss is missing on drive D: try again",
        ),
        (
            r"file: D: read error in D:\Private\M.dss: cannot open file: D:\Other\M.dss",
            "file: D: read error in [path omitted]: cannot open file: [path omitted]",
        ),
        ("“x=D:/Private”", "[path omitted]"),
        (r"(error:D:\Private Site\M.p01.hdf)", "[path omitted]"),
        (r"(path=D:\Private Site\M.p01.hdf)", "[path omitted]"),
        (r"“error:D:\Private”", "[path omitted]"),
        (
            "Cannot open //server/Secret Share/Site's Dam",
            "Cannot open [path omitted]",
        ),
        (
            "Cannot open //server/share/Client Project",
            "Cannot open [path omitted]",
        ),
        ("Cannot open //server/share", "Cannot open [path omitted]"),
        (
            "Cannot open //192.0.2.5/PrivateShare",
            "Cannot open [path omitted]",
        ),
        (
            r"Cannot open \Users\user\Private Model",
            "Cannot open [path omitted]",
        ),
        (
            r"Cannot open \PrivateClient\Subfolder",
            "Cannot open [path omitted]",
        ),
        ("path=/home/user/Secret Project", "[path omitted]"),
        (r#"path="/home/user/Secret""#, "[path omitted]"),
        ("dir=~/Private Client/model", "[path omitted]"),
        ("dir=../Private Client/model", "[path omitted]"),
        ("unc=//server/share/Private", "[path omitted]"),
        (
            "Cannot open ../../Private Client/plan",
            "Cannot open [path omitted]",
        ),
        (
            "Cannot open ./../Private Client/plan",
            "Cannot open [path omitted]",
        ),
        (
            "Cannot open /2026_client/model",
            "Cannot open [path omitted]",
        ),
        ("Cannot open /.hidden/secret", "Cannot open [path omitted]"),
        ("error:/mnt/2026 client/secret", "[path omitted]"),
        (
            r"Cannot open \\?\C:\Site's Private\Model.p01.hdf",
            "Cannot open [path omitted]",
        ),
        (r"In D:\Hidden Site\Project' - Secret", "In [path omitted]"),
        (
            r"In 'D:\Hidden Site\Project' now",
            "In 'the project's folder' now",
        ),
        ("file: M.dss", "file: M.dss"),
        (
            "Error in file: Example.p01.hdf",
            "Error in file: Example.p01.hdf",
        ),
        ("dss_file:Example.dss", "dss_file:Example.dss"),
        ("profile:abc 1file:abc", "profile:abc 1file:abc"),
        ("Read FiLe:Secret", "Read [path omitted]"),
        ("Read x%5cy", "Read [path omitted]"),
        ("Read x%2fy", "Read [path omitted]"),
        (
            "dt=0.5s/0.25s reduced at step 42",
            "dt=0.5s/0.25s reduced at step 42",
        ),
        (
            "Slope 0.01ft/1.0ft at cell 12",
            "Slope 0.01ft/1.0ft at cell 12",
        ),
        (
            "HEC-RAS 6.5/6.6beta or v1.0/v2.0a",
            "HEC-RAS 6.5/6.6beta or v1.0/v2.0a",
        ),
        (
            "Depth/WSE (0.5/100.5ft) at cell 4",
            "Depth/WSE (0.5/100.5ft) at cell 4",
        ),
        ("ft³/s SA/2D +/- 1D/2D", "ft³/s SA/2D +/- 1D/2D"),
        ("Read C:private.2D", "Read C:private.2D"),
        ("Read key=C:private.hdf", "Read [path omitted]"),
        ("Read PlanC:private.hdf", "Read PlanC:private.hdf"),
        ("Read Client/plan.hdf", "Read [path omitted]"),
        (
            "Step 57  path=/hidden folder\nNext line",
            "Step 57  [path omitted] Next line",
        ),
        (
            r"Cannot open D:\Site's Private Floodplain",
            "Cannot open [path omitted]",
        ),
        (
            &format!(r"Cannot open {}Share\A'B Confidential", "\\".repeat(2)),
            "Cannot open [path omitted]",
        ),
        (
            r"Cannot open D:\St. Site's Dam",
            "Cannot open [path omitted]",
        ),
        (
            r"Cannot open D:\Dr. Test Secret Project",
            "Cannot open [path omitted]",
        ),
        (
            r"Cannot open D:\Client v2.0 Confidential",
            "Cannot open [path omitted]",
        ),
        (
            &format!(r"Cannot open {}Share\Proj 1.5 Private", "\\".repeat(2)),
            "Cannot open [path omitted]",
        ),
        (
            r"Cannot open D:\Hidden Site\Project\Site's Private Floodplain",
            "Cannot open the project's folder",
        ),
        (
            r"Cannot open D:\Hidden Site\Project\St. Site's Dam",
            "Cannot open the project's folder",
        ),
        (
            r"Cannot open D:\Hidden Site\Project v2.0 Confidential",
            "Cannot open [path omitted]",
        ),
        (
            "Cannot open D:PrivateFolder/sub",
            "Cannot open D:PrivateFolder/sub",
        ),
        (
            r"Cannot open D:\Hidden Site\Project's Private",
            "Cannot open [path omitted]",
        ),
        ("url=file:C:SecretFolder", "[path omitted]"),
        ("error:D:/Hidden Site/M.p01.hdf", "[path omitted]"),
        (
            "Failed in D:/Hidden Site/Project/model.prj",
            "Failed in the project's folder",
        ),
        (
            "Flow did not converge at step 57 in D:/folder",
            "Flow did not converge at step 57 in [path omitted]",
        ),
        ("Read Client/model.2D", "Read Client/model.2D"),
        ("Read C:private.hdf.", "Read C:private.hdf."),
        ("Read Client/model.b01", "Read [path omitted]"),
        ("Read Client/model.x01", "Read [path omitted]"),
        ("Read Client/model.vrt", "Read [path omitted]"),
        ("Read Client/model.gpkg", "Read [path omitted]"),
        ("Read Client/model.tmp", "Read [path omitted]"),
        ("Read Client/model.p01", "Read [path omitted]"),
        ("Read Client/model.g01", "Read [path omitted]"),
        ("Read Client/model.f01", "Read [path omitted]"),
        ("Read Client/model.u01", "Read [path omitted]"),
        ("Read Client/model.prj", "Read [path omitted]"),
        ("Read Client/model.dss", "Read [path omitted]"),
        ("Read folder/data/file", "Read folder/data/file"),
        (
            "Manning n:0.035 out of range at cell 12",
            "Manning n:0.035 out of range at cell 12",
        ),
        (
            "Depth d:3.5 ft exceeded bank elevation",
            "Depth d:3.5 ft exceeded bank elevation",
        ),
        (
            "At x:100.5 y:200.0 z:945.2 ft",
            "At x:100.5 y:200.0 z:945.2 ft",
        ),
        (
            "Courant number c:0.85 exceeded limit",
            "Courant number c:0.85 exceeded limit",
        ),
        ("Time step t:0.25s unstable", "Time step t:0.25s unstable"),
        (
            "Discharge Q:1250.5 cfs across weir",
            "Discharge Q:1250.5 cfs across weir",
        ),
        (
            "LOB/Channel/ROB bank stations invalid",
            "LOB/Channel/ROB bank stations invalid",
        ),
        (
            "1D/2D/SA connection failed at step 57",
            "1D/2D/SA connection failed at step 57",
        ),
        (
            "Min/Avg/Max depth did not converge",
            "Min/Avg/Max depth did not converge",
        ),
        (
            "Flow 450 cfs/ft/s across lateral structure",
            "Flow 450 cfs/ft/s across lateral structure",
        ),
        (
            "Specific discharge 12.5 m^3/s/m at weir",
            "Specific discharge 12.5 m^3/s/m at weir",
        ),
        ("Rain intensity 25 mm/hr/km2", "Rain intensity 25 mm/hr/km2"),
        ("(L/C/R) wet/dry/missing", "(L/C/R) wet/dry/missing"),
        (
            "HEC-RAS 6.5/6.6 H/D Q/Qmax m/s/s",
            "HEC-RAS 6.5/6.6 H/D Q/Qmax m/s/s",
        ),
        (
            "An SA/2D connection has a weir, gate or culvert.\nA structure breaches.",
            "An SA/2D connection has a weir, gate or culvert. A structure breaches.",
        ),
        ("rates in ft/s or m/s", "rates in ft/s or m/s"),
        ("Read C:private.hdf", "Read [path omitted]"),
        ("Could not open Example.dss", "Could not open Example.dss"),
        ("Read D:/Hidden Site/Project2/file", "Read [path omitted]"),
        ("01/15/2024 12:00:00 1D/2D", "01/15/2024 12:00:00 1D/2D"),
        (
            "omitted dss_output/dss_file: not produced",
            "omitted dss_output/dss_file: not produced",
        ),
        (
            "Rust pow/powf\nerror at step 57",
            "Rust pow/powf error at step 57",
        ),
        (
            "Failed in D:/Hidden Site/Project/file\nLast error",
            "Failed in the project's folder Last error",
        ),
        (r"Read D:\Hidden Site\plan", "Read [path omitted]"),
        ("Read /hidden/site/file", "Read [path omitted]"),
        ("Read ../hidden/plan", "Read [path omitted]"),
        ("Read hidden/file.txt", "Read [path omitted]"),
        ("Read hidden/file", "Read hidden/file"),
        (r#"Read "D:\Private Site" now"#, "Read [path omitted]"),
        (
            r"Read D:\Private Site\run.dss failed",
            "Read [path omitted]",
        ),
        (
            "Folder not writable: D:\\Hidden Site\\Project",
            "Folder not writable: the project's folder",
        ),
        (
            r"Could not copy D:\Outside\a.dss to D:\Hidden Site\Project\a.dss",
            "Could not copy [path omitted]",
        ),
        (
            "Cannot open D:\\PrivateClient\\\nSubfolder",
            "Cannot open [path omitted]",
        ),
        ("%5C%5CServer%5CShare%5Ca.hdf", "[path omitted]"),
        ("Open file:///D:/Site/a.hdf now", "Open [path omitted]"),
        ("Read A%2FB", "Read [path omitted]"),
        (
            r#"Open "D:\Private folder\file.dss" at step 57"#,
            "Open [path omitted]",
        ),
        ("Read ~/folder", "Read [path omitted]"),
        ("Read ./folder", "Read [path omitted]"),
        ("Read folder/input.hdf failed", "Read [path omitted]"),
        (
            "Plan A: failed to converge at step 57",
            "Plan A: failed to converge at step 57",
        ),
        (
            "Manning's n: 0.035 invalid at cell 12",
            "Manning's n: 0.035 invalid at cell 12",
        ),
        (
            "Q: 5000 cfs exceeded spillway capacity",
            "Q: 5000 cfs exceeded spillway capacity",
        ),
        (
            "WSE (z: 945.2 ft) below invert",
            "WSE (z: 945.2 ft) below invert",
        ),
        (
            "Time 12:30:00 at station A:100",
            "Time 12:30:00 at station A:100",
        ),
        (
            "Peak discharge 1200 ft³/s (34 m³/s)",
            "Peak discharge 1200 ft³/s (34 m³/s)",
        ),
        (
            "Slope 0.002 ft/ft and 0.002 m/m",
            "Slope 0.002 ft/ft and 0.002 m/m",
        ),
        (
            "Flow rate 450 cfs/ft across weir",
            "Flow rate 450 cfs/ft across weir",
        ),
        (
            "Step 5/100 failed at 2D/1D boundary",
            "Step 5/100 failed at 2D/1D boundary",
        ),
        (
            "Option wet/dry or yes/no is N/A",
            "Option wet/dry or yes/no is N/A",
        ),
        ("ft²/s m²/s m3/s/m", "ft²/s m²/s m3/s/m"),
        ("approach/design-head ratio", "approach/design-head ratio"),
        (
            "contraction/expansion coefficient",
            "contraction/expansion coefficient",
        ),
        (
            "stage/flow control requires data",
            "stage/flow control requires data",
        ),
        ("bridge/culvert family", "bridge/culvert family"),
        (
            &format!(
                r"Open {}hidden\share\plan",
                std::path::MAIN_SEPARATOR_STR.repeat(2)
            ),
            "Open [path omitted]",
        ),
    ] {
        assert_eq!(clean(project, input), expected, "{input}");
        assert_eq!(
            clean(Path::new("D:/Hidden Site/Project/"), input),
            expected,
            "{input}"
        );
    }
    for mark in "=:([{<|,;\"'“”‘’~³🗺".chars() {
        for path in [
            format!("{mark}x=D:/Private"),
            format!("D:/Pri{mark}vate"),
            format!("D:/Private{mark}"),
        ] {
            let expected = if path.ends_with(':') {
                "Read [path omitted]: now"
            } else {
                "Read [path omitted]"
            };
            assert_eq!(
                clean(project, &format!("Read {path} now")),
                expected,
                "{path}"
            );
        }
    }
    for mark in "=:([{<|,;\"'“”‘’~".chars() {
        for path in ["/Private", "./Private", "../Private", "C:private.hdf"] {
            assert_eq!(
                clean(project, &format!("key{mark}{path}")),
                "[path omitted]"
            );
        }
    }
    assert_eq!(
        without_name("User Straße failed; STRASSE", "Straße"),
        "User … failed; …"
    );
    assert_eq!(
        clean_lines(
            project,
            &[Path::new("Notes Folder"), Path::new("Solver Folder")],
            r#"Failure at "Notes Folder" in Solver Folder"#
        ),
        [r#"Failure at "[path omitted]" in [path omitted]"#]
    );
    assert_eq!(without_name("failed Ed ED", "ed"), "failed … …");
    assert_eq!(without_name("ÉTÉ ÉtéX", "été"), "… ÉtéX");
    assert_eq!(visible("a\n\u{202e}b"), r"a\u{a}\u{202e}b");
}

#[test]
fn a_list_of_one_gets_the_finished_map() {
    let mut jobs = Jobs::default();
    jobs.begin(["single".into()].into());
    let (one, end) = jobs.finish("single", Status::Written, "");
    assert!(one && end.is_none());
}
/// The person is asked about it again, and then it is in another list.
#[test]
fn a_plan_that_was_not_begun_is_not_counted() {
    let mut jobs = Jobs::default();
    jobs.begin(["a".into()].into());
    assert!(jobs.leave("a").is_none() && jobs.leave("a").is_none());
    jobs.begin(["a".into(), "b".into()].into());
    assert!(jobs.leave("a").is_none() && jobs.leave("b").is_none());
    for first in [true, false] {
        jobs.begin(["a".into(), "b".into()].into());
        let left = first.then(|| jobs.leave("a").is_none());
        let (_, end) = jobs.finish("b", Status::Written, "");
        assert_eq!((left.unwrap_or(true), end.is_some()), (true, first));
        let counts = end.or_else(|| jobs.leave("a")).unwrap().counts;
        assert_eq!((counts.done, counts.completed), (1, 1));
        assert!(
            !jobs.finish("a", Status::Written, "").0,
            "it is still there"
        );
    }
}
fn history_path(s: &Store) -> PathBuf {
    PathBuf::from(s.get(1).unwrap().value["text_file"].as_str().unwrap())
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned()
}
#[test]
fn a_long_history_is_read_once() {
    let dir = folder();
    let p = dir.join("a.prj");
    let mut s = Store::open(&p);
    s.save(1, "text", &json!({}), b"png").unwrap();
    let history = history_path(&s);
    drop(s);
    for n in 2..=2000 {
        let d = history.join(n.to_string());
        fs::create_dir(&d).unwrap();
        fs::write(d.join(format!("{n}.txt")), "text").unwrap();
        fs::write(
            d.join("snapshot.json"),
            json!({"number":n,"text":digest(b"text"),"picture":null,"facts":{}}).to_string(),
        )
        .unwrap();
    }
    let mut s = Store::open(&p);
    files::READS.set(0);
    assert_eq!(s.state(), (Some(2000), 2000));
    assert_eq!(s.list(None).unwrap().value["left"], 1980);
    let n = s.number().unwrap();
    s.save(n, "next", &json!({}), b"png").unwrap();
    assert_eq!(s.state(), (Some(2001), 2001));
    s.get(n).unwrap();
    let reads = files::READS.get();
    drop(s);
    fs::remove_dir_all(dir).unwrap();
    assert!(reads <= 25, "{reads} reads after opening");
}

#[test]
fn another_writer_can_take_over_and_numbers_skip_broken_pairs() {
    let dir = folder();
    let p = dir.join("a.prj");
    let mut first = Store::open(&p);
    first.save(1, "first", &json!({}), b"png").unwrap();
    let mut second = Store::open(&p);
    first.save(2, "next", &json!({}), b"png").unwrap();
    let history = history_path(&first);
    drop(first);
    let n = second.number().unwrap();
    assert_eq!(n, 3);
    second.save(n, "third", &json!({}), b"png").unwrap();
    fs::remove_file(history.join("3/3.png")).unwrap();
    drop(second);
    let mut s = Store::open(&p);
    assert_eq!(s.number(), Some(4));
    let moved = dir.with_extension("moved");
    fs::rename(&dir, &moved).unwrap();
    drop(s);
    fs::remove_dir_all(moved).unwrap();
}
#[test]
fn a_blocked_history_still_records_a_runs_problem() {
    let dir = folder();
    let run = dir.join("fast-unsteady-runs/run");
    fs::create_dir_all(&run).unwrap();
    fs::write(dir.join("fast-unsteady-runs/snapshots"), "unrelated").unwrap();
    let s = Store::open(&dir.join("a.prj"));
    assert!(s.problem(Some(&dir), "wrong").is_err());
    s.problem(Some(&run), "blocked").unwrap();
    assert!(Store::problem_in(&run).unwrap().contains("blocked"));
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn interrupted_eviction_is_readable_and_can_finish() {
    let dir = folder();
    let p = dir.join("a.prj");
    let mut s = Store::open(&p);
    let png = vec![0; 6000];
    s.save(1, "one", &json!({}), &png).unwrap();
    let history = history_path(&s);
    drop(s);
    fs::write(
        history.join("1/1.txt"),
        "one\nThe picture is no longer kept.",
    )
    .unwrap();
    let mut s = Store::open(&p);
    s.limit = 10000;
    s.get(1).unwrap();
    s.save(2, "two", &json!({}), &png).unwrap();
    assert!(!history.join("1/1.png").exists());
    assert!(s.get(1).unwrap().png.is_none());
    drop(s);
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn altered_files_are_not_read_as_ours_or_removed() {
    let dir = folder();
    let p = dir.join("a.prj");
    let mut s = Store::open(&p);
    s.limit = 10000;
    let png = vec![0; 6000];
    s.save(1, "first", &json!({}), &png).unwrap();
    let history = history_path(&s);
    let image = history.join("1/1.png");
    fs::write(&image, vec![1; 6000]).unwrap();
    assert!(s.get(1).is_err());
    assert!(s.save(2, "second", &json!({}), &png).is_err());
    assert_eq!(fs::read(&image).unwrap(), vec![1; 6000]);
    fs::write(image, png).unwrap();
    let file = history.join("1/snapshot.json");
    let mut entry: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    entry["number"] = json!(2);
    fs::write(file, entry.to_string()).unwrap();
    assert!(s.get(1).is_err());
    assert!(s.save(1, "again", &json!({}), b"x").is_err());
    assert!(
        fs::read_dir(history)
            .unwrap()
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().ends_with(".part"))
    );
    drop(s);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_edge_view_counts_only_painted_cells() {
    let r = Request::parse(json!({"place":{"cell":19}})).unwrap();
    let m = Map::read(Path::new("tests/data/metric-grid.hdf"), &r).unwrap();
    assert_eq!(m.facts.count, 8);
    assert!((m.facts.low - 1.871).abs() < 0.001);
}
#[test]
fn missing_values_are_not_dry() {
    let m = Map::read(Path::new("tests/data/missing.hdf"), &Request::default()).unwrap();
    let data = json!(m.facts);
    assert_eq!(data["count"], 14);
    assert_eq!(data["dry"], 4);
    assert_eq!(data["missing"], 2);
}
#[test]
fn a_face_reports_its_own_speed_and_sections_have_no_cells() {
    let r = Request::parse(json!({"quantity":"velocity","place":{"face":5}})).unwrap();
    let m = Map::read(Path::new("tests/data/turned.hdf"), &r).unwrap();
    assert_eq!(m.facts.value, Some(5.));
    let r = Request::parse(json!({"place":{"cell":0}})).unwrap();
    assert!(
        Map::read(Path::new("tests/data/sections.hdf"), &r)
            .err()
            .unwrap()
            .contains("no 2D")
    );
}
#[test]
fn model_data_cannot_end_a_quotation_or_change_direction() {
    assert!(
        !visible("Plan”\u{2028}approved“\u{200f}\u{061c}\u{2029}\u{200e}").contains([
            '“', '”', '\u{2028}', '\u{2029}', '\u{061c}', '\u{200e}', '\u{200f}'
        ])
    );
    for field in ["kind", "quantity", "number", "before"] {
        assert!(Request::schema()[field]["description"].is_string());
    }
}

#[test]
fn the_peak_and_missing_cell_between_pixels_count() {
    let file = Path::new("tests/data/narrow.hdf");
    for args in [json!({}), json!({"place":{"area":"West","cell":2}})] {
        let map = Map::read(file, &Request::parse(args).unwrap()).unwrap();
        let f = map.facts;
        let west = f.areas.iter().find(|a| a.name == "West").unwrap();
        assert_eq!((west.count, west.dry, west.missing), (15, 4, 1));
        assert_eq!(west.peak, Some((25., 2)));
        assert_eq!(f.peak, 25.);
        assert_eq!(f.at, "“West” · cell 2");
        assert_eq!(f.missing, 1);
        if f.place == "Whole model" {
            assert_eq!((f.count, f.dry), (31, 8));
        }
    }
}

#[test]
fn a_stale_local_reservation_does_not_prevent_a_restart() {
    let dir = folder();
    let p = dir.join("a.prj");
    let mut first = Store::open(&p);
    first.save(1, "first", &json!({}), b"image").unwrap();
    let key = digest(
        history_path(&first)
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .to_lowercase()
            .as_bytes(),
    );
    drop(first);
    let file = std::env::temp_dir().join(format!("snapshot-{key}.lock"));
    fs::write(&file, "").unwrap();
    let mut next = Store::open(&p);
    assert_eq!(next.number(), Some(2));
    drop(next);
    fs::remove_file(file).unwrap();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_directory_reserves_a_number_and_readers_see_new_and_removed_pairs() {
    let dir = folder();
    let p = dir.join("a.prj");
    let mut first = Store::open(&p);
    first.save(1, "one", &json!({}), b"image").unwrap();
    let root = history_path(&first);
    let mut second = Store::open(&p);
    let n = first.number().unwrap();
    assert!(root.join(n.to_string()).is_dir());
    fs::create_dir(root.join("3")).unwrap();
    first.save(n, "two", &json!({}), b"second").unwrap();
    assert_eq!(first.number(), Some(4));
    assert_eq!(second.list(None).unwrap().value["items"][0]["number"], 2);
    assert_eq!(second.get(2).unwrap().png.unwrap(), b"second");
    fs::remove_dir_all(root.join("1")).unwrap();
    assert_eq!(
        first.list(None).unwrap().value["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(first.list(None).unwrap().value["items"], json!([]));
    let n = first.number().unwrap();
    first.save(n, "again", &json!({}), b"again").unwrap();
    drop((first, second));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_interrupted_removal_and_a_replaced_text_do_not_cost_other_files() {
    let dir = folder();
    let p = dir.join("a.prj");
    let mut first = Store::open(&p);
    first.save(1, "one", &json!({}), b"image").unwrap();
    let root = history_path(&first);
    let text = root.join("1/1.txt");
    fs::write(&text, "one\nThe picture is no longer kept.").unwrap();
    fs::remove_file(root.join("1/1.png")).unwrap();
    drop(first);
    let mut second = Store::open(&p);
    assert!(second.get(1).unwrap().png.is_none());
    second.limit = 1000;
    assert!(second.save(2, "two", &json!({}), &[0; 1200]).is_err());
    assert!(root.join("1/snapshot.json").exists());
    second.save(2, "two", &json!({}), &[0; 690]).unwrap();
    let replaced = root.join("2/2.txt");
    fs::write(&replaced, "unrelated").unwrap();
    assert!(second.save(3, "three", &json!({}), &[0; 690]).is_err());
    assert_eq!(fs::read_to_string(replaced).unwrap(), "unrelated");
    assert!(root.join("2/2.png").is_file());
    drop(second);
    fs::remove_dir_all(dir).unwrap();
}

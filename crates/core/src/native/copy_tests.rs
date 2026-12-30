use super::*;
use std::collections::BTreeMap;
use std::fs;

fn copy(from: &Path, to: &Path, plans: &[&str]) -> Result<(), String> {
    fs::create_dir(to).unwrap();
    let order = Order {
        project: from.join("M.prj"),
        runs_dir: from.join("runs"),
        plans: plans.iter().map(|p| from.join(p)).collect(),
        task: Task::Compute,
        hec_ras: Err(String::new()),
        precompute: None,
    };
    copy_project(&order, from, to, &AtomicBool::new(false), &|_| {})
}

fn contents(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(root).unwrap().to_owned();
            if path.is_dir() {
                dirs.push(path);
                files.insert(name, vec![]);
            } else {
                files.insert(name, fs::read(path).unwrap());
            }
        }
    }
    files
}

#[test]
fn both_plans_read_and_write_only_in_the_copy() {
    let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-files").unwrap();
    let [from, shared, to] = ["model", "Shared", "copy"].map(|p| dir.0.join(p));
    fs::create_dir(&from).unwrap();
    for folder in ["one", "two"] {
        fs::create_dir_all(shared.join(folder)).unwrap();
        fs::write(shared.join(folder).join("a.dss"), folder).unwrap();
    }
    fs::write(shared.join("old.dss"), "output only").unwrap();
    fs::write(shared.join("state.rst"), "state").unwrap();
    fs::write(shared.join("prior.hdf"), "prior").unwrap();
    fs::write(from.join("in.dss"), "inside").unwrap();
    let absolute = |p: &str| shared.join(p).display().to_string();
    let alias = if cfg!(windows) {
        "one/A.DSS"
    } else {
        "one/a.dss"
    };
    let texts = [
        (
            "M.prj",
            format!(
                "Plan File=p01\r\nPlan File=p02\r\nDSS File={}\r\n",
                absolute("old.dss")
            ),
        ),
        (
            "M.p01",
            format!(
                "Flow File=u01\r\nGeom File=g01\r\nDSS File={}\r\n",
                absolute("new.dss")
            ),
        ),
        (
            "M.p02",
            "Flow File=f02\nGeom File=g01\nDSS Export Filename=..\\Shared\\one\\a.dss\n".into(),
        ),
        (
            "M.u01",
            format!(
                "DSS File=  ..\\Shared\\one\\a.dss  \r\nDSS Path=/A/B/C/D/E/F/\r\n\
            Met BC=Rain|Gridded DSS Filename={}\r\nRestart Filename=..\\Shared\\state.rst\r\n\
            DSS File=..\\Shared\\missing.dss\r\n",
                absolute("two/a.dss")
            ),
        ),
        (
            "M.f02",
            format!(
                "Other dSs FiLenaMe={}\nDSS File={}\nPrior WS Filename=..\\Shared\\prior.hdf",
                absolute(alias),
                from.join("in.dss").display()
            ),
        ),
        (
            "M.g01",
            format!(
                "Gate DSS File={}\r\nTerrain=..\\Shared\\T.hdf\r\n",
                absolute("one/a.dss")
            ),
        ),
    ];
    for (name, text) in &texts {
        let mut bytes = text.as_bytes().to_vec();
        if *name == "M.u01" {
            bytes.extend_from_slice(b"Note=\xe9\r\n");
        }
        fs::write(from.join(name), bytes).unwrap();
    }
    let before = contents(&from);
    let outside = contents(&shared);
    copy(&from, &to, &["M.p01", "M.p02"]).unwrap();
    assert_eq!(contents(&from), before);
    assert_eq!(contents(&shared), outside);

    // In file and line order, including outputs which must start out absent.
    let mut expected = [
        "", "", "one", "one", "two", "state", "one", "inside", "prior", "one",
    ]
    .into_iter();
    let mut targets = BTreeMap::new();
    for (name, _) in texts {
        let original = &before[Path::new(name)];
        let copied = fs::read(to.join(name)).unwrap();
        let mut lines = copied.split_inclusive(|&b| b == b'\n');
        for line in original.split_inclusive(|&b| b == b'\n') {
            let new = lines.next().unwrap();
            let key = String::from_utf8_lossy(line).to_ascii_lowercase();
            if !key.contains("file=") && !key.contains("filename=")
                || key.starts_with("plan file=")
                || key.starts_with("flow file=")
                || key.starts_with("geom file=")
                || key.contains("missing.dss")
            {
                assert_eq!(new, line);
                continue;
            }
            let value = line.rsplit(|&b| b == b'=').next().unwrap();
            let start = line.len() - value.trim_ascii_start().len();
            let end = start + value.trim_ascii().len();
            let path = new
                .strip_prefix(&line[..start])
                .unwrap()
                .strip_suffix(&line[end..])
                .unwrap();
            let path = std::str::from_utf8(path).unwrap();
            assert!(
                path.starts_with(".\\"),
                "{name} still points outside the copy"
            );
            let local = to.join(path.replace('\\', std::path::MAIN_SEPARATOR_STR));
            assert!(
                local
                    .parent()
                    .unwrap()
                    .canonicalize()
                    .unwrap()
                    .starts_with(to.canonicalize().unwrap())
            );
            let want = expected.next().unwrap();
            if want.is_empty() {
                assert!(!local.exists());
            } else {
                assert_eq!(fs::read_to_string(&local).unwrap(), want);
                assert_eq!(targets.entry(want).or_insert(local.clone()), &local);
            }
            if want == "inside" {
                assert_eq!(local, to.join("in.dss"));
            }
        }
        assert!(lines.next().is_none());
    }
    assert!(expected.next().is_none());
    let files = contents(&to);
    assert_eq!(files.values().filter(|b| *b == b"one").count(), 1);
    assert!(!files.values().any(|b| b == b"output only"));
}

#[test]
fn local_paths_need_no_change() {
    let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-local").unwrap();
    let from = dir.0.join("model");
    let to = dir.0.join("copy");
    fs::create_dir(&from).unwrap();
    fs::write(from.join("M.prj"), "DSS File=dss\r\n").unwrap();
    fs::write(from.join("M.p01"), "Flow File=q01\nDSS File=out.dss\n").unwrap();
    fs::write(from.join("M.q01"), "DSS File=.\\in.dss  \n").unwrap();
    fs::write(from.join("in.dss"), "data").unwrap();
    copy(&from, &to, &["M.p01"]).unwrap();
    assert_eq!(contents(&from), contents(&to));
}

#[test]
fn a_link_to_a_parent_does_not_copy_the_project_again() {
    let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-link").unwrap();
    let parent = dir.0.join("projects");
    let from = parent.join("model");
    let to = dir.0.join("copy");
    fs::create_dir_all(&from).unwrap();
    fs::write(from.join("M.prj"), "project").unwrap();
    let link = from.join("back");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&parent, &link).unwrap();
    #[cfg(windows)]
    if std::os::windows::fs::symlink_dir(&parent, &link).is_err()
        && !quiet(Path::new("cmd"))
            .args(["/c", "mklink", "/J", "back", ".."])
            .current_dir(&from)
            .status()
            .is_ok_and(|s| s.success())
    {
        eprintln!("Skipping: cannot make a directory link or junction");
        return;
    }
    copy(&from, &to, &[]).unwrap();
    assert!(!to.join("back/model").exists());
    assert_eq!(fs::read(to.join("M.prj")).unwrap(), b"project");
}

#[test]
fn a_new_local_output_and_a_windows_filename() {
    let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-names").unwrap();
    let from = dir.0.join("model");
    let to = dir.0.join("copy");
    fs::create_dir(&from).unwrap();
    fs::write(dir.0.join("été.dss"), "rain").unwrap();
    let output = from.join("new.dss");
    fs::write(from.join("M.prj"), format!("DSS File={}", output.display())).unwrap();
    fs::write(from.join("M.p01"), "Flow File=q01\n").unwrap();
    fs::write(from.join("M.q01"), b"DSS File=..\\\xe9t\xe9.dss\n").unwrap();
    copy(&from, &to, &["M.p01"]).unwrap();
    assert_eq!(fs::read(to.join("M.prj")).unwrap(), b"DSS File=.\\new.dss");
    let flow = fs::read(to.join("M.q01")).unwrap();
    let folder = flow
        .strip_prefix(b"DSS File=.\\")
        .unwrap()
        .strip_suffix(b"\\\xe9t\xe9.dss\n")
        .unwrap();
    assert_eq!(
        fs::read(
            to.join(std::str::from_utf8(folder).unwrap())
                .join("été.dss")
        )
        .unwrap(),
        b"rain"
    );
}

#[cfg(windows)]
#[test]
fn an_unreadable_outside_input_stops_the_copy_and_names_the_file() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-locked").unwrap();
    let from = dir.0.join("model");
    fs::create_dir(&from).unwrap();
    fs::write(from.join("M.prj"), "Plan File=p01\n").unwrap();
    fs::write(from.join("M.p01"), "Flow File=u01\n").unwrap();
    fs::write(from.join("M.u01"), "DSS File=..\\locked.dss\n").unwrap();
    let _locked = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(dir.0.join("locked.dss"))
        .unwrap();
    let error = copy(&from, &dir.0.join("copy"), &["M.p01"]).unwrap_err();
    assert!(error.contains("locked.dss"), "{error}");
}

#[test]
fn geometry_can_name_an_earlier_result_and_only_selected_plans_need_inputs() {
    let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-prior").unwrap();
    let from = dir.0.join("model");
    let to = dir.0.join("copy");
    fs::create_dir(&from).unwrap();
    fs::write(dir.0.join("out.dss"), "old output").unwrap();
    fs::write(from.join("M.prj"), "\u{feff}DSS File=..\\out.dss\n").unwrap();
    fs::write(from.join("M.p01"), "Geom File=g01\n").unwrap();
    fs::write(from.join("M.g01"), "Prior WS Filename=M.p03.hdf\n").unwrap();
    fs::write(from.join("M.p03.hdf"), "prior").unwrap();
    fs::write(from.join("M.p02"), "Flow File=u02\n").unwrap();
    let flow = "DSS File=..\\out.dss\n";
    fs::write(from.join("M.u02"), flow).unwrap();
    copy(&from, &to, &["M.p01"]).unwrap();
    assert_eq!(fs::read(to.join("M.p03.hdf")).unwrap(), b"prior");
    assert_eq!(fs::read_to_string(to.join("M.u02")).unwrap(), flow);
    let project = fs::read_to_string(to.join("M.prj")).unwrap();
    assert!(project.starts_with("\u{feff}DSS File=.\\"));
    assert!(!contents(&to).values().any(|b| b == b"old output"));
}

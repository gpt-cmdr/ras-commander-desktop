use super::*;
use std::collections::BTreeMap;
use std::fs;
use std::sync::atomic::AtomicBool;

fn copy(from: &Path, to: &Path, plans: &[&str]) -> Result<(), String> {
    fs::create_dir(to).unwrap();
    let order = Order {
        project: from.join("M.prj"),
        runs_dir: from.join("runs"),
        plans: plans.iter().map(|p| from.join(p)).collect(),
        task: Task::Compute,
        hec_ras: Err(String::new()),
        precompute: None,
        notes: PathBuf::new(),
        named: None,
        texts: Texts::default(),
    };
    copy_project(&order, from, to, &|| false, &|_| {}).map(drop)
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

/// They are compared as they are read, before their line ends are made whole.
#[test]
fn a_text_that_was_looked_at_is_copied_as_it_was_or_not_at_all() {
    let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-files").unwrap();
    let from = dir.0.join("model");
    fs::create_dir(&from).unwrap();
    let texts = ["M.prj", "M.p01", "M.g02", "M.u01", "M.p02"].map(|name| {
        fs::write(from.join(name), "Geom File=g02\nFlow File=u01\n").unwrap();
        from.join(name)
    });
    let [project, plan, .., another] = &texts;
    // The other plan of the same question is in an order of its own.
    let looks = [plan, another].map(|p| Texts::of(project, p));
    let order = Order {
        project: project.clone(),
        runs_dir: from.join("runs"),
        plans: vec![plan.clone()],
        task: Task::Compute,
        hec_ras: Err(String::new()),
        precompute: None,
        named: None,
        notes: PathBuf::new(),
        texts: Texts::all(&looks),
    };
    let copied = || {
        let to = Temporary::new(&dir.0, "copy").unwrap();
        copy_project(&order, &from, &to.0, &|| false, &|_| {}).map(drop)
    };
    for text in &texts[..4] {
        let old = fs::read_to_string(text).unwrap();
        for new in [old.replace("01", "03"), old.replace('\n', "\r\n")] {
            fs::write(text, new).unwrap();
            assert_eq!(copied(), Err(CHANGED.into()), "{}", text.display());
        }
        fs::remove_file(text).unwrap();
        assert_eq!(copied(), Err(CHANGED.into()), "{}", text.display());
        fs::write(text, old).unwrap();
        assert_eq!(copied(), Ok(()));
    }
    fs::remove_file(another).unwrap();
    assert_eq!(copied(), Ok(()));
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
            "Flow File=f02\r\nGeom File=g01\r\nDSS Export Filename=..\\Shared\\one\\a.dss\r\n"
                .into(),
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
                "Other dSs FiLenaMe={}\r\nDSS File={}\r\nPrior WS Filename=..\\Shared\\prior.hdf",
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
        "", "", "one", "one", "two", "state", "", "one", "inside", "prior", "one",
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

/// How often a copy asks whether to stop, and that it does so every time.
#[test]
fn a_copy_can_be_stopped_before_each_file() {
    let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-stopped-copy").unwrap();
    let asked = |plans: usize, outside: usize| {
        let of = |what: &str| dir.0.join(format!("{what}-{plans}-{outside}"));
        let (from, shared) = (of("model"), of("shared"));
        fs::create_dir(&from).unwrap();
        fs::create_dir(&shared).unwrap();
        let mut project = String::new();
        let mut names = String::new();
        for n in 1..=outside {
            fs::write(shared.join(format!("{n}.dss")), "rain").unwrap();
            let name = format!("shared-{plans}-{outside}\\{n}.dss");
            names.push_str(&format!("DSS File=..\\{name}\n"));
        }
        for n in 1..=plans {
            project.push_str(&format!("Plan File=p0{n}\n"));
            fs::write(from.join(format!("M.p0{n}")), "Flow File=u01\n").unwrap();
        }
        fs::write(from.join("M.prj"), project).unwrap();
        fs::write(from.join("M.u01"), names).unwrap();
        let order = Order {
            project: from.join("M.prj"),
            runs_dir: from.join("runs"),
            plans: (1..=plans).map(|n| from.join(format!("M.p0{n}"))).collect(),
            task: Task::Compute,
            hec_ras: Err(String::new()),
            precompute: None,
            notes: PathBuf::new(),
            named: None,
            texts: Texts::default(),
        };
        let try_it = |stop_at: usize| {
            let to = of(&format!("copy-{stop_at}"));
            fs::create_dir(&to).unwrap();
            let asked = std::cell::Cell::new(0);
            let stopped = || asked.replace(asked.get() + 1) == stop_at;
            (
                copy_project(&order, &from, &to, &stopped, &|_| {}).map(drop),
                asked.get(),
            )
        };
        let (done, times) = try_it(usize::MAX);
        done.unwrap();
        for n in 0..times {
            assert_eq!(try_it(n), (Err(STOPPED.into()), n + 1));
        }
        // The last three times are about the last file outside: before it is opened, and before and
        // after its bytes. Stopped at the first of them, nothing is done with it any more.
        let to = of("gone");
        fs::create_dir(&to).unwrap();
        let (now, before) = (std::cell::Cell::new(0), contents(&to));
        let there = std::cell::RefCell::new(before);
        let stopped = || {
            let n = now.replace(now.get() + 1);
            if n == times - 4 {
                fs::remove_dir_all(&shared).unwrap();
                *there.borrow_mut() = contents(&to);
            }
            n == times - 3
        };
        let end = copy_project(&order, &from, &to, &stopped, &|_| {}).map(drop);
        assert_eq!(end, Err(STOPPED.into()), "a file that is gone was opened");
        assert_eq!(
            contents(&to),
            *there.borrow(),
            "an empty copy was made of it"
        );
        times
    };
    let least = asked(1, 1);
    // When its folder is listed, when it is read for names, before it is opened, and before and
    // after its bytes are copied.
    assert_eq!(asked(2, 1) - least, 5, "a plan");
    // When it is named, when it is looked for, before it is opened, and before and after its bytes
    // are copied.
    assert_eq!(asked(1, 2) - least, 5, "a file outside");
}

#[test]
fn local_paths_need_no_change() {
    let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-local").unwrap();
    let from = dir.0.join("model");
    let to = dir.0.join("copy");
    fs::create_dir(&from).unwrap();
    fs::write(from.join("M.prj"), "DSS File=dss\r\n").unwrap();
    fs::write(from.join("M.p01"), "Flow File=q01\r\nDSS File=out.dss\r\n").unwrap();
    fs::write(from.join("M.q01"), "DSS File=.\\in.dss  \r\n").unwrap();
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
        .trim_ascii_end()
        .strip_prefix(br"DSS File=.\")
        .unwrap()
        .strip_suffix(br"\file.dss")
        .unwrap();
    assert_eq!(
        fs::read(
            to.join(std::str::from_utf8(folder).unwrap())
                .join("file.dss")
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
    let text = crate::snapshots::clean(&from, &error);
    assert!(
        text.contains("can't be read") && text.contains("close that program"),
        "{text}"
    );
    assert!(!text.contains("locked.dss"), "{text}");
}

#[test]
fn a_copy_error_keeps_its_reason_in_the_snapshot() {
    let dir = Temporary::new(&std::env::temp_dir(), "ras-gui-copy-error").unwrap();
    let from = dir.0.join("model");
    fs::create_dir_all(from.join("terrain")).unwrap();
    let to = dir.0.join("copy");
    fs::create_dir(&to).unwrap();
    fs::write(to.join("terrain"), "in the way").unwrap();
    let order = Order {
        project: from.join("M.prj"),
        runs_dir: from.join("runs"),
        plans: vec![],
        task: Task::Compute,
        hec_ras: Err(String::new()),
        precompute: None,
        named: None,
        notes: PathBuf::new(),
        texts: Texts::default(),
    };
    let error = copy_project(&order, &from, &to, &|| false, &|_| {}).unwrap_err();
    assert!(error.contains("terrain"), "{error}");
    let text = crate::snapshots::clean(&from, &error);
    assert!(
        text.contains("could not be copied") && text.contains("HEC-RAS was not started"),
        "{text}"
    );
    assert!(!text.contains("terrain"), "{text}");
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

/// A project `M` beside a folder `Shared`, and what its copy says.
struct Model {
    dir: Temporary,
}

impl Model {
    fn new(name: &str, texts: &[(&str, &[u8])]) -> Self {
        let dir = Temporary::new(&std::env::temp_dir(), name).unwrap();
        fs::create_dir(dir.0.join("model")).unwrap();
        fs::create_dir(dir.0.join("Shared")).unwrap();
        for (file, text) in texts {
            fs::write(dir.0.join("model").join(file), text).unwrap();
        }
        Self { dir }
    }

    fn shared(&self, file: &str, contents: &str) -> PathBuf {
        let path = self.dir.0.join("Shared").join(file);
        fs::write(&path, contents).unwrap();
        path
    }

    fn copy(&self, plans: &[&str]) -> Result<(), String> {
        copy(&self.dir.0.join("model"), &self.dir.0.join("copy"), plans)
    }

    /// What a text of the copy says after `before`, up to `after`, as a file in the copy.
    /// Lines end with `\n` here, whatever the text has.
    fn named(&self, text: &str, before: &str, after: char) -> PathBuf {
        let bytes = fs::read(self.dir.0.join("copy").join(text)).unwrap();
        let text = String::from_utf8(bytes).expect("a name that every program reads alike");
        let text = text.replace("\r\n", "\n");
        let (_, rest) = text.split_once(before).unwrap();
        let name = rest.split(after).next().unwrap().trim();
        assert!(name.starts_with(".\\"), "{name} is outside the copy");
        let name = name.replace("&amp;", "&");
        let name = name.replace('\\', std::path::MAIN_SEPARATOR_STR);
        self.dir.0.join("copy").join(name)
    }

    fn has(&self, contents_of: &str) -> bool {
        let copy = contents(&self.dir.0.join("copy"));
        copy.values().any(|b| b == contents_of.as_bytes())
    }
}

/// HEC-RAS writes sediment and quasi-steady flow files in one line of XML.
#[test]
fn sediment_and_water_quality_files_are_followed() {
    let xml = |file: &str| {
        format!(
            "<?xml version=\"1.0\"?><Data><Data Source=\"1\"><DSS File=\"\" Path=\"\"/></Data>\
             <Data Source=\"1\"><DSS File=\"{file}\" Path=\"/A/B/C/\"/></Data></Data>"
        )
    };
    let model = Model::new(
        "ras-gui-sediment",
        &[
            ("M.prj", b"Plan File=p01\r\n"),
            (
                "M.p01",
                b"Flow File=q02\r\nSediment File=s01\r\nWater Quality File=w01\r\n\
                  Sediment Hotstart File=..\\Shared\\hot.hdf\r\n",
            ),
            ("M.q02", xml("..\\Shared\\flow.dss").as_bytes()),
            ("M.s01", xml("..\\Shared\\Bed &amp; load.dss").as_bytes()),
            ("M.w01", b"DSS File=..\\Shared\\quality.dss\r\n"),
        ],
    );
    let kinds = ["hot.hdf", "flow.dss", "Bed & load.dss", "quality.dss"];
    for kind in kinds {
        model.shared(kind, kind);
    }
    model.copy(&["M.p01"]).unwrap();
    let named = [
        model.named("M.p01", "Hotstart File=", '\r'),
        model.named(
            "M.q02",
            "<DSS File=\"\" Path=\"\"/></Data><Data Source=\"1\"><DSS File=\"",
            '"',
        ),
        model.named(
            "M.s01",
            "<DSS File=\"\" Path=\"\"/></Data><Data Source=\"1\"><DSS File=\"",
            '"',
        ),
        model.named("M.w01", "DSS File=", '\r'),
    ];
    for (file, contents) in named.iter().zip(kinds) {
        assert_eq!(fs::read_to_string(file).unwrap(), contents);
    }
}

/// The two bytes of `Ã©` are also a good `é` in UTF-8. Only one of the files is there.
#[test]
fn a_name_is_read_as_the_file_that_is_there() {
    for there in ["Ã©.dss", "é.dss"] {
        let model = Model::new(
            "ras-gui-letters",
            &[
                ("M.prj", b"Plan File=p01\n"),
                ("M.p01", b"Flow File=u01\n"),
                ("M.u01", b"DSS File=..\\Shared\\\xc3\xa9.dss\n"),
            ],
        );
        model.shared(there, there);
        model.copy(&["M.p01"]).unwrap();
        let named = model.named("M.u01", "DSS File=", '\n');
        assert_eq!(fs::read_to_string(named).unwrap(), there);
    }
}

#[test]
fn a_file_that_is_switched_off_is_not_copied_and_cannot_stop_the_run() {
    let model = Model::new(
        "ras-gui-off",
        &[
            ("M.prj", b"Plan File=p01\n"),
            ("M.p01", b"Flow File=u01\n"),
            (
                "M.u01",
                b"Use Restart= 0 \nRestart Filename=..\\Shared\\old.rst\n\
                  Boundary Location=R,A,1, , , , , \nFlow Hydrograph= 1 \n 5\n\
                  DSS File=..\\Shared\\flow.dss\nDSS Path=/A/\nUse DSS=False\n\
                  Boundary Location=R,A,2, , , , , \nGate Name=1\n\
                  Gate DSS Path=/B/\nGate Use DSS=True\n\
                  DSS File=..\\Shared\\gate.dss\nDSS Path=\nUse DSS=False\n\
                  Precipitation Mode=Disable\nMet BC=Precipitation|Mode=Gridded\n\
                  Met BC=Precipitation|Gridded DSS Filename=..\\Shared\\rain.dss\n",
            ),
        ],
    );
    for name in ["flow.dss", "rain.dss", "gate.dss"] {
        model.shared(name, name);
    }
    let mut old = fs::OpenOptions::new();
    old.write(true).create_new(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut old, 0);
    let _in_use = old.open(model.dir.0.join("Shared/old.rst")).unwrap();
    model.copy(&["M.p01"]).unwrap();
    assert!(!model.has("flow.dss") && !model.has("rain.dss"));
    assert!(model.has("gate.dss"));
    let names = [
        "Restart Filename=",
        "/B/\nGate Use DSS=True\nDSS File=",
        "Gridded DSS Filename=",
    ];
    let there = names.map(|n| model.named("M.u01", n, '\n').exists());
    assert_eq!(there, [false, true, false]);
}

/// The first plan makes the file, so it isn't there when the copy is made.
#[test]
fn a_file_that_is_not_there_yet_has_one_place_in_the_copy() {
    let model = Model::new(
        "ras-gui-chain",
        &[
            ("M.prj", b"Plan File=p01\nPlan File=p02\n"),
            ("M.p01", b"Flow File=u01\nDSS File=..\\Shared\\Chain.dss\n"),
            ("M.u01", b"Flow Title=1\nDSS File=..\\Gone\\never.dss\n"),
            ("M.p02", b"Flow File=u02\n"),
            ("M.u02", b"DSS File=..\\shared\\chain.dss\n"),
        ],
    );
    let model_dir = model.dir.0.join("model");
    if cfg!(not(windows)) {
        fs::write(model_dir.join("M.u02"), "DSS File=..\\Shared\\Chain.dss\n").unwrap();
    }
    model.copy(&["M.p01", "M.p02"]).unwrap();
    let made = model.named("M.p01", "DSS File=", '\n');
    assert_eq!(model.named("M.u02", "DSS File=", '\n'), made);
    assert!(made.parent().unwrap().is_dir() && !made.exists());
    assert_ne!(model.named("M.u01", "DSS File=", '\n'), made);
}

/// `C:name` is meant from the folder HEC-RAS works in, not from the one this program works in.
#[cfg(windows)]
#[test]
fn a_drive_without_a_folder_means_the_project() {
    let model = Model::new("ras-gui-drive", &[("M.prj", b"Plan File=p01\n")]);
    let dir = model.dir.0.join("model");
    let drive = &dir.to_str().unwrap()[..2];
    let texts = [
        ("M.p01", "Flow File=u01\n".to_owned()),
        ("M.u01", format!("DSS File={drive}in.dss\n")),
        ("in.dss", "inside".into()),
    ];
    for (name, text) in &texts {
        fs::write(dir.join(name), text).unwrap();
    }
    model.copy(&["M.p01"]).unwrap();
    let named = model.named("M.u01", "DSS File=", '\n');
    assert_eq!(named, model.dir.0.join("copy").join(".\\in.dss"));
    // Letters of another size, and a folder that is not there yet.
    let upper = dir.to_str().unwrap().to_uppercase();
    fs::write(
        dir.join("M.p01"),
        format!("DSS File={upper}\\New\\out.dss\n"),
    )
    .unwrap();
    fs::remove_dir_all(model.dir.0.join("copy")).unwrap();
    model.copy(&["M.p01"]).unwrap();
    let named = model.named("M.p01", "DSS File=", '\n');
    assert_eq!(named, model.dir.0.join("copy").join(".\\New\\out.dss"));
}

/// Pictures of rain can have files beside them that belong to them, so they are read where they are.
#[cfg(windows)]
#[test]
fn rain_from_pictures_is_read_in_place_and_tried_first() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let flow = b"Precipitation Mode=Enable\nMet BC=Precipitation|Mode=Gridded\n\
        Met BC=Precipitation|Gridded Source=GDAL Raster File(s)\n\
        Met BC=Precipitation|Gridded GDAL Filename=..\\Shared\\rain.nc\n";
    let texts: [(&str, &[u8]); 3] = [
        ("M.prj", b"Plan File=p01\n"),
        ("M.p01", b"Flow File=u01\n"),
        ("M.u01", flow),
    ];
    let model = Model::new("ras-gui-raster", &texts);
    let rain = model.shared("rain.nc", "rain");
    model.copy(&["M.p01"]).unwrap();
    let text = fs::read_to_string(model.dir.0.join("copy/M.u01")).unwrap();
    assert_eq!(text.replace("\r\n", "\n").as_bytes(), flow);
    assert!(!model.has("rain"));
    fs::remove_dir_all(model.dir.0.join("copy")).unwrap();
    let _in_use = fs::OpenOptions::new().read(true).share_mode(0).open(&rain);
    let error = model.copy(&["M.p01"]).unwrap_err();
    assert!(error.contains("rain.nc"), "{error}");
}

/// Stopping, and a file that another program writes meanwhile, are noticed between two pieces.
#[test]
fn the_copy_can_be_stopped_and_is_never_half_of_a_changed_file() {
    let model = Model::new(
        "ras-gui-meanwhile",
        &[
            ("M.prj", b"Plan File=p01\n"),
            ("M.p01", b"Flow File=u01\n"),
            ("M.u01", b"DSS File=..\\Shared\\big.dss\n"),
        ],
    );
    let big = model.shared("big.dss", "");
    fs::File::options()
        .write(true)
        .open(&big)
        .unwrap()
        .set_len(9 << 20)
        .unwrap();
    let from = model.dir.0.join("model");
    let cancel = AtomicBool::new(false);
    let stop = || cancel.load(Ordering::Relaxed);
    let try_it = |to: &str, meanwhile: &dyn Fn()| {
        let to = model.dir.0.join(to);
        fs::create_dir(&to).unwrap();
        let order = Order {
            project: from.join("M.prj"),
            runs_dir: from.join("runs"),
            plans: vec![from.join("M.p01")],
            task: Task::Compute,
            hec_ras: Err(String::new()),
            precompute: None,
            notes: PathBuf::new(),
            named: None,
            texts: Texts::default(),
        };
        copy_project(&order, &from, &to, &stop, &|_| meanwhile()).map(drop)
    };
    try_it("whole", &|| ()).unwrap();
    let error = try_it("changed", &|| fs::write(&big, "new").unwrap()).unwrap_err();
    assert!(error.contains("big.dss"), "{error}");
    fs::File::options()
        .write(true)
        .open(&big)
        .unwrap()
        .set_len(9 << 20)
        .unwrap();
    let stopped = try_it("stopped", &|| cancel.store(true, Ordering::Relaxed));
    assert_eq!(stopped, Err(STOPPED.into()));
}

/// Each of these texts reads a file that another line of it, or another rule, has switched off.
#[test]
fn a_file_that_one_line_switches_off_and_another_reads_is_copied() {
    let boundary = "Boundary Location=R,A,1, , , , , \nFlow Hydrograph= 0 \n";
    let off = "DSS File=..\\Shared\\in.dss\nDSS Path=/A/\nUse DSS=False\n";
    for (reads, text) in [
        (
            "Point DSS Filename=",
            "Precipitation Mode=Enable\nMet BC=Precipitation|Mode=Point\n\
             Met BC=Precipitation|Point DSS Filename=..\\Shared\\in.dss\n"
                .to_owned(),
        ),
        (
            "Gate DSS File=",
            format!(
                "{boundary}{off}{boundary}Gate Name=1\nGate DSS File=..\\Shared\\in.dss\n\
                 Gate DSS Path=/B/\nGate Use DSS=True\n"
            ),
        ),
        (
            "Flow Hydrograph= 0 \nDSS File=",
            format!(
                "{boundary}DSS File=..\\Shared\\in.dss\nDSS Path=/A/\nUse DSS=True\n\
                 Observed Stage and Flow Hydrograph= 0 \nDSS File=..\\Shared\\seen.dss\n\
                 DSS Path=/O/\nUse DSS=False\n"
            ),
        ),
        (
            "Use DSS=True\nDSS File=",
            format!(
                "{boundary}{off}{boundary}Use DSS=True\nDSS File=\"..\\Shared\\in.dss\"\nDSS Path=/A/\n"
            ),
        ),
    ] {
        let texts: [(&str, &[u8]); 3] = [
            ("M.prj", b"Plan File=p01\n"),
            ("M.p01", b"Flow File=u01\n"),
            ("M.u01", text.as_bytes()),
        ];
        let model = Model::new("ras-gui-on-and-off", &texts);
        model.shared("in.dss", "read");
        model.copy(&["M.p01"]).unwrap();
        let text = fs::read_to_string(model.dir.0.join("copy/M.u01")).unwrap();
        let text = text.replace('"', "");
        fs::write(model.dir.0.join("copy/M.u01"), text).unwrap();
        let named = model.named("M.u01", reads, '\n');
        let read = fs::read_to_string(&named).unwrap_or_default();
        assert_eq!(read, "read", "{reads}");
    }
}

/// .NET programs begin their files with this mark.
#[test]
fn a_mark_at_the_start_of_a_text_hides_nothing() {
    let xml =
        b"\xef\xbb\xbf<?xml version=\"1.0\"?><Data><DSS File=\"..\\Shared\\bed.dss\"/></Data>";
    let texts: [(&str, &[u8]); 3] = [
        ("M.prj", b"Plan File=p01\n"),
        ("M.p01", b"Sediment File=s01\n"),
        ("M.s01", xml),
    ];
    let model = Model::new("ras-gui-mark", &texts);
    model.shared("bed.dss", "bed");
    model.copy(&["M.p01"]).unwrap();
    let named = model.named("M.s01", "<DSS File=\"", '"');
    assert_eq!(fs::read_to_string(named).unwrap(), "bed");
    // Text of two bytes a letter can't be followed, and is not let through.
    fs::write(model.dir.0.join("model/M.s01"), b"\xff\xfe<\0D\0/\0>\0").unwrap();
    fs::remove_dir_all(model.dir.0.join("copy")).unwrap();
    let error = model.copy(&["M.p01"]).unwrap_err();
    assert!(
        error.contains("M.s01") && error.contains("UTF-16"),
        "{error}"
    );
}

/// What HEC-RAS leaves in the copy for plan 02, computed, with a restart file.
fn computed(copy: &Path) {
    let write = |name: &str, bytes: &[u8]| fs::write(copy.join(name), bytes).unwrap();
    write("M.p02.hdf", &crate::made_up::hdf("02", ""));
    write("M.x04", crate::made_up::execution("02").as_bytes());
    write("M.b02", crate::made_up::boundary("02").as_bytes());
    write("M.p02.02JAN2000 0000.rst", b"state");
}

/// Plan 02 of a project that has a DSS file, its order, and what its copy takes note of.
fn started(name: &str, dss: &str) -> (Model, Order, Extras) {
    let plan = format!("Geom File=g04\nFlow File=u01\nDSS File={dss}\n");
    let texts: [(&str, &[u8]); 3] = [
        ("M.prj", b"Plan File=p02\n"),
        ("M.p02", plan.as_bytes()),
        ("M.dss", b"own"),
    ];
    let model = Model::new(name, &texts);
    let [from, to] = ["model", "copy"].map(|n| model.dir.0.join(n));
    fs::create_dir(&to).unwrap();
    let order = Order {
        project: from.join("M.prj"),
        runs_dir: from.join("runs"),
        plans: vec![from.join("M.p02")],
        task: Task::Compute,
        hec_ras: Err(String::new()),
        precompute: None,
        notes: PathBuf::new(),
        named: None,
        texts: Texts::default(),
    };
    fs::create_dir_all(made_dir(&order.runs_dir)).unwrap();
    let (written, _) = copy_project(&order, &from, &to, &|| false, &|_| {}).unwrap();
    let extras = Extras::new(&to, written);
    (model, order, extras)
}

/// The names of what was kept for the one plan of an order.
fn kept(order: &Order) -> Vec<String> {
    let results = made(&order.runs_dir, &order.plans[0]);
    assert_eq!(results.len(), 1, "the results are there");
    let files = contents(results[0].parent().unwrap()).into_keys();
    files.map(|f| f.display().to_string()).collect()
}

/// Keeps what its copy has, in one folder also the second time.
fn keep_all(copy: &Path, order: &Order, extras: &mut Extras) -> Result<Option<String>, NotKept> {
    let to = made_dir(&order.runs_dir).join("M.p02-1");
    let extras = Some((extras, true));
    keep(copy, &order.plans[0], &to, order.task, false, extras)
}

/// A run can take a day. A DSS file that another program holds must not cost its results.
#[cfg(windows)]
#[test]
fn a_file_in_use_does_not_cost_the_results() {
    use std::os::windows::fs::OpenOptionsExt as _;

    for (others_may, there) in [(1, true), (0, false)] {
        let (model, order, mut extras) = started("ras-gui-in-use", "..\\Shared\\Out.dss");
        let copy = model.dir.0.join("copy");
        computed(&copy);
        let out = copy.join("outside-1").join("Out.dss");
        fs::write(&out, "output").unwrap();
        let mut held = fs::OpenOptions::new();
        let _held = held.read(true).share_mode(others_may).open(&out).unwrap();
        keep_all(&copy, &order, &mut extras).unwrap();
        let kept = kept(&order);
        assert!(
            kept.contains(&"M.p02.02JAN2000 0000.rst".to_owned()),
            "{kept:?}"
        );
        assert_eq!(kept.contains(&"Out.dss".to_owned()), there, "{kept:?}");
        let results = &made(&order.runs_dir, &order.plans[0])[0];
        let lost = extras::not_kept(results).unwrap_or_default();
        assert_eq!(lost.contains("Out.dss"), !there, "{lost}");
        let named = extras::beside(results);
        assert_eq!(named.len(), 1 + usize::from(there), "{named:?}");
    }
}

/// A run whose results could not be moved out of the copy must not stand in the list as a good one.
#[cfg(windows)]
#[test]
fn results_that_cannot_be_kept_are_no_good_run() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let (model, order, mut extras) = started("ras-gui-not-moved", "dss");
    let copy = model.dir.0.join("copy");
    computed(&copy);
    let to = made_dir(&order.runs_dir).join("M.p02-1");
    fs::create_dir(&to).unwrap();
    let run = NativeRun::starting(&order.plans[0], "6.6", Task::Compute, "", "");
    attempt::save(&to, DEEP, &run).unwrap();
    let mut held = fs::OpenOptions::new();
    let held = held.read(true).share_mode(0).open(copy.join("M.x04"));
    let kept = keep_all(&copy, &order, &mut extras);
    assert!(matches!(kept, Err(NotKept::NotYet(why)) if why.contains("M.x04")));
    let listed = runs(&order.runs_dir, &order.project);
    assert!(listed[0].status() != crate::engine::Status::Written && listed[0].why().is_some());
    drop(held.unwrap());
    computed(&copy);
    keep_all(&copy, &order, &mut extras).unwrap();
    let listed = runs(&order.runs_dir, &order.project);
    let [run] = &listed[..] else {
        panic!("{listed:?}")
    };
    assert_eq!((run.hec_ras.as_str(), run.why()), ("6.6", None));
}

/// Both notes are tried: one that can't be written does not take the other with it.
#[cfg(windows)]
#[test]
fn a_note_that_cannot_be_written_does_not_take_the_messages_with_it() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let (model, _, mut extras) = started("ras-gui-no-note", "..\\Shared\\Out.dss");
    let copy = model.dir.0.join("copy");
    computed(&copy);
    let out = copy.join("outside-1").join("Out.dss");
    fs::write(&out, "output").unwrap();
    let mut held = fs::OpenOptions::new();
    let _held = held.read(true).share_mode(0).open(&out).unwrap();
    extras.messages = vec!["RAS: x".into()];
    let to = model.dir.0.join("to");
    fs::create_dir_all(to.join("not kept.txt")).unwrap();
    extras.keep(&to, true).unwrap_err();
    assert_eq!(
        extras::messages(&to.join("M.p02.hdf")).as_deref(),
        Some("RAS: x")
    );
}

/// The user can go on working in the project while HEC-RAS computes its copy.
#[test]
fn a_plan_that_was_changed_or_deleted_meanwhile_does_not_cost_its_results() {
    for now in [None, Some("Geom File=g05\n"), Some("Plan Title=T\n")] {
        let (model, order, mut extras) = started("ras-gui-changed-meanwhile", "dss");
        let copy = model.dir.0.join("copy");
        computed(&copy);
        match now {
            Some(text) => fs::write(&order.plans[0], text).unwrap(),
            None => fs::remove_file(&order.plans[0]).unwrap(),
        }
        keep_all(&copy, &order, &mut extras).unwrap();
        let kept = kept(&order);
        for file in ["M.p02.hdf", "M.x04", "M.b02"] {
            assert!(kept.contains(&file.to_owned()), "{now:?}: {kept:?}");
        }
    }
}

#[test]
fn what_hec_ras_wrote_is_told_from_what_it_only_opened() {
    // The name in the plan, where HEC-RAS puts it, and what is kept of it.
    for (dss, wrote, name) in [
        // HEC-DSS adds the ending itself.
        ("..\\Shared\\Out", "outside-1/Out.dss", "Out.dss"),
        ("..\\Shared\\ba?d.dss", "outside-1/file.dss", "file.dss"),
        ("dss", "M.dss", "M.dss"),
        ("New.dss", "New.dss", "New.dss"),
        // The name of a note that is kept beside the results too.
        (
            "Messages of HEC-RAS.txt",
            "Messages of HEC-RAS.txt",
            "2-Messages of HEC-RAS.txt",
        ),
    ] {
        let (model, order, mut extras) = started("ras-gui-wrote", dss);
        let copy = model.dir.0.join("copy");
        computed(&copy);
        extras.messages = vec!["RAS: x".into()];
        // Opened, so its time is new.
        let own = fs::File::options().write(true).open(copy.join("M.dss"));
        own.unwrap().set_modified(SystemTime::now()).unwrap();
        fs::write(copy.join(wrote), "output").unwrap();
        keep_all(&copy, &order, &mut extras).unwrap();
        let mut dss = kept(&order);
        dss.retain(|f| f.ends_with(".dss") || f.starts_with("2-"));
        assert_eq!(dss, [name]);
    }
}

/// The window was ended by force when only the first of two files with one name was kept.
#[test]
fn files_of_one_name_are_both_kept_after_a_forced_end() {
    let (model, _, mut extras) = started("ras-gui-one-name", "..\\Shared\\New.dss");
    let copy = model.dir.0.join("copy");
    let [first, second] = ["New.dss", "outside-1/New.dss"].map(|f| copy.join(f));
    fs::write(&first, "first").unwrap();
    fs::write(&second, "the second").unwrap();
    let to = model.dir.0.join("to");
    fs::create_dir(&to).unwrap();
    extras.note(&to);
    let noted = serde_json::to_value(&extras).unwrap();
    extras.keep(&to, true).unwrap();
    fs::rename(to.join("2-New.dss"), &second).unwrap();
    let mut extras: Extras = serde_json::from_value(noted).unwrap();
    extras.keep(&to, true).unwrap();
    let kept = |name: &str| fs::read_to_string(to.join(name)).unwrap();
    assert_eq!(
        [kept("New.dss"), kept("2-New.dss")],
        ["first", "the second"]
    );
}

/// The plan after it writes into the DSS file that could not be moved. Both have its name.
#[cfg(windows)]
#[test]
fn a_late_file_that_the_next_plan_writes_into_stays_as_it_is() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let (model, _, mut extras) = started("ras-gui-late-and-next", "dss");
    let copy = model.dir.0.join("copy");
    let [first, second] = ["first", "second"].map(|f| model.dir.0.join(f));
    for folder in [&first, &second] {
        fs::create_dir(folder).unwrap();
    }
    let dss = copy.join("M.dss");
    fs::write(&dss, "one").unwrap();
    let held = fs::File::options().read(true).share_mode(0).open(&dss);
    extras.keep(&first, false).unwrap();
    drop(held.unwrap());
    fs::write(&dss, "one and two").unwrap();
    extras.keep(&second, true).unwrap();
    assert_eq!(fs::read(second.join("M.dss")).unwrap(), b"one and two");
    assert!(!first.join("M.dss").exists(), "it is not of the first plan");
    assert_eq!(
        fs::read(&dss).unwrap(),
        b"one and two",
        "it was the only copy"
    );
    let lost = extras::not_kept(&first.join("M.p02.hdf")).unwrap();
    assert!(lost.contains("was changed after HEC-RAS had"), "{lost}");
    assert_eq!(extras::not_kept(&second.join("M.p02.hdf")), None);
}

/// Git and other programs save texts with other ends of lines. HEC-RAS then finds nothing in them and
/// waits forever.
#[test]
fn hec_ras_gets_the_ends_of_lines_it_can_read() {
    let xml = b"<?xml version=\"1.0\"?>\n<Data/>\n";
    let texts: [(&str, &[u8]); 6] = [
        ("M.prj", b"Proj Title=T\nPlan File=p01\nPlan File=p02\n"),
        (
            "M.p01",
            b"Plan Title=T\r\nGEOM FILE= G01\nFlow File=u01\r\nSediment File=s01\n",
        ),
        ("M.g01", b"Geom Title=G\r\r\n\nRiver Reach=A,B\n"),
        // The mark of UTF-8 is no part of the first name.
        (
            "M.p02",
            b"\xef\xbb\xbfGeom File=g03\rPlan Title=T\r\rFlow File=u01\r",
        ),
        // Not a text, whatever its name says.
        ("M.u01", b"Flow Title=F\n\0\n"),
        ("M.s01", xml),
    ];
    let model = Model::new("ras-gui-lines", &texts);
    model.copy(&["M.p01", "M.p02"]).unwrap();
    let copy = |name: &str| fs::read(model.dir.0.join("copy").join(name)).unwrap();
    let project = b"Proj Title=T\r\nPlan File=p01\r\nPlan File=p02\r\n";
    assert_eq!(copy("M.prj"), project);
    let plan = b"Plan Title=T\r\nGEOM FILE= G01\r\nFlow File=u01\r\nSediment File=s01\r\n";
    assert_eq!(copy("M.p01"), plan);
    assert_eq!(copy("M.g01"), b"Geom Title=G\r\n\r\nRiver Reach=A,B\r\n");
    assert_eq!(copy("M.u01"), b"Flow Title=F\n\0\n");
    assert_eq!(copy("M.s01"), xml);
    let plan = b"\xef\xbb\xbfGeom File=g03\r\nPlan Title=T\r\n\r\nFlow File=u01\r\n";
    assert_eq!(copy("M.p02"), plan);
    for (plan, geometry) in [("M.p01", "01"), ("M.p02", "03")] {
        let plan = model.dir.0.join("model").join(plan);
        assert_eq!(geometry_number(&plan).as_deref(), Some(geometry));
    }
}

/// Nor does HEC-RAS begin with the next plan then.
#[test]
fn stop_when_hashing_preserves_the_native_time_and_records_why() {
    let (model, mut order, extras) = started("ras-gui-stop-at-hash", "dss");
    order.notes = model.dir.0.join("notes");
    computed(&model.dir.0.join("copy"));
    crate::validate::stop_on_hash(|cancel| {
        let number = attempt::new_key().unwrap();
        let mut job = Job::begin(&order, &number).unwrap();
        job.extras = extras;
        let end = serde_json::json!({"ended": "02", "at": runs::now_ms()});
        let end = format!("RAS-GUI {end}");
        job.hear(&end, &mut Default::default(), Some(cancel), &|_| ());
        assert!(!order.notes.join(number).join("02.taken").exists());
        let listed = runs(&order.runs_dir, &order.project);
        let r = &listed[0];
        assert_eq!(
            r.result_hash_issue,
            Some(crate::validate::HashIssue::Stopped)
        );
        assert!(r.result_sha256.is_none());
        job.close(1);
        r.seconds
    });
}

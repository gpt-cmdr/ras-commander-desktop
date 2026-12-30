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
    copy_project(&order, from, to, &AtomicBool::new(false), &|_| {}).map(drop)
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
    fn named(&self, text: &str, before: &str, after: char) -> PathBuf {
        let bytes = fs::read(self.dir.0.join("copy").join(text)).unwrap();
        let text = String::from_utf8(bytes).expect("a name that every program reads alike");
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
    assert_eq!(fs::read(model.dir.0.join("copy/M.u01")).unwrap(), flow);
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
        };
        copy_project(&order, &from, &to, &cancel, &|_| meanwhile()).map(drop)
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

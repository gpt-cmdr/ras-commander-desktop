//! A comparison as one file (2.11): what is in it and what isn't.
use super::*;
use ras_gui_core::validate::Fact;
use ras_gui_core::validate::report::{About, Picture, make};
use serde_json::Value;
use std::path::Path;

#[path = "../data/saved.rs"]
mod saved;
use saved::{agree, data, json, lines, plain};

const MARKS: [&[u8]; 2] = [b"one", b"two"];

fn about() -> About {
    About {
        project: "Small river".into(),
        file: folder().join("Small.prj"),
        plan: "p07".into(),
        title: "Large storm".into(),
        saved: "2027-01-01 07:15:00 (UTC-05:00)".into(),
        version: "0.9.0".into(),
        out_of_date: Some(false),
        ..About::default()
    }
}

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
}

/// The row that the program draws, as if it had been drawn.
fn picture(c: &Comparison) -> Option<Picture> {
    let drawn = |r: &Row| r.quantity == HighestWaterSurface && r.numbers.is_some();
    Some(Picture {
        png: vec![1, 2, 3],
        row: c.rows.iter().position(drawn)?,
        marked: true,
        key: vec![(vec![[184, 72, 0]], "+1".into())],
        ..Picture::default()
    })
}

fn of(c: &Comparison, about: &About) -> (String, Value) {
    let picture = picture(c);
    let picture = picture.as_ref().ok_or("No row of it has a map.");
    let page = make(c, about, picture, MARKS);
    let json = json(&page);
    (page, json)
}

fn metric(mut f: File) -> File {
    f.say("", "Units System", &[], Values::Text(texts(&["SI Units"])));
    f
}

/// Every kind of model that the page can compare.
fn kinds() -> Vec<(&'static str, Comparison)> {
    let changed = || {
        let mut f = mixed();
        f.set(&high(&area("North", HIGHEST_LEVEL)), [0, 0], 10.046875);
        f.set(&high(&area("South", HIGHEST_LEVEL)), [0, 2], 23.123456);
        f.set(&high(&area("North", HIGHEST_SPEED)), [0, 2], 2.0);
        f.set(&time(&area("North", LEVEL)), [1, 2], f64::NAN);
        f.set(&time("Cross Sections/Flow"), [1, 1], 2777.77);
        f.set(&time("Reference Lines/Flow"), [1, 0], 400.0);
        f
    };
    let flows = [[1000.0, 5.0], [9000.0, 5.0], [3000.0, 5.0], [4000.0, 5.0]];
    let mut other = flows;
    other[1][0] = 8999.5;
    let end = "02Jan2024 01:00:00";
    let mut nothing = both(&mixed(), &changed());
    for r in &mut nothing.rows {
        (r.numbers, r.word) = (None, r.word.map(|_| NotCompared));
        r.reason = Some("The second result has no cells.".into());
    }
    vec![
        ("2D", both(&pure([1., 2., 3.]), &pure([1.5, -2., 2.9]))),
        (
            "1D",
            both(&river(&TIMES, end, &flows), &river(&TIMES, end, &other)),
        ),
        ("mixed, several 2D areas", both(&mixed(), &changed())),
        ("metric", both(&metric(mixed()), &metric(changed()))),
        ("nothing compared", nothing),
        (
            "repeats",
            repeated(&mixed(), &changed(), &changed(), &mixed()),
        ),
        (
            "two solvers",
            both(&origins::solver(), &{
                let mut f = origins::solver();
                f.set(&high("Cross Sections/Maximum Flow"), [0, 1], 2110.0);
                f
            }),
        ),
    ]
}

#[test]
fn page_and_numbers_agree_with_the_comparison_for_every_kind_of_model() {
    for (name, c) in kinds() {
        let (report, json) = of(&c, &about());
        let count = agree(&report, &json);
        println!("{name}: {} rows, {count} numbers", c.rows.len());
        assert_eq!(count == 0, name == "nothing compared", "{name}");
        // Every row of the comparison is there in its order, and its exact numbers.
        let rows = json["rows"].as_array().unwrap();
        assert_eq!(rows.len(), c.rows.len());
        for (r, row) in c.rows.iter().zip(rows) {
            assert_eq!(row["quantity"], r.quantity.to_string());
            assert_eq!(row["place_kind"], r.kind.to_string());
            let exact = |v: &Value, x: f64| {
                let v = v["value"].as_f64().unwrap();
                assert!((v - x).abs() <= x.abs() * 1e-15, "{v} {x}");
            };
            match &r.numbers {
                Some(Numbers::Differences(d)) => {
                    let of = &row["differences"];
                    assert_eq!(of["outside"], d.outside);
                    if let Some(l) = &d.largest {
                        exact(&of["largest"]["difference"], l.difference);
                        exact(&of["largest"]["first"], l.values[0]);
                        exact(&of["largest"]["second"], l.values[1]);
                    }
                }
                Some(Numbers::Flooded(f)) => {
                    exact(&row["flooded"]["in_both"]["area"], f.in_both.area);
                }
                Some(Numbers::Volume(pair)) => {
                    exact(&row["volume_error"][1]["error"], pair[1].error.unwrap());
                }
                None => assert!(row["reason"].as_str().is_some_and(|s| !s.is_empty())),
            }
        }
    }
}

/// A number that is rounded on its way, or written with other digits than in the window, isn't the same.
#[test]
fn numbers_keep_every_digit_in_one_file_and_those_of_the_window_in_the_other() {
    let mut c = both(&pure([1., 2., 3.]), &pure([1.5, 2., 3.]));
    let Some(Numbers::Differences(d)) = &mut c.rows[0].numbers else {
        panic!()
    };
    let exact = [1. / 3., 1., 2. / 3.];
    (d.mean, d.size_99) = (Some(1. / 7.), Some(2. / 3.));
    let l = d.largest.as_mut().unwrap();
    (l.values, l.difference) = ([exact[0], exact[1]], exact[2]);
    let (report, json) = of(&c, &about());
    let d = &json["rows"][0]["differences"];
    let l = &d["largest"];
    for (number, exact) in [
        (&l["first"], exact[0]),
        (&l["second"], exact[1]),
        (&l["difference"], exact[2]),
        (&d["mean"], 1. / 7.),
    ] {
        let value = number["value"].as_f64().unwrap();
        assert!((value - exact).abs() < 1e-15, "{value}, not {exact}");
    }
    let line = lines(&report).remove(0);
    assert_eq!(line.get("Largest difference"), "0.667");
    assert_eq!(line.get("Exact difference"), "0.6666666666666666");
    assert_eq!(line.get("First"), "0.3333333333333333");
}

#[test]
fn results_and_repeats_keep_their_places() {
    let (_, c) = kinds().remove(5);
    let (report, json) = of(&c, &about());
    let named = |i: usize| json["results"][i]["which"].as_str().unwrap().to_owned();
    assert_eq!(
        [0, 1, 2, 3].map(named),
        ["First", "Second", "Repeat 1", "Repeat 2"]
    );
    for (i, f) in c.files.iter().enumerate() {
        let hash: String = f.sha256.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(json["results"][i]["sha256"], hash);
        let head = report
            .find("HEC-RAS&#39;s own repeats</h2>")
            .or_else(|| report.find("HEC-RAS's own repeats</h2>"));
        assert_eq!(report.find(&hash).unwrap() > head.unwrap(), i > 1);
    }
    assert!(plain(&report).contains("lowest "));
}

#[test]
fn changed_tolerances_say_so_and_keep_the_usual_ones_beside_them() {
    let usual = both(&mixed(), &mixed());
    let (report, json) = of(&usual, &about());
    assert!(report.contains("<h2>Usual tolerances</h2>") && !report.contains("Tolerances changed"));
    assert!(
        json["tolerances"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["changed"] == false)
    );
    let set = Settings {
        water_surface: 0.25,
        highest_flow_time: Some(90.),
        ..Settings::of("ft")
    };
    let c = tried(&mixed(), &mixed(), Some(set)).unwrap();
    let (report, json) = of(&c, &about());
    assert!(report.contains("<h2>Tolerances changed</h2>") && !report.contains("Usual tolerances"));
    let line = "<p>Tolerances changed: water surface 0.25 ft, peak time 90 s</p>";
    assert!(between(&report, "<h2>Overview</h2>", "<table").contains(line));
    for t in json["tolerances"].as_array().unwrap() {
        let changed = ["Water surface", "Peak time"].contains(&t["name"].as_str().unwrap());
        assert_eq!(t["changed"], changed, "{t}");
    }
    let t = &json["tolerances"][0];
    assert_eq!(
        (t["used"]["value"].as_f64(), t["usual"]["value"].as_f64()),
        (Some(0.25), Some(0.01))
    );
    let t = &json["tolerances"][4];
    assert!(
        t["usual"]["value"].is_null() && t["usual"]["reason"] == "One mapping output interval."
    );
}

#[test]
fn what_is_no_number_has_a_reason() {
    let mut c = both(&pure([1., 2., 3.]), &pure([1.5, 2., 3.]));
    for r in &mut c.rows {
        if let Some(Numbers::Differences(d)) = &mut r.numbers {
            (d.mean, d.size_99) = (Some(f64::NAN), None);
            let l = d.largest.as_mut().unwrap();
            (l.values[0], l.difference) = (f64::NEG_INFINITY, -0.);
        }
    }
    let report = of(&c, &about()).0;
    for word in ["NaN", "nan", "inf\"", "Infinity", "-0.0", "-0,"] {
        assert!(!data(&report).contains(word), "{word}");
    }
    let json = of(&c, &about()).1;
    let d = &json["rows"][0]["differences"];
    for n in [&d["mean"], &d["size_99_percent"], &d["largest"]["first"]] {
        assert!(
            n["value"].is_null() && n["reason"].is_string() && n["unit"] == "ft",
            "{n}"
        );
    }
}

/// Who and where this is, as far as the computer says it.
fn private() -> Vec<String> {
    let mut all = vec![
        folder().to_str().unwrap().to_owned(),
        "secret client".into(),
    ];
    all.extend(
        ["USERNAME", "COMPUTERNAME", "USER", "HOSTNAME"]
            .iter()
            .filter_map(|v| std::env::var(v).ok()),
    );
    all.retain(|s| !s.is_empty());
    all
}

fn holds(text: &str, what: &str) -> bool {
    // In the file for programs a backslash is written twice.
    let text = text.replace("\\\\", "\\").to_lowercase().replace('\\', "/");
    let what = what.to_lowercase().replace('\\', "/");
    let end = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    text.match_indices(&what).any(|(i, _)| {
        end(text[..i].chars().next_back()) && end(text[i + what.len()..].chars().next())
    })
}

/// A comparison with what is private in every text that can hold it.
fn telling() -> (Comparison, About, Picture) {
    let (_, mut c) = kinds().remove(5);
    let all = private();
    let path = format!(
        "{}{}secret client{}M.p01.hdf",
        all[0],
        std::path::MAIN_SEPARATOR,
        std::path::MAIN_SEPARATOR
    );
    let path = path.as_str();
    let who = all[2..].join(" on ");
    let error = format!("{path}: access is denied for {who}");
    let mut names = 0;
    for r in &mut c.rows {
        (r.reason, r.detail) = (Some(error.clone()), Some(error.clone()));
        if let Some(Numbers::Differences(d)) = &mut r.numbers {
            d.largest.as_mut().unwrap().place = Place::Name(vec![path.into(), "900".into()]);
            names += 1;
        }
        if let Some(Numbers::Volume(pair)) = &mut r.numbers {
            pair[0].unit = path.into();
        }
        if let Some(s) = &mut r.repeats {
            (s.place, s.unit) = (Some(Place::Name(vec![path.into()])), path.into());
        }
        r.left_out.places[1] = vec![Place::Name(vec![path.into()])];
        if let Kind::Cells(a) | Kind::Faces(a) | Kind::Area(a) = &mut r.kind {
            *a = path.into();
        }
        for l in &mut r.lacks {
            l.what = path.into();
        }
    }
    assert!(names > 3);
    c.excluded = vec![ras_gui_core::validate::Refused {
        reason: error.clone(),
        detail: Some(error.clone()),
    }];
    let about = About {
        project: format!("Study in {path}"),
        plan: format!("p07 {path}"),
        title: format!("From {path}"),
        status: vec![error.clone()],
        ..about()
    };
    let picture = Picture {
        notes: vec![error],
        row: 0,
        ..picture(&c).unwrap()
    };
    (c, about, picture)
}

#[test]
fn folders_computer_and_user_stay_out() {
    let (c, about, picture) = telling();
    let why = picture.notes[0].clone();
    for picture in [Ok(&picture), Err(why.as_str())] {
        let page = make(&c, &about, picture, MARKS);
        for what in private() {
            assert!(!holds(&page, &what), "{what}");
        }
        // The names of the files are always there.
        for f in &c.files {
            let name = f.path.file_name().unwrap().to_str().unwrap();
            assert!(page.contains(name));
        }
        assert!(page.contains("Small.prj"));
    }
}

#[test]
fn folders_come_with_the_tick_and_nothing_else_changes() {
    let (c, mut about, picture) = telling();
    let without = make(&c, &about, Ok(&picture), MARKS);
    about.folders = true;
    let with = make(&c, &about, Ok(&picture), MARKS);
    let json = json(&with);
    let place = folder().to_str().unwrap().to_owned();
    assert_eq!(json["project"]["folder"], place);
    assert_eq!(json["results"][3]["folder"], place);
    let old: Vec<_> = without.lines().collect();
    let more = with.lines().filter(|l| !old.contains(l));
    let more: Vec<_> = more.map(|l| l.replace("\\\\", "\\")).collect();
    assert!(
        more.len() > 1 && more.iter().all(|l| l.contains(&place)),
        "{more:?}"
    );
    // What a text says of other folders stays away.
    assert!(!holds(&with, "secret client"));
}

/// The user and the computer, as a program can write them.
fn who() -> [String; 2] {
    let of = |names: [&str; 2]| names.iter().find_map(|n| std::env::var(n).ok());
    let kept = || std::fs::read_to_string("/proc/sys/kernel/hostname").ok();
    let computer = of(["COMPUTERNAME", "HOSTNAME"]).or_else(kept);
    let both = [of(["USERNAME", "USER"]), computer];
    both.map(|name| name.expect("the system says it").trim().to_owned())
}

#[test]
fn a_text_of_a_program_names_no_folder_user_or_computer_in_any_form() {
    let [user, computer] = who();
    let forms = [
        format!("{} did it", user.to_uppercase()),
        format!(
            "{}@{}: refused",
            user.to_lowercase(),
            computer.to_lowercase()
        ),
        format!(r"\\{computer}\jobs\M.p01.hdf is gone"),
        format!("open c:/Users/{user}/jobs/a b"),
        format!("see file:///C:/Users/{user}/jobs%20b"),
        format!("C%3A%5CUsers%5C{user}%5Cjobs"),
        r"C:\PROGRA~1\jobs\x is gone".into(),
        r"..\jobs\x is gone".into(),
        format!("'C:\\Users\\{user}\\jobs b\\M.prj'"),
        "Folder: %USERPROFILE%/jobs/run".into(),
        "x=%HOMEDRIVE%%HOMEPATH%/jobs/run".into(),
        "in $HOME/jobs/run".into(),
        "(${HOME}/jobs/run)".into(),
        "$env:TEMP/jobs/run".into(),
        "C%3A/jobs/run".into(),
        "C:%2Fjobs%2Frun".into(),
        "%2F%2Fserver%2Fjobs".into(),
        format!("{}_on_{}", user.to_uppercase(), computer.to_lowercase()),
        format!("run.{}-{user}.log", computer.to_uppercase()),
    ];
    for form in forms {
        let (_, mut c) = kinds().remove(5);
        let units = [form.clone(), form.clone()];
        for r in &mut c.rows {
            (r.reason, r.detail) = (Some(form.clone()), Some(form.clone()));
            if let Some(Numbers::Volume(pair)) = &mut r.numbers {
                [pair[0].unit, pair[1].unit] = units.clone();
            }
            if let Some(s) = &mut r.repeats {
                s.unit = form.clone();
            }
            r.lacks = vec![ras_gui_core::validate::Lack {
                file: 1,
                what: form.clone(),
                why: Why::Unknown,
            }];
        }
        c.excluded = vec![ras_gui_core::validate::Refused {
            reason: form.clone(),
            detail: Some(form.clone()),
        }];
        let about = About {
            status: vec![form.clone()],
            notes: vec![form.clone()],
            ..about()
        };
        let drawn = Picture {
            notes: vec![form.clone()],
            ..picture(&c).unwrap()
        };
        for picture in [Ok(&drawn), Err(form.as_str())] {
            let page = make(&c, &about, picture, MARKS);
            for what in [user.as_str(), &computer, "jobs", "Users", "PROGRA~1"] {
                assert!(!holds(&page, what), "{what} of {form}");
            }
        }
    }
}

/// An empty place would leave open whether something is missing.
#[test]
fn a_dash_stands_where_no_largest_difference_is_known() {
    let (_, mut c) = kinds().remove(5);
    let row = c
        .rows
        .iter()
        .position(|r| matches!(r.numbers, Some(Numbers::Differences(_))));
    let row = row.unwrap();
    c.rows[row].repeats = None;
    if let Some(Numbers::Differences(d)) = &mut c.rows[row].numbers {
        d.largest = None;
    }
    let (page, json) = of(&c, &about());
    agree(&page, &json);
    let line = &lines(&page)[row];
    assert_eq!(line.get("Largest difference"), "–");
    assert_eq!(line.get("HEC-RAS runs apart"), "–");
}

/// What a result names as the unit of its volumes is one of a few, or it isn't told.
#[test]
fn a_unit_that_no_program_writes_is_not_known() {
    let with = |units: [&str; 2], apart: &str| {
        let (_, mut c) = kinds().remove(5);
        let row = c.rows.iter_mut().find(|r| r.quantity == VolumeError);
        let row = row.unwrap();
        let Some(Numbers::Volume(pair)) = &mut row.numbers else {
            panic!("{row:?}");
        };
        for (volume, unit) in pair.iter_mut().zip(units) {
            (volume.error, volume.unit) = (Some(2.5), unit.into());
        }
        row.repeats.as_mut().unwrap().unit = apart.into();
        let (page, json) = of(&c, &about());
        let row = json["rows"].as_array().unwrap().iter();
        let row = row.clone().find(|r| r["quantity"] == "Volume error");
        let row = row.unwrap().clone();
        let of = |v: &Value| v["unit"].as_str().unwrap().to_owned();
        let units = [0, 1].map(|i| of(&row["volume_error"][i]["error"]));
        (
            plain(&page),
            units,
            of(&row["hec_ras_runs_apart"]["distance"]),
        )
    };
    let (page, units, apart) = with(["Acre Feet", "1000 m^3"], "acre-ft");
    assert!(page.contains("2.5 Acre Feet") && page.contains("2.5 × 1000 m³"));
    assert_eq!(
        (units, &*apart),
        (["Acre Feet", "1000 m³"].map(String::from), "acre-ft")
    );
    let (page, units, apart) = with(["jobs", ""], "jobs");
    assert!(page.contains("2.5, unit not known") && page.contains("2.5, unit not recorded"));
    let unknown = ["unit not known", "not recorded"].map(String::from);
    assert_eq!((units, &*apart), (unknown, "unit not known"));
    assert!(!page.contains("jobs"));
}

#[test]
fn permissions_that_are_not_known_are_counted_and_not_named() {
    let names = who().map(|n| {
        n.to_lowercase()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "_")
    });
    let mut f = origins::solver();
    let used = serde_json::json!({"unqualified_features_used": ["event.wind", names[0], names[1]]});
    origins::say(
        &mut f,
        "Results/Unsteady",
        "Fast Unsteady Provenance",
        &used.to_string(),
    );
    let mut r = origins::engine_record();
    r["report"]["provenance"]["granted"] = serde_json::json!([format!("plan.{}", names[0])]);
    let (page, json) = of(&origins::with_record(&f, r), &about());
    for name in &names {
        assert!(!holds(&page, name), "{name}");
    }
    let said = |part: &str| {
        let all = json["results"][0][part].as_array().unwrap();
        let one = all.iter().find(|f| f["name"] == "Permissions").unwrap();
        one["value"].as_str().unwrap().to_owned()
    };
    let file = "Wind, 2 permissions this version doesn't know";
    assert_eq!(said("from_the_file"), file);
    let record = "1 permission this version doesn't know";
    assert_eq!(said("from_the_run_record"), record);
    assert!(plain(&page).contains(file) && plain(&page).contains(record));
}

#[test]
fn what_ran_is_said_in_the_words_of_the_window() {
    let mut r = origins::engine_record();
    r["report"]["execution_backend"] = "cpu_delegated".into();
    let (page, json) = of(&origins::with_record(&origins::solver(), r), &about());
    let record = between(&page, "Said by the run record", "</table>");
    assert!(plain(record).contains("Deviceprocessor only"), "{record}");
    let all = json["results"][0]["from_the_run_record"]
        .as_array()
        .unwrap();
    let device = all.iter().find(|f| f["name"] == "Device").unwrap();
    assert_eq!(device["value"], "processor only");
}

#[test]
fn what_the_engineer_typed_stays_but_for_folders() {
    let typed = |text: &str| {
        let mut c = both(&mixed(), &mixed());
        c.rows[0].kind = cells(text);
        if let Some(Numbers::Differences(d)) = &mut c.rows[0].numbers {
            d.largest.as_mut().unwrap().place = Place::Name(vec![text.into()]);
        }
        let about = About {
            project: text.into(),
            title: text.into(),
            ..about()
        };
        let (page, json) = of(&c, &about);
        let all = [
            &json["project"]["title"],
            &json["plan"]["title"],
            &json["rows"][0]["area"],
            &json["rows"][0]["differences"]["largest"]["place"],
        ];
        let all = all.map(|t| t.as_str().unwrap().to_owned());
        assert!(plain(&page).contains(&all[0]));
        all
    };
    let [user, computer] = who();
    for text in [
        user.as_str(),
        &computer,
        "C: channel 1/2",
        r"Mill\Race",
        r"Mill\St. Clair",
        "Left / right bank, 1D/2D",
        "Design for https://example.com/a/b.prj?c=d",
        "www.example.com/x.html",
        "See (https://example.org) and https://example.org/a.hdf again",
        "[HTTPS://example.org/b/M.p01], \"http://example.org/%C3%A9/a(b)/c.prj?f=d/e.hdf\"",
        "left%2Fright, 50%/50%",
        "a </b> & <i>",
    ] {
        assert_eq!(typed(text), [text; 4]);
    }
    for path in [
        r"C:\jobs\x",
        "c:/jobs/x",
        r"c:jobs\x",
        r"\\server\jobs",
        "//server/jobs",
        "file:///c:/jobs",
        "smb://server/jobs",
        r"%USERPROFILE%\jobs",
        r"$env:TEMP\jobs",
        r"..\jobs\x",
        "~/jobs",
        "/home/me/jobs",
        r"\Users\me\jobs",
        r"old\jobs\M.prj",
        "jobs/M.p01",
        "C%3A%5Cjobs",
        "C:%2Fjobs%2Frun",
        "%2F%2Fserver%2Fjobs",
        "%5C%5Cserver%5Cjobs",
        "%2Fhome%2Fjobs",
        "%USERPROFILE%/jobs",
        "%HOMEDRIVE%%HOMEPATH%/jobs",
        "$HOME/jobs",
        "https://example.org;C:/jobs/x",
        "\"C:\\jobs\"",
        "(C:/jobs b/c d)",
    ] {
        for now in typed(&format!("From {path} again")) {
            assert!(
                now.starts_with("From ") && now.ends_with("[path omitted]"),
                "{now}"
            );
            assert!(!now.contains("jobs"), "{now}");
        }
    }
}

/// The page without its pictures, whose letters can be anything.
fn without_pictures(html: &str) -> String {
    let mut parts = html.split("data:image/png;base64,");
    let first = parts.next().unwrap().to_owned();
    parts.fold(first, |all, p| all + p.split_once('"').unwrap().1)
}

#[test]
fn page_is_complete_and_loads_nothing() {
    let (mut c, mut about, picture) = telling();
    about.title = "See https://example.com/a and //example.com".into();
    c.rows[0].reason = Some("www.example.com/x.html says so".into());
    for (_, c) in kinds().into_iter().chain([("", c)]) {
        let report = make(&c, &about, Ok(&picture), MARKS);
        let html = without_pictures(&report).to_lowercase();
        // The title stays as it was typed, and is no link.
        assert!(html.contains("see https://example.com/a and [path omitted]</bdi>"));
        let html = html.replace("https://example.com/a", "");
        assert_eq!(
            html.matches("<a ").count(),
            html.matches("<a href=\"#").count()
        );
        for word in [
            "http:",
            "https:",
            "//",
            "www.",
            "example.com",
            "url(",
            "@import",
            "<link",
            "<iframe",
            "<object",
            "javascript:",
            " onload",
            " onclick",
            "src=\"h",
        ] {
            assert!(!html.contains(word), "{word}");
        }
        assert_eq!(html.matches("src=").count(), 3);
        // The only style that the page lets in is its own.
        use base64::Engine as _;
        use sha2::Digest as _;
        let (style, _) = report
            .split_once("<style>")
            .unwrap()
            .1
            .split_once("</style>")
            .unwrap();
        let hash = base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(style));
        assert!(report.contains(&format!("content=\"default-src 'none'; img-src data:; style-src 'sha256-{hash}'; base-uri 'none'; form-action 'none'\"")));
        assert!(!html.contains("style=\""));
    }
}

#[test]
fn names_of_a_model_cannot_change_the_page() {
    const NAME: &str =
        "A < B & \"C\" 'D' </style></td><script>x</script> Ποταμός 河流 \u{200f}\u{202e}end";
    let mut c = both(&mixed(), &mixed());
    c.rows[0].kind = cells(NAME);
    c.rows[1].reason = Some(NAME.into());
    c.not_in_model.push(NAME.into());
    for r in &mut c.rows {
        if let Some(Numbers::Differences(d)) = &mut r.numbers {
            d.largest.as_mut().unwrap().place = Place::Name(vec![NAME.into()]);
        }
    }
    let about = About {
        project: NAME.into(),
        plan: NAME.into(),
        title: NAME.into(),
        ..about()
    };
    let (report, json) = of(&c, &about);
    let html = &report;
    assert_eq!(
        (
            html.matches("</style>").count(),
            html.matches("</script>").count()
        ),
        (1, 1)
    );
    assert!(html.contains("A &lt; B &amp; &quot;C&quot; &#39;D&#39; &lt;/style&gt;"));
    assert!(html.contains("Ποταμός 河流 &#x200f;&#x202e;end</bdi>"));
    assert!(!html.contains(['\u{200f}', '\u{202e}']));
    let title = between(html, "<title>", "</title>");
    assert!(title.contains("Ποταμός 河流 end") && !title.contains("&#x"));
    assert_eq!(json["project"]["title"], NAME);
    // Each row still has as many cells as its table has heads.
    assert_eq!(lines(html).len(), c.rows.len());
}

fn between<'a>(html: &'a str, from: &str, to: &str) -> &'a str {
    let (_, rest) = html.split_once(from).unwrap();
    rest.split_once(to).unwrap().0
}

/// Whoever opens the page finds first what was compared, then every row in short, and then the details.
#[test]
fn page_begins_with_what_is_asked_first() {
    let (_, mut c) = kinds().remove(5);
    c.not_in_model.push("Pipes".into());
    let html = of(&c, &about()).0;
    let heads = html.split("<h2>").skip(1);
    let heads: Vec<_> = heads
        .map(|h| plain(h.split_once("</h2>").unwrap().0))
        .collect();
    assert_eq!(
        heads,
        [
            "Overview",
            "Map",
            "The comparison in full",
            "Usual tolerances",
            "The two results in full",
            "HEC-RAS's own repeats",
            "Not compared",
            "Words used here"
        ]
    );
    for (i, side) in ["First", "Second"].into_iter().enumerate() {
        let shown = plain(between(&html, &format!("<dt>{side}</dt>"), "</dd>"));
        assert_eq!(shown, ras_gui_core::validate::words::brief(&c, i));
    }
    assert!(html.find("<dt>Second</dt>") < html.find("<h2>"));
}

/// Who reads that something isn't recorded must know of which of the two that is said.
#[test]
fn what_only_one_result_says_has_a_line_for_the_other() {
    let mut c = both(&mixed(), &mixed());
    let file = |c: &mut Comparison, i: usize, cores| c.files[i].origin.file.cores = cores;
    file(&mut c, 0, Fact::Known(4));
    file(&mut c, 1, Fact::Missing);
    let line = |c: &Comparison| {
        let html = of(c, &about()).0;
        let table = between(&html, "<h2>The two results in full</h2>", "</table>").to_owned();
        let row = table.split("<tr>").find(|r| r.contains(">Cores</th>"));
        (row.map(plain), plain(table.rsplit_once("<tr>").unwrap().1))
    };
    let (row, missing) = line(&c);
    assert_eq!(row.unwrap().trim(), "Cores4not recorded");
    assert!(missing.starts_with("Not recorded") && !missing.contains("Cores"));
    file(&mut c, 0, Fact::NotApplicable);
    assert_eq!(line(&c).0.unwrap().trim(), "Cores–not recorded");
    file(&mut c, 0, Fact::Missing);
    let (row, missing) = line(&c);
    assert!(row.is_none() && missing.contains("Cores"), "{missing}");
}

#[test]
fn what_the_page_says_beside_the_comparison_is_in_both() {
    let c = both(&mixed(), &mixed());
    let note = "Inputs compared by date only.";
    let about = About {
        notes: vec![note.into()],
        ..about()
    };
    let (page, json) = of(&c, &about);
    assert_eq!(json["notes"], serde_json::json!([note]));
    let part = between(&page, "<h2>The two results in full</h2>", "<h2>");
    assert!(plain(part).contains(note));
}

/// The rules that a solver followed stand in the same words in the window and in both places of the report.
#[test]
fn a_solver_is_told_with_the_version_that_it_follows() {
    let mut c = both(&mixed(), &mixed());
    c.files[1].origin.file.rules = Fact::Known("7.0");
    let (page, json) = of(&c, &about());
    let summary = json["results"][1]["summary"].as_str().unwrap();
    assert!(summary.contains(" · as 7.0.2 · "), "{summary}");
    let second = between(&page, "<dt>Second</dt>", "</dd>");
    assert!(plain(second).ends_with(" · as 7.0.2"), "{second}");
}

#[test]
fn out_of_date_is_said_at_the_top() {
    let c = both(&mixed(), &mixed());
    assert!(!of(&c, &about()).0.contains("Out of date"));
    let old = About {
        status: vec!["Out of date".into()],
        out_of_date: Some(true),
        ..about()
    };
    let (report, json) = of(&c, &old);
    let at = |text: &str| report.find(text).unwrap();
    assert!(at("▲ Out of date") < at("<h2>Overview</h2>"));
    assert_eq!(
        (&json["out_of_date"], &json["status"][0]),
        (&true.into(), &"Out of date".into())
    );
}

#[test]
fn only_words_that_occur_are_explained_and_none_is_a_verdict() {
    let terms = |c: &Comparison| {
        let html = of(c, &about()).0;
        let all = html
            .split_once("<dl class=\"terms\">")
            .unwrap()
            .1
            .to_owned();
        let all: Vec<_> = all
            .split("<dt>")
            .skip(1)
            .map(|t| t.split_once("</dt>").unwrap().0.to_owned())
            .collect();
        (html, all)
    };
    for (name, c) in kinds() {
        let (html, terms) = terms(&c);
        for word in [
            Identical,
            WithinTolerance,
            SameAsRepeats,
            Differs,
            NotCompared,
        ] {
            let used = c.rows.iter().any(|r| r.word == Some(word));
            assert_eq!(terms.contains(&word.to_string()), used, "{word} in {name}");
        }
        assert_eq!(
            terms.iter().any(|t| t == "HEC-RAS runs apart"),
            name == "repeats"
        );
        if name == "nothing compared" {
            assert_eq!(terms, ["Not compared"]);
        }
        let text = plain(&without_pictures(&html)).to_lowercase();
        for word in [
            "validated",
            "passed",
            "failed",
            "acceptable",
            "recommend",
            "good",
            "should",
        ] {
            assert!(!text.contains(word), "{word} in {name}");
        }
    }
}

#[test]
fn picture_says_what_was_drawn_or_why_there_is_none() {
    let (_, c) = kinds().remove(0);
    let mut picture = picture(&c).unwrap();
    let (report, json) = of(&c, &about());
    let Some(Numbers::Differences(d)) = &c.rows[picture.row].numbers else {
        panic!()
    };
    let l = d.largest.as_ref().unwrap();
    let text = json["picture"]["text"].as_str().unwrap();
    assert!(plain(&report).contains(text));
    for part in [
        format!("cell {}", l.place),
        format!("first {} ft, second {} ft", l.values[0], l.values[1]),
        c.rows[picture.row].quantity.to_string(),
    ] {
        assert!(text.contains(&part), "{text}: {part}");
    }
    // A row over time names the time that was drawn.
    picture.row = c
        .rows
        .iter()
        .position(|r| r.quantity == WaterSurface)
        .unwrap();
    picture.time = c.windows[0].map(|w| w.start);
    picture.marked = false;
    let report = make(&c, &about(), Ok(&picture), MARKS);
    assert!(
        report.contains("Water surface over time, cells of 2D area Area, at 2024-01-01 22:00:00."),
        "{}",
        { saved::json(&report)["picture"].clone() }
    );
    assert!(!report.contains("The ring marks"));
    let none = make(&c, &about(), Err("The map could not be drawn."), MARKS);
    assert!(none.contains("There is no picture of the map. The map could not be drawn."));
    assert!(!none.contains("<figure>"));
    agree(&none, &saved::json(&none));
}

#[test]
fn structure_of_the_numbers_stays_as_it_is() {
    let (_, mut c) = kinds().remove(5);
    for (i, f) in c.files.iter_mut().enumerate() {
        f.path = format!("result-{i}.hdf").into();
        f.sha256 = [i as u8; 32];
    }
    c.rows.retain(|r| match r.quantity {
        HighestWaterSurface | HighestVelocity => {
            r.kind == cells("North") || r.kind == faces("North")
        }
        Quantity::FloodedCells => r.kind == cells("North"),
        VolumeError => r.kind == Kind::WholeModel,
        HighestFlow => true,
        _ => false,
    });
    c.rows[1].numbers = None;
    c.rows[1].word = Some(NotCompared);
    c.rows[1].reason = Some("The second result has no Maximum Face Velocity.".into());
    let (report, json) = of(&c, &about());
    // Every run that a row names is one of the results.
    let results = json["results"].as_array().unwrap();
    for row in json["rows"].as_array().unwrap() {
        for run in ["low_run", "high_run"].map(|n| &row["hec_ras_runs_apart"][n]) {
            assert!(
                run.is_null() || results.iter().any(|r| &r["which"] == run),
                "{run}"
            );
        }
    }
    let fixed: Vec<_> = data(&report)
        .trim()
        .lines()
        .map(|l| match l.trim_start().starts_with("\"modified\"") {
            // The time zone is that of the computer.
            true => "      \"modified\": \"\",",
            false => l,
        })
        .collect();
    let now = fixed.join("\n") + "\n";
    let kept = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/report.json");
    println!("{now}");
    let kept = std::fs::read_to_string(kept).unwrap().replace('\r', "");
    for (i, (a, b)) in now.lines().zip(kept.lines()).enumerate() {
        assert_eq!(a, b, "line {}", i + 1);
    }
    assert_eq!(now.len(), kept.len());
}

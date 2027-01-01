//! A comparison as two files (2.11): what is in them, what isn't, and how they are written.
use super::*;
use ras_gui_core::validate::report::{About, Picture, Report, beside, make, save};
use serde_json::Value;
use std::path::Path;

#[path = "../data/saved.rs"]
mod saved;
use saved::{agree, lines, plain};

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

fn of(c: &Comparison, about: &About) -> (Report, Value) {
    let picture = picture(c);
    let picture = picture.as_ref().ok_or("No row of it has a map.");
    let report = make(c, about, picture, MARKS);
    let json = serde_json::from_str(&report.json).unwrap();
    (report, json)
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
        let count = agree(&report.html, &json);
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
    let line = lines(&report.html).remove(0);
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
            .html
            .find("HEC-RAS&#39;s own repeats</h2>")
            .or_else(|| report.html.find("HEC-RAS's own repeats</h2>"));
        assert_eq!(report.html.find(&hash).unwrap() > head.unwrap(), i > 1);
    }
    assert!(plain(&report.html).contains("lowest "));
}

#[test]
fn changed_tolerances_say_so_and_keep_the_usual_ones_beside_them() {
    let usual = both(&mixed(), &mixed());
    let (report, json) = of(&usual, &about());
    assert!(report.html.contains("<h2>Usual tolerances</h2>"));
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
    assert!(
        report.html.contains("<h2>Tolerances changed</h2>")
            && !report.html.contains("Usual tolerances")
    );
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
        assert!(!report.json.contains(word), "{word}");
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
    let end = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() && c != '_');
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
fn folders_computer_and_user_stay_out_of_both_files() {
    let (c, about, picture) = telling();
    let why = picture.notes[0].clone();
    for picture in [Ok(&picture), Err(why.as_str())] {
        let report = make(&c, &about, picture, MARKS);
        for text in [&report.html, &report.json] {
            for what in private() {
                assert!(!holds(text, &what), "{what}");
            }
            // The names of the files are always there.
            for f in &c.files {
                assert!(text.contains(f.path.file_name().unwrap().to_str().unwrap()));
            }
            assert!(text.contains("Small.prj"));
        }
    }
}

#[test]
fn folders_come_with_the_tick_and_nothing_else_changes() {
    let (c, mut about, picture) = telling();
    let without = make(&c, &about, Ok(&picture), MARKS);
    about.folders = true;
    let with = make(&c, &about, Ok(&picture), MARKS);
    let json: Value = serde_json::from_str(&with.json).unwrap();
    let place = folder().to_str().unwrap().to_owned();
    assert_eq!(json["project"]["folder"], place);
    assert_eq!(json["results"][3]["folder"], place);
    for (with, without) in [(&with.html, &without.html), (&with.json, &without.json)] {
        let old: Vec<_> = without.lines().collect();
        let more = with.lines().filter(|l| !old.contains(l));
        let more: Vec<_> = more.map(|l| l.replace("\\\\", "\\")).collect();
        assert!(
            !more.is_empty() && more.iter().all(|l| l.contains(&place)),
            "{more:?}"
        );
        // What a text says of other folders stays away.
        assert!(!holds(with, "secret client"));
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
        let html = without_pictures(&report.html).to_lowercase();
        for word in [
            "http:",
            "https:",
            "//",
            "www.",
            "example.com",
            "url(",
            "@import",
            "<script",
            "<link",
            "<iframe",
            "<object",
            "<a ",
            "javascript:",
            " onload",
            " onclick",
            "src=\"h",
        ] {
            assert!(!html.contains(word), "{word}");
            assert!(!report.json.contains(word) || word == "//", "{word}");
        }
        assert_eq!(html.matches("src=").count(), 3);
        // The only style that the page lets in is its own.
        use base64::Engine as _;
        use sha2::Digest as _;
        let (style, _) = report
            .html
            .split_once("<style>")
            .unwrap()
            .1
            .split_once("</style>")
            .unwrap();
        let hash = base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(style));
        assert!(report.html.contains(&format!("content=\"default-src 'none'; img-src data:; style-src 'sha256-{hash}'; base-uri 'none'; form-action 'none'\"")));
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
    let html = &report.html;
    assert_eq!(
        (
            html.matches("</style>").count(),
            html.matches("<script").count()
        ),
        (1, 0)
    );
    assert!(html.contains("A &lt; B &amp; &quot;C&quot; &#39;D&#39; &lt;/style&gt;"));
    assert!(html.contains("Ποταμός 河流 &#x200f;&#x202e;end</bdi>"));
    assert!(!html.contains(['\u{200f}', '\u{202e}']));
    let title = between_tags(html, "title");
    assert!(title.contains("Ποταμός 河流 end") && !title.contains("&#x"));
    assert_eq!(json["project"]["title"], NAME);
    // Each row still has as many cells as its table has heads.
    assert_eq!(lines(html).len(), c.rows.len());
}

fn between_tags<'a>(html: &'a str, tag: &str) -> &'a str {
    html.split_once(&format!("<{tag}>"))
        .unwrap()
        .1
        .split_once(&format!("</{tag}>"))
        .unwrap()
        .0
}

#[test]
fn out_of_date_is_said_at_the_top() {
    let c = both(&mixed(), &mixed());
    assert!(!of(&c, &about()).0.html.contains("Out of date"));
    let old = About {
        status: vec!["Out of date".into()],
        out_of_date: Some(true),
        ..about()
    };
    let (report, json) = of(&c, &old);
    let at = |text: &str| report.html.find(text).unwrap();
    assert!(at("▲ Out of date") < at("This report puts"));
    assert_eq!(
        (&json["out_of_date"], &json["status"][0]),
        (&true.into(), &"Out of date".into())
    );
}

#[test]
fn only_words_that_occur_are_explained_and_none_is_a_verdict() {
    let terms = |c: &Comparison| {
        let html = of(c, &about()).0.html;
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
    assert!(plain(&report.html).contains(text));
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
        report
            .html
            .contains("Water surface over time, cells of 2D area Area, at 2024-01-01 22:00:00."),
        "{}",
        {
            let json: Value = serde_json::from_str(&report.json).unwrap();
            json["picture"].clone()
        }
    );
    assert!(!report.html.contains("The ring marks"));
    let none = make(&c, &about(), Err("The map could not be drawn."), MARKS);
    assert!(
        none.html
            .contains("There is no picture of the map. The map could not be drawn.")
    );
    assert!(!none.html.contains("<figure>"));
    agree(&none.html, &serde_json::from_str(&none.json).unwrap());
}

#[test]
fn structure_of_the_numbers_stays_as_it_is() {
    let (_, mut c) = kinds().remove(5);
    for (i, f) in c.files.iter_mut().enumerate() {
        f.path = format!("result-{i}.hdf").into();
        f.sha256 = [i as u8; 32];
    }
    c.files.truncate(3);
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
    let report = of(&c, &about()).0;
    let fixed: Vec<_> = report
        .json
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

// Writing.

struct Spot(PathBuf);

impl Spot {
    fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = folder().join(format!("report-{}-{n}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    /// Everything in the folder with what is in it.
    fn all(&self) -> Vec<(String, String)> {
        let entries = std::fs::read_dir(&self.0).unwrap().map(|e| e.unwrap());
        let mut all: Vec<_> = entries
            .map(|e| {
                (
                    e.file_name().into_string().unwrap(),
                    std::fs::read_to_string(e.path()).unwrap_or_default(),
                )
            })
            .collect();
        all.sort();
        all
    }
}

impl Drop for Spot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn report(mark: &str) -> Report {
    Report {
        html: format!("page {mark}"),
        json: format!("{{\"format\": \"RAS Commander Desktop comparison\", \"n\": \"{mark}\"}}"),
    }
}

#[test]
fn both_files_are_written_and_replaced_together() {
    let dir = Spot::new();
    let html = dir.0.join("M p01 comparison 2027-01-01 0715.html");
    save(&report("one"), &html, false).unwrap();
    let all = dir.all();
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[0].1, "page one");
    assert_eq!(all[1].0, "M p01 comparison 2027-01-01 0715.json");
    // Nobody was asked.
    let why = save(&report("two"), &html, false).unwrap_err();
    assert_eq!(
        why,
        "M p01 comparison 2027-01-01 0715.html is there already. Choose another name."
    );
    assert_eq!(dir.all(), all);
    save(&report("two"), &html, true).unwrap();
    let new = dir.all();
    assert_eq!(new.len(), 2);
    assert!(new[0].1 == "page two" && new[1].1.contains("two"));
}

#[test]
fn numbers_of_somebody_else_are_never_replaced() {
    let dir = Spot::new();
    let html = dir.0.join("notes.html");
    let say = "notes.json is there already and would be replaced. Choose another name.";
    // Alone, even if it is a report's: only the page was asked about.
    for text in ["{\"mine\": 1}", "no JSON", &report("old").json] {
        std::fs::write(beside(&html), text).unwrap();
        for asked in [false, true] {
            assert_eq!(save(&report("new"), &html, asked).unwrap_err(), say);
            assert_eq!(dir.all(), [("notes.json".to_owned(), text.to_owned())]);
        }
    }
    // Beside a page that isn't its own.
    std::fs::write(&html, "my page").unwrap();
    std::fs::write(beside(&html), "{\"mine\": 1}").unwrap();
    let before = dir.all();
    assert_eq!(save(&report("new"), &html, true).unwrap_err(), say);
    assert_eq!(dir.all(), before);
    // A folder can have such a name.
    std::fs::remove_file(beside(&html)).unwrap();
    std::fs::create_dir(beside(&html)).unwrap();
    assert_eq!(save(&report("new"), &html, true).unwrap_err(), say);
}

#[test]
fn model_files_are_never_written() {
    let dir = Spot::new();
    for name in ["M.prj", "M.p01.hdf", "M.g01", "M"] {
        let file = dir.0.join(name);
        std::fs::write(&file, "model").unwrap();
        save(&report("new"), &file, true).unwrap_err();
    }
    assert!(dir.all().iter().all(|f| f.1 == "model"));
    assert_eq!(dir.all().len(), 4);
}

#[test]
fn without_a_folder_nothing_is_written_and_one_sentence_says_why() {
    let dir = Spot::new();
    let why = save(&report("new"), &dir.0.join("gone/report.html"), false).unwrap_err();
    assert!(
        why.starts_with("The report wasn't saved. ") && !why.contains("os error"),
        "{why}"
    );
    assert!(
        !why.contains("gone") && !why.contains(dir.0.to_str().unwrap()),
        "{why}"
    );
    assert!(dir.all().is_empty());
}

/// As a browser, Excel or a check for viruses hold a file.
#[cfg(windows)]
#[test]
fn a_file_held_by_another_program_keeps_both_as_they_were() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let dir = Spot::new();
    let html = dir.0.join("report.html");
    save(&report("old"), &html, false).unwrap();
    let before = dir.all();
    for (file, name) in [
        (html.clone(), "report.html"),
        (beside(&html), "report.json"),
    ] {
        // Nobody else may read it; may write it; may take it away.
        for share in [0, 1, 3] {
            let held = std::fs::File::options()
                .read(true)
                .share_mode(share)
                .open(&file)
                .unwrap();
            let why = save(&report("new"), &html, true).unwrap_err();
            drop(held);
            if (share, name) != (0, "report.json") {
                assert_eq!(
                    why,
                    format!(
                        "The report wasn't saved: another program has {name} open. Close it there, or choose another name."
                    )
                );
            }
            assert_eq!(dir.all(), before, "{name} {share}");
        }
    }
    // A page without its numbers doesn't get them if it stays itself.
    std::fs::remove_file(beside(&html)).unwrap();
    let before = dir.all();
    let held = std::fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&html)
        .unwrap();
    save(&report("new"), &html, true).unwrap_err();
    drop(held);
    assert_eq!(dir.all(), before);
}

#[cfg(windows)]
#[test]
fn a_page_that_may_not_be_written_stays() {
    let dir = Spot::new();
    let html = dir.0.join("report.html");
    save(&report("old"), &html, false).unwrap();
    let before = dir.all();
    let set = |on: bool| {
        let mut may = html.metadata().unwrap().permissions();
        may.set_readonly(on);
        std::fs::set_permissions(&html, may).unwrap();
    };
    set(true);
    let why = save(&report("new"), &html, true).unwrap_err();
    set(false);
    assert!(
        why.starts_with("The report wasn't saved. Access was denied."),
        "{why}"
    );
    assert_eq!(dir.all(), before);
}

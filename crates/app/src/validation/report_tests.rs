use super::*;
use crate::map_tests::{Asked, results};
use crate::validate_tests::hdf::{self, Values, texts};
use ras_gui_core::mapper::Mapper;
use rustgis_engine::render::rustgis_tiles::cache;
use serde_json::Value;

#[path = "../../../core/tests/data/models.rs"]
mod models;
#[path = "../../../core/tests/data/saved.rs"]
mod saved;
use models::*;

/// Presses the button, and answers the file dialog in the place of the person.
fn asked(h: &mut Window) -> std::sync::mpsc::Sender<Option<PathBuf>> {
    let (answer, chosen) = channel();
    h.state_mut().pick_answer = Some(chosen);
    press(h, "Save report…");
    assert!(matches!(h.state().pick, Some((Pick::Report, _))));
    answer
}

fn answered(h: &mut Window, answer: &std::sync::mpsc::Sender<Option<PathBuf>>, html: &Path) {
    let order = h.state().validation.saving.order.as_ref().unwrap();
    order.replaced.take(html);
    answer.send(Some(html.to_owned())).unwrap();
    wait(h, "report", |a| {
        a.pick.is_none() && a.validation.saving.progress().is_none()
    });
}

/// A report that was saved there, and its numbers for programs.
fn save(h: &mut Window, html: &Path) -> (String, Value) {
    let answer = asked(h);
    answered(h, &answer, html);
    h.get_by_label_contains("Saved ");
    read(html)
}

fn read(html: &Path) -> (String, Value) {
    let page = fs::read_to_string(html).unwrap();
    let json = saved::json(&page);
    (page, json)
}

/// What the person sees of a file in a browser is looked at with the other pictures of the tests.
fn keep(html: &Path, name: &str) {
    if let Some(dir) = std::env::var_os("RAS_GUI_TEST_PICTURES") {
        let to = PathBuf::from(dir).join(name).with_extension("html");
        fs::copy(html, to).unwrap();
    }
}

#[test]
fn report_is_one_file() {
    with_page("save report", |h, m| {
        compare_now(h);
        let html = m.prj.with_file_name("report.html");
        let names = || {
            let all = fs::read_dir(m.prj.parent().unwrap()).unwrap().flatten();
            let mut all: Vec<_> = all.map(|e| e.file_name()).collect();
            all.sort();
            all
        };
        let mut there = names();
        let before: Vec<_> = [&m.prj, &m.project, &m.solver]
            .map(|f| fs::read(f).unwrap())
            .into();
        let (page, json) = save(h, &html);
        assert!(page.contains("Comparison of two results") && page.contains("1.000"));
        assert_eq!(json["difference"], "second minus first");
        assert_eq!(json["plan"]["number"], "p01");
        assert_eq!(json["out_of_date"], false);
        // No cross section of it has a place on a map, and the report is saved all the same.
        assert!(
            page.contains("There is no picture of the map. "),
            "{}",
            json["picture"]
        );
        h.get_by_label("Saved report.html");
        h.get_by_label("Show in Explorer");
        picture(h, "validate-saved");
        press(h, "Open");
        // Nothing of the model was touched.
        let after: Vec<_> = [&m.prj, &m.project, &m.solver]
            .map(|f| fs::read(f).unwrap())
            .into();
        assert!(before == after);
        there.push("report.html".into());
        there.sort();
        assert_eq!(names(), there);
    });
}

#[test]
fn report_opens_in_the_browser() {
    with_page("open report", |h, m| {
        compare_now(h);
        let html = m.prj.with_file_name("my report.html");
        save(h, &html);
        h.get_by_label("Open").click();
        h.step();
        let commands = &h.output().platform_output.commands;
        let page = egui::OutputCommand::OpenUrl(egui::OpenUrl::new_tab(html.display()));
        assert!(commands.contains(&page), "{commands:?}");
    });
}

#[test]
fn report_dialog_begins_in_the_project_and_can_be_left() {
    with_page("leave dialog", |h, m| {
        compare_now(h);
        // Midnight can come between two looks at the clock.
        let now = || chrono::Local::now().format("%Y-%m-%d ").to_string();
        let before = now();
        let answer = asked(h);
        let (folder, name, _) = h.state().validation.saving.start().unwrap();
        assert_eq!(folder, m.prj.parent().unwrap());
        let time = [before, now()].iter().find_map(|day| {
            let time = name.strip_prefix(&format!("M p01 comparison {day}"))?;
            time.strip_suffix(".html").map(str::to_owned)
        });
        let time = time.unwrap_or_else(|| panic!("{name}"));
        assert!(
            time.len() == 4 && time.chars().all(|c| c.is_ascii_digit()),
            "{name}"
        );
        answer.send(None).unwrap();
        wait(h, "no choice", |a| a.pick.is_none());
        assert!(h.query_by_label_contains("Saved ").is_none());
        assert!(h.state().validation.saving.progress().is_none());
        assert!(
            !h.get_by_label("Save report…")
                .accesskit_node()
                .is_disabled()
        );
    });
}

#[test]
fn report_needs_a_finished_comparison() {
    with_page("no report", |h, m| {
        assert!(h.query_by_label("Save report…").is_none());
        compare_now(h);
        let off = |h: &Window| {
            h.get_by_label("Save report…")
                .accesskit_node()
                .is_disabled()
        };
        assert!(!off(h));
        let (_send, working) = channel();
        h.state_mut().validation.work = Some(Job::Working(working));
        h.run_steps(3);
        assert!(off(h));
        h.state_mut().validation.work = None;
        // The table of the comparison before is still shown.
        fs::write(&m.solver, "broken").unwrap();
        compare_now(h);
        assert!(h.state().validation.table.is_some() && off(h));
        result(&m.solver, 1., true);
        compare_now(h);
        assert!(!off(h));
    });
}

/// The window, the report and its numbers for programs are the same in the same rows.
fn same(h: &mut Window, m: &Made, name: &str) -> (String, Value) {
    let html = m.prj.with_file_name("report.html");
    let (page, json) = save(h, &html);
    keep(&html, &format!("report-{name}"));
    let numbers = saved::agree(&page, &json);
    let records = tsv(h);
    let head = records
        .iter()
        .position(|r| r.get(0) == Some("Where"))
        .unwrap();
    let column = |name: &str| records[head].iter().position(|h| h == name).unwrap();
    let rows = json["rows"].as_array().unwrap();
    assert_eq!(records.len() - head - 1, rows.len());
    let mut count = 0;
    for ((line, row), copied) in saved::lines(&page)
        .iter()
        .zip(rows)
        .zip(&records[head + 1..])
    {
        let text = |name: &str| copied[column(name)].trim_start_matches('\'').to_owned();
        assert_eq!(text("Quantity"), row["quantity"]);
        assert_eq!(text("Where"), row["place_kind"]);
        assert_eq!(text("Result"), row["word"].as_str().unwrap_or_default());
        assert_eq!(text("Reason"), row["reason"].as_str().unwrap_or_default());
        let (d, f, v) = (&row["differences"], &row["flooded"], &row["volume_error"]);
        let l = &d["largest"];
        for (name, value) in [
            ("Largest difference", &l["difference"]["value"]),
            (
                "First",
                if v.is_array() {
                    &v[0]["error"]["value"]
                } else {
                    &l["first"]["value"]
                },
            ),
            (
                "Second",
                if v.is_array() {
                    &v[1]["error"]["value"]
                } else {
                    &l["second"]["value"]
                },
            ),
            ("First %", &v[0]["percent"]["value"]),
            ("Second %", &v[1]["percent"]["value"]),
            ("Tolerance here", &l["tolerance_here"]["value"]),
            (
                "Inside",
                if f.is_object() {
                    &f["inside"]
                } else {
                    &d["inside"]
                },
            ),
            (
                "Outside",
                if f.is_object() {
                    &f["outside"]
                } else {
                    &d["outside"]
                },
            ),
            ("Values", &d["values"]),
            ("Places", &d["places"]),
            ("Equal", &d["equal"]),
            ("Mean", &d["mean"]["value"]),
            ("99%", &d["size_99_percent"]["value"]),
            ("Reversed", &d["reversed"]),
            ("Wet in both", &f["in_both"]["cells"]),
            ("Area both", &f["in_both"]["area"]["value"]),
            ("First only", &f["first_only"]["cells"]),
            ("Area first only", &f["first_only"]["area"]["value"]),
            ("Second only", &f["second_only"]["cells"]),
            ("Area second only", &f["second_only"]["area"]["value"]),
            ("Neither", &f["in_neither"]),
            (
                "HEC-RAS runs apart",
                &row["hec_ras_runs_apart"]["distance"]["value"],
            ),
        ] {
            let shown = text(name);
            match value.as_f64() {
                None => assert_eq!(shown, "", "{name} of {}", row["quantity"]),
                Some(exact) => {
                    let n: f64 = shown.parse().unwrap();
                    assert!(
                        (n - exact).abs() <= exact.abs() * 1e-15,
                        "{name}: {shown} {exact}"
                    );
                    count += 1;
                }
            }
        }
        // What stands in the window is what stands in the report, letter by letter.
        if l.is_object() {
            let unit = l["difference"]["unit"].as_str().unwrap();
            let shown = format!("{} {unit}", line.get("Largest difference"));
            assert!(
                h.query_all_by_label(&shown).next().is_some(),
                "{shown} isn't on the page"
            );
            let counts = format!("{} / {}", line.get("Inside"), line.get("Outside"));
            assert!(h.query_all_by_label(&counts).next().is_some(), "{counts}");
        } else if v.is_array() {
            let shown = format!(
                "First {} · Second {}",
                line.get("First"),
                line.get("Second")
            );
            assert!(h.query_all_by_label(&shown).next().is_some(), "{shown}");
        }
    }
    println!(
        "{name}: {} rows, {numbers} numbers in the report, {count} on the page",
        rows.len()
    );
    (page, json)
}

fn put(path: &Path, file: &hdf::File) {
    fs::write(path, file.bytes()).unwrap();
}

/// A result of everything there is, with a change in most of it.
fn changed() -> hdf::File {
    let mut f = mixed();
    f.set(&high(&area("North", HIGHEST_LEVEL)), [0, 0], 10.046875);
    f.set(&high(&area("South", HIGHEST_LEVEL)), [0, 2], 23.123456);
    f.set(&high(&area("North", HIGHEST_SPEED)), [0, 2], 2.0);
    f.set(&time("Cross Sections/Flow"), [1, 1], 2777.77);
    f.set(&time("Reference Lines/Flow"), [1, 0], 400.0);
    f
}

#[test]
fn report_of_a_2d_model() {
    with_page("report 2D", |h, m| {
        put(&m.project, &pure([1., 2., 3.]));
        put(&m.solver, &pure([1.5, -2., 2.9]));
        compare_now(h);
        let (_, json) = same(h, m, "2D");
        assert!(
            json["rows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["flooded"].is_object())
        );
    });
}

#[test]
fn report_of_a_1d_model() {
    with_page("report 1D", |h, m| {
        let end = "02Jan2024 01:00:00";
        let mut flows = [[1000.0, 5.0], [9000.0, 5.0], [3000.0, 5.0], [4000.0, 5.0]];
        put(&m.project, &river(&TIMES, end, &flows));
        flows[1][0] = 8999.5;
        put(&m.solver, &river(&TIMES, end, &flows));
        compare_now(h);
        same(h, m, "1D");
    });
}

#[test]
fn report_of_a_mixed_model_with_several_areas() {
    with_page("report mixed", |h, m| {
        put(&m.project, &mixed());
        put(&m.solver, &changed());
        compare_now(h);
        let (page, _) = same(h, m, "mixed");
        assert!(page.contains("2D area North") && page.contains("2D area South"));
    });
}

#[test]
fn report_of_a_metric_model() {
    with_page("report metric", |h, m| {
        for (path, mut f) in [(&m.project, mixed()), (&m.solver, changed())] {
            f.say("", "Units System", &[], Values::Text(texts(&["SI Units"])));
            put(path, &f);
        }
        compare_now(h);
        let (page, json) = same(h, m, "metric");
        assert_eq!(json["length_unit"], "m");
        assert!(
            page.contains("Largest difference (m³/s)")
                && ![" ft", "(ft"].iter().any(|u| page.contains(u))
        );
    });
}

#[test]
fn report_without_any_numbers() {
    with_page("report nothing", |h, m| {
        put(&m.project, &mixed());
        put(&m.solver, &changed());
        compare_now(h);
        for r in &mut table(h).rows {
            (r.numbers, r.word) = (None, r.word.map(|_| v::Word::NotCompared));
            r.reason = Some(format!("The second result has no {}.", r.quantity));
        }
        h.state_mut().validation.diff = Default::default();
        h.run_steps(4);
        let (page, json) = same(h, m, "nothing");
        assert!(page.contains("There is no picture of the map. No row with a map was compared."));
        assert!(json["picture"]["row"].is_null());
    });
}

#[test]
fn report_with_repeats_keeps_the_first_result_first() {
    with_page("report repeats", |h, m| {
        put(&m.project, &mixed());
        put(&m.solver, &changed());
        let mut again = changed();
        again.say("", "Run Number", &[], Values::I32(vec![2]));
        put(&m.native, &again);
        h.get_by_label_contains("Repeat · ").click();
        h.run_steps(3);
        compare_now(h);
        let (page, json) = same(h, m, "repeats");
        let c = h.state().validation.table.clone().unwrap();
        assert_eq!(c.files.len(), 3);
        for (i, name) in ["First", "Second", "Repeat 1"].into_iter().enumerate() {
            assert_eq!(json["results"][i]["which"], name);
            assert_eq!(json["results"][i]["sha256"], hex(&c.files[i].sha256));
        }
        assert!(page.contains("Same as HEC-RAS repeats itself"));
        h.get_all_by_label("Same as HEC-RAS repeats itself")
            .next()
            .unwrap();
    });
}

#[test]
fn report_of_two_solvers_without_hec_ras() {
    with_page("report solvers", |h, m| {
        for (path, mut f) in [(&m.project, mixed()), (&m.solver, changed())] {
            let producer = texts(&["ras-commander-fast-unsteady 0.7.1"]);
            f.say(
                "Results/Unsteady",
                "Fast Unsteady Producer",
                &[],
                Values::Text(producer),
            );
            f.say(
                "Results/Unsteady",
                "Fast Unsteady Solver",
                &[],
                Values::Text(texts(&["faer"])),
            );
            put(path, &f);
        }
        compare_now(h);
        let (page, _) = same(h, m, "solvers");
        assert!(
            !page.contains("HEC-RAS&#39;s own repeats") && !page.contains("HEC-RAS's own repeats")
        );
    });
}

/// How many pixels of the map in a report have each of these colours.
fn colors(page: &str, wanted: &[[u8; 3]]) -> Vec<usize> {
    let map = page.split_once("<figure>").unwrap().1;
    let map = map.split_once("base64,").unwrap().1;
    let png = saved::bytes(map.split_once('"').unwrap().0);
    let image = tiny_skia::Pixmap::decode_png(&png).unwrap();
    let near = |p: &tiny_skia::PremultipliedColorU8, c: &[u8; 3]| {
        let p = [p.red(), p.green(), p.blue()];
        p.iter().zip(c).all(|(a, b)| a.abs_diff(*b) < 6)
    };
    let count = |c| image.pixels().iter().filter(|p| near(p, c)).count();
    wanted.iter().map(count).collect()
}

const RING: [u8; 3] = [200, 0, 140];

#[test]
fn report_shows_the_row_that_is_chosen_with_its_largest_difference() {
    with_page("report map", |h, m| {
        map_tests::squares(&m.project, false, false);
        map_tests::squares(&m.solver, false, true);
        compare_now(h);
        let html = m.prj.with_file_name("report.html");
        // Nothing is chosen: the highest water surface of the first area.
        let (page, json) = same(h, m, "map");
        let text = json["picture"]["text"].as_str().unwrap();
        assert_eq!(
            text,
            "Highest water surface, cells of 2D area A. Second minus first. The ring marks the largest \
             difference, 2.000 ft at cell 0 (2024-01-01 01:00:00): first 11 ft, second 13 ft."
        );
        // The legend says the tolerance once.
        assert!(page.contains(text) && page.contains("</svg>±0.01 ft</li>"));
        let (_, legend) = page.split_once("<ul class=\"key\">").unwrap();
        assert!(!legend.split_once("</ul>").unwrap().0.contains("Tolerance"));
        let shades = [[184, 72, 0], [0, 68, 135], [183, 189, 194], RING];
        let seen = colors(&page, &shades);
        assert!(seen.iter().all(|n| *n > 200), "{seen:?}");
        // Another row, and one over time: the picture has the time that the sentence names.
        for (name, time) in [
            ("Highest velocity", None),
            ("Water surface over time", Some("2024-01-01 01:00:00")),
        ] {
            press(h, name);
            h.run_steps(4);
            let answer = asked(h);
            answered(h, &answer, &html);
            let (page, json) = read(&html);
            let row = &json["rows"][json["picture"]["row"].as_u64().unwrap() as usize];
            assert_eq!(row["quantity"], name);
            assert_eq!(json["picture"]["time"].as_str(), time);
            let l = &row["differences"]["largest"];
            let text = json["picture"]["text"].as_str().unwrap();
            for part in [
                name,
                l["place"].as_str().unwrap(),
                &format!("first {} ", l["first"]["value"].as_f64().unwrap()),
            ] {
                assert!(text.contains(part), "{text}: {part}");
            }
            assert!(
                time.is_none_or(|t| text.contains(&format!("at {t}"))) && page.contains("<figure>")
            );
            assert!(colors(&page, &[RING])[0] > 200);
            press(h, "Close details");
        }
    });
}

#[test]
fn street_map_is_in_a_report_only_while_it_is_on() {
    let asked = Asked::new();
    with_page("report streets", |h, m| {
        map_tests::squares(&m.project, false, false);
        map_tests::squares(&m.solver, false, true);
        compare_now(h);
        let map = &mut h.state_mut().map;
        let layers = Some(results([1.0, 2.0, 3.0]));
        let made = map::make(
            &m.project,
            layers,
            Mapper::default(),
            wish("EPSG:2965", "ft"),
        );
        map.show(m.project.clone(), made.unwrap()).unwrap();
        let html = m.prj.with_file_name("report.html");
        let (page, tiles) = asked.during(|| save(h, &html).0);
        assert_eq!((tiles, page.contains("OpenStreetMap")), (0, false));
        h.state_mut().map.set_streets(true).unwrap();
        // None come.
        let (page, tiles) = asked.during(|| save(h, &html).0);
        assert!(tiles > 0 && !page.contains("© OpenStreetMap"));
        assert!(page.contains("The street map could not be loaded."));
        let green = [20, 200, 60];
        let mut tile = tiny_skia::Pixmap::new(256, 256).unwrap();
        tile.fill(tiny_skia::Color::from_rgba8(
            green[0], green[1], green[2], 255,
        ));
        let tile = tile.encode_png().unwrap();
        let (asks, asked_for) = channel();
        cache::set_fetcher(move |url, done| {
            let _ = asks.send(url);
            done(Ok(tile.clone()));
        });
        cache::clear();
        let (page, json) = save(h, &html);
        assert!(
            page.contains("Background: © OpenStreetMap contributors"),
            "{}",
            json["picture"]
        );
        let seen = colors(&page, &[green, RING, [184, 72, 0]]);
        assert!(seen.iter().all(|n| *n > 200), "{seen:?}");
        // Results that say where they lie are drawn there, as on the map.
        let here: Vec<_> = asked_for.try_iter().collect();
        for (path, second) in [(&m.project, false), (&m.solver, true)] {
            let mut f = map_tests::squares::squares(false, second);
            let west = Values::Text(texts(&["EPSG:2966"]));
            f.say("", "Projection", &[], west);
            put(path, &f);
        }
        compare_now(h);
        cache::clear();
        asked_for.try_iter().count();
        save(h, &html);
        let there: Vec<_> = asked_for.try_iter().collect();
        assert!(!there.is_empty() && there.iter().all(|t| !here.contains(t)));
    });
}

#[test]
fn window_goes_on_and_can_stop_a_report_while_its_map_is_drawn() {
    let _asked = Asked::new();
    with_page("slow report", |h, m| {
        map_tests::squares(&m.project, false, false);
        map_tests::squares(&m.solver, false, true);
        compare_now(h);
        let layers = Some(results([1.0, 2.0, 3.0]));
        let (mapper, place) = (Mapper::default(), wish("EPSG:2965", "ft"));
        let made = map::make(&m.project, layers, mapper, place).unwrap();
        let map = &mut h.state_mut().map;
        map.show(m.project.clone(), made).unwrap();
        map.set_streets(true).unwrap();
        // The tiles don't come before they are let go.
        let (ask, asks) = channel();
        cache::set_fetcher(move |_, done| {
            let _ = ask.send(done);
        });
        cache::clear();
        let folder = m.prj.with_file_name("reports");
        fs::create_dir(&folder).unwrap();
        let answer = asked(h);
        let chosen = folder.join("report.html");
        answer.send(Some(chosen)).unwrap();
        let first = std::cell::RefCell::new(Vec::new());
        wait(h, "tiles of the report", |a| {
            first.borrow_mut().extend(asks.try_iter());
            a.pick.is_none() && !first.borrow().is_empty()
        });
        let button = h.get_by_label("Save report…").accesskit_node();
        assert!(button.is_disabled());
        assert!(h.state().validation.saving.progress().is_some());
        press(h, "Stop saving");
        let end = |done: cache::Done| done(Err("no tiles in tests".into()));
        first.into_inner().into_iter().for_each(end);
        wait(h, "the end of saving", |a| {
            asks.try_iter().for_each(end);
            a.validation.saving.progress().is_none()
        });
        assert!(h.query_by_label_contains("Saved ").is_none());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    });
}

#[test]
fn report_is_whole_or_gone_when_the_program_ends() {
    with_page("end in a report", |h, m| {
        compare_now(h);
        let folder = m.prj.with_file_name("reports");
        fs::create_dir(&folder).unwrap();
        let answer = asked(h);
        answer.send(None).unwrap();
        let ctx = h.ctx.clone();
        let app = h.state_mut();
        let html = folder.join("report.html");
        app.validation.save(Some(html), &ctx);
        drop(std::mem::replace(app, App::new(Settings::default())));
        let files = || {
            let all = fs::read_dir(&folder).unwrap().flatten();
            all.map(|e| e.file_name()).collect::<Vec<_>>()
        };
        let now = files();
        assert!(now.is_empty() || now == ["report.html"], "{now:?}");
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(files(), now);
    });
}

#[test]
fn report_says_what_is_out_of_date_and_is_saved_all_the_same() {
    with_page("old report", |h, m| {
        compare_now(h);
        let html = m.prj.with_file_name("report.html");
        // The page hasn't noticed yet.
        date(&m.prj.with_extension("p01"), 100);
        assert!(!h.state().validation.old);
        let (page, json) = save(h, &html);
        assert!(page.contains("▲ Out of date</strong>"));
        assert_eq!(
            (&json["out_of_date"], &json["status"][0]),
            (&true.into(), &"Out of date".into())
        );
        h.get_by_label("Out of date");
        h.state_mut().validation.edited_since_read = true;
        let (page, json) = save(h, &html);
        assert!(page.contains(&format!("▲ Out of date · {EDITED}</strong>")));
        assert_eq!(json["status"][1], EDITED);
        // A result with other numbers. The report has those of the comparison.
        compare_now(h);
        result(&m.solver, 3., true);
        let (page, json) = {
            let a = asked(h);
            answered(h, &a, &html);
            read(&html)
        };
        assert!(
            page.contains("▲ Out of date") && page.contains("1.000") && !page.contains("3.000")
        );
        let d = &json["rows"][0]["differences"]["largest"]["difference"]["value"];
        assert_eq!(d.as_f64(), Some(1.));
    });
}

#[cfg(windows)]
#[test]
fn report_says_that_a_result_could_not_be_checked() {
    use std::os::windows::fs::OpenOptionsExt as _;
    with_page("unchecked report", |h, m| {
        compare_now(h);
        let html = m.prj.with_file_name("report.html");
        // The page can still be reading it for its map.
        let mut alone = fs::File::options();
        alone.read(true).share_mode(0);
        let lock = crate::tests::soon(|| alone.open(&m.solver));
        let (page, json) = save(h, &html);
        drop(lock);
        assert!(page.contains("▲ Could not check the results.</strong>"));
        assert!(json["out_of_date"].is_null());
        saved::agree(&page, &json);
    });
}

#[test]
fn report_holds_the_comparison_of_the_click() {
    with_page("report of the click", |h, m| {
        compare_now(h);
        let html = m.prj.with_file_name("report.html");
        let answer = asked(h);
        // While the dialog is open another comparison takes its place, and then another plan.
        let r = &mut table(h).rows[0];
        (r.numbers, r.reason) = (None, Some("Changed meanwhile.".into()));
        h.run_steps(3);
        press(h, "p02  Large storm");
        h.run_steps(3);
        assert!(h.state().validation.table.is_none());
        // What the check finds is about the comparison of the click.
        date(&m.prj.with_extension("p01"), 100);
        answered(h, &answer, &html);
        h.get_by_label("Saved report.html");
        let (page, json) = read(&html);
        assert_eq!(
            (&json["plan"]["number"], &json["plan"]["title"]),
            (&"p01".into(), &"Small storm".into())
        );
        assert!(page.contains("1.000") && !page.contains("Changed meanwhile."));
        assert!(saved::agree(&page, &json) > 0);
        assert!(page.contains("▲ Out of date</strong>"));
        assert!(h.state().validation.table.is_none() && !h.state().validation.old);
        h.state_mut().validation.saving.result = None;
    });
}

/// What the check finds is about the comparison of the click, also if the page has compared again.
#[test]
fn newer_comparison_is_not_out_of_date_because_of_an_older_report() {
    with_page("newer comparison", |h, m| {
        compare_now(h);
        let html = m.prj.with_file_name("report.html");
        let answer = asked(h);
        result(&m.solver, 2., true);
        compare_now(h);
        assert!(!h.state().validation.old);
        answered(h, &answer, &html);
        assert!(read(&html).0.contains("▲ Out of date</strong>"));
        let page = &h.state().validation;
        assert!(page.table.is_some() && !page.old && !page.different);
    });
}

#[test]
fn report_that_is_stopped_leaves_nothing() {
    with_page("stopped report", |h, m| {
        compare_now(h);
        let folder = m.prj.with_file_name("reports");
        fs::create_dir(&folder).unwrap();
        let answer = asked(h);
        let order = h.state_mut().validation.saving.order.take().unwrap();
        answer.send(None).unwrap();
        let (stop, percent) = (AtomicBool::new(true), AtomicUsize::new(0));
        let target = ras_gui_core::validate::report::Target::new(folder.join("report.html"), None);
        let saved = order.save(target, &stop, &percent);
        assert!(matches!(saved, Ok(None)));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
    });
}

#[test]
fn folders_are_in_a_report_only_with_the_tick() {
    with_page("private report", |h, m| {
        // The plan's own line names a folder, and so does a result that can't be read.
        let folder = m.prj.parent().unwrap().to_str().unwrap().to_owned();
        h.state_mut().validation.title = format!(r"From {folder}\old\M.p09");
        compare_now(h);
        let c = table(h);
        c.rows[1].reason = Some(format!("{}: access is denied.", m.solver.display()));
        c.rows[1].detail = Some(format!("{folder} is on the computer"));
        let html = m.prj.with_file_name("report.html");
        save(h, &html);
        let text = || fs::read_to_string(&html).unwrap().replace(r"\\", r"\");
        let page = text();
        assert!(!page.contains(&folder) && page.contains("M.p01.hdf") && page.contains("M.prj"));
        assert!(page.contains("Second result: access is denied."));
        press(h, "Include folder names");
        let a = asked(h);
        answered(h, &a, &html);
        let page = text();
        let solver = m.solver.parent().unwrap().to_str().unwrap();
        assert!(page.contains(&folder) && page.contains(solver) && !page.contains("M.p09"));
    });
}

#[test]
fn report_that_cannot_be_written_says_why_in_one_line() {
    with_page("report refused", |h, m| {
        compare_now(h);
        let html = m.prj.with_file_name("notes.html");
        // Somebody else's page came after the dialog had looked.
        let answer = asked(h);
        fs::write(&html, "mine").unwrap();
        answer.send(Some(html.clone())).unwrap();
        wait(h, "report", |a| {
            a.pick.is_none() && a.validation.saving.progress().is_none()
        });
        h.get_by_label("notes.html is there already. Choose another name.");
        picture(h, "validate-not-saved");
        assert_eq!(fs::read_to_string(&html).unwrap(), "mine");
        // A name without the ending gets it. It can't take the place of a result.
        let answer = asked(h);
        answered(h, &answer, &m.project);
        h.get_by_label("Saved M.p01.hdf.html");
        assert!(m.project.with_file_name("M.p01.hdf.html").exists());
        // The dialog didn't ask about that one.
        let answer = asked(h);
        answered(h, &answer, &m.project);
        h.get_by_label("M.p01.hdf.html is there already. Choose another name.");
    });
}

/// Gives a result other contents that no look at its size and date can tell.
fn changed_behind_the_date(of: &Path, like: &Path) {
    let before = fs::metadata(of).unwrap();
    fs::write(of, fs::read(like).unwrap()).unwrap();
    let file = fs::File::options().write(true).open(of).unwrap();
    file.set_modified(before.modified().unwrap()).unwrap();
    let after = file.metadata().unwrap();
    assert_eq!(
        (after.len(), after.modified().unwrap()),
        (before.len(), before.modified().unwrap())
    );
}

const CHANGED: &str = "There is no picture of the map. A result has changed since it was compared.";

#[test]
fn map_of_a_result_that_changed_is_never_beside_the_old_numbers() {
    with_page("changed map", |h, m| {
        map_tests::squares(&m.project, false, false);
        map_tests::squares(&m.solver, false, true);
        compare_now(h);
        changed_behind_the_date(&m.solver, &m.project);
        let html = m.prj.with_file_name("report.html");
        let (page, json) = save(h, &html);
        assert!(!page.contains("<figure>") && page.contains(CHANGED));
        assert!(page.contains("▲ Out of date</strong>") && page.contains("2.000"));
        assert_eq!(json["out_of_date"], true);
        // The page in the window knows it now too.
        h.get_by_label("Out of date");
    });
}

/// Puts a copy of a result in its place. It has the same contents and date, and is another file.
fn exchanged_for_a_copy(of: &Path, _: &Path) {
    let copy = of.with_extension("copy");
    fs::copy(of, &copy).unwrap();
    let file = fs::File::options().write(true).open(&copy).unwrap();
    let date = fs::metadata(of).unwrap().modified().unwrap();
    file.set_modified(date).unwrap();
    drop(file);
    fs::rename(copy, of).unwrap();
}

#[test]
fn map_of_a_result_that_changes_while_it_is_drawn_is_left_out() {
    map_while(changed_behind_the_date, true);
}

#[test]
fn map_of_a_result_that_is_exchanged_while_it_is_drawn_is_left_out() {
    map_while(exchanged_for_a_copy, false);
}

fn map_while(change: fn(&Path, &Path), old: bool) {
    let _asked = Asked::new();
    with_page("changing map", |h, m| {
        map_tests::squares(&m.project, false, false);
        map_tests::squares(&m.solver, false, true);
        compare_now(h);
        let layers = Some(results([1.0, 2.0, 3.0]));
        let (mapper, place) = (Mapper::default(), wish("EPSG:2965", "ft"));
        let made = map::make(&m.project, layers, mapper, place).unwrap();
        let map = &mut h.state_mut().map;
        map.show(m.project.clone(), made).unwrap();
        map.set_streets(true).unwrap();
        // The drawing waits for its tiles, and a tile for the change.
        let (ask, asks) = channel();
        cache::set_fetcher(move |_, done| {
            let _ = ask.send(done);
        });
        cache::clear();
        let html = m.prj.with_file_name("report.html");
        let answer = asked(h);
        let (solver, project) = (m.solver.clone(), m.project.clone());
        let tiles = std::thread::spawn(move || {
            let mut changed = false;
            for done in asks {
                if !std::mem::replace(&mut changed, true) {
                    change(&solver, &project);
                }
                done(Err("no tiles in tests".into()));
            }
            changed
        });
        answered(h, &answer, &html);
        cache::set_fetcher(|_, done| done(Err("no tiles in tests".into())));
        h.state_mut().map.set_streets(false).unwrap();
        assert!(tiles.join().unwrap());
        let (page, json) = read(&html);
        assert!(!page.contains("<figure>") && page.contains(CHANGED));
        assert_eq!(json["out_of_date"], old);
    });
}

#[test]
fn map_of_a_report_is_the_first_row_that_has_one_without_a_highest_water_surface() {
    with_page("other map", |h, m| {
        map_tests::squares(&m.project, false, false);
        map_tests::squares(&m.solver, false, true);
        compare_now(h);
        for r in &mut table(h).rows {
            if r.quantity == v::Quantity::HighestWaterSurface {
                (r.numbers, r.word) = (None, Some(v::Word::NotCompared));
                r.reason = Some("The second result has no Maximum Water Surface.".into());
            }
        }
        // Nothing is chosen, or a row that has no map.
        let c = h.state().validation.table.clone().unwrap();
        assert!(c.rows[0].numbers.is_none());
        let first = |r: &v::Row| r.quantity == v::Quantity::WaterSurface;
        for chosen in [None, Some(0)] {
            let go = AtomicBool::new(false);
            let map = difference::drawn(&c, chosen, None, &go, &|_| {});
            let row = map.unwrap().map(|p| p.row);
            assert!(row.is_some() && row == c.rows.iter().position(first));
        }
    });
}

#[test]
fn what_became_of_a_report_moves_nothing_on_the_page() {
    with_page("steady page", |h, m| {
        compare_now(h);
        let places = |h: &Window| {
            ["Copy", "What", "Highest water surface"]
                .map(|l| h.get_all_by_label(l).next().unwrap().rect())
        };
        let before = places(h);
        let html = m.prj.with_file_name("report.html");
        save(h, &html);
        assert_eq!(places(h), before);
        // One that can't be saved, which takes a longer sentence.
        let answer = asked(h);
        answered(
            h,
            &answer,
            &m.prj.with_file_name("gone").join("report.html"),
        );
        h.get_by_label_contains("The report wasn't saved. ");
        assert_eq!(places(h), before);
    });
}

#[test]
fn buttons_stay_in_their_places_when_a_result_has_changed() {
    with_page("steady buttons", |h, m| {
        compare_now(h);
        let places = |h: &Window| {
            ["Copy", "Save report…", "Check files", "Tolerances"].map(|l| h.get_by_label(l).rect())
        };
        let before = places(h);
        assert!(h.query_by_label("Map").is_none());
        result(&m.solver, 3., true);
        press(h, "Check files");
        wait(h, "the change", |a| a.validation.different);
        h.run_steps(2);
        h.get_by_label("Map");
        assert_eq!(places(h), before);
    });
}

#[test]
fn report_is_not_asked_for_while_another_file_is_chosen() {
    with_page("two dialogs", |h, _| {
        compare_now(h);
        let (_open, chosen) = channel();
        h.state_mut().projection = Some(Job::Working(chosen));
        press(h, "Save report…");
        let app = h.state();
        assert!(app.pick.is_none() && app.validation.saving.order.is_none());
        h.state_mut().projection = None;
    });
}

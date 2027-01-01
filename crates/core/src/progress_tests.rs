//! What is said of a run at each stage, with a clock that the tests set.

use super::*;
use serde_json::json;

fn at(began: Instant, seconds: f64) -> Instant {
    began + Duration::from_secs_f64(seconds)
}

/// A line as the engine of today says it.
fn plain(hours: f64, total: f64) -> Progress {
    line(json!({"sim_hours": hours, "total_hours": total, "step_seconds": 10, "done": false}))
}

fn line(mut said: Value) -> Progress {
    said["schema"] = SCHEMA.into();
    Progress::parse(&said.to_string()).unwrap()
}

/// A run that begins on 02JAN1900 at midnight and reports.
fn course() -> (Course, Instant) {
    let began = Instant::now();
    let mut course = Course::new(began, Some(true));
    course.starts = moment("01Jan1900 24:00:00");
    (course, began)
}

/// Hears this share of 24 hours, a line each second from `from` on.
fn hears(course: &mut Course, began: Instant, from: usize, shares: impl IntoIterator<Item = f64>) {
    for (i, share) in shares.into_iter().enumerate() {
        course.hear(&plain(24.0 * share, 24.0), at(began, (from + i) as f64));
    }
}

#[test]
fn each_stage_has_its_words() {
    let (mut run, t) = course();
    let now = |run: &Course, s: f64| run.standing(at(t, s));
    assert_eq!(now(&run, 3.0).text(), "Reading the model");
    assert_eq!((now(&run, 3.0).bar(), now(&run, 3.0).share), (None, None));
    run.hear(&plain(0.0, 24.0), at(t, 4.0));
    assert_eq!(now(&run, 4.0).text(), "Computing 0 %, 02JAN1900 00:00");
    run.hear(&plain(8.08, 24.0), at(t, 5.0));
    assert_eq!(now(&run, 5.0).text(), "Computing 33 %, 02JAN1900 08:04");
    assert_eq!(now(&run, 5.0).read(), "Computing 30 %");
    run.hear(
        &line(json!({"sim_hours": 24, "total_hours": 24, "done": true})),
        at(t, 6.0),
    );
    // All is computed, and nobody knows how much is written.
    let writes = now(&run, 7.0);
    assert_eq!(writes.text(), "Writing the results");
    assert_eq!((writes.bar(), writes.share), (None, Some(1.0)));
    // It goes on after its last line, and says something that was meant for before it.
    run.hear(&plain(23.0, 24.0), at(t, 61.0));
    let late = now(&run, 61.0);
    assert_eq!(
        (&*late.text(), late.share),
        ("Writing the results", Some(1.0))
    );
    // A later engine knows, and that is another number.
    let writes = |share: f64| {
        let said =
            json!({"sim_hours": 24, "total_hours": 24, "phase": "write", "write_fraction": share});
        line(said)
    };
    let without = json!({"sim_hours": 24, "total_hours": 24, "phase": "write"});
    for (said, words) in [
        (writes(0.4), "40 %"),
        (writes(0.3), "40 %"),
        (line(without), "40 %"),
        (writes(0.1), "40 %"),
        (writes(0.9), "90 %"),
        (writes(7.0), "90 %"),
    ] {
        run.hear(&said, at(t, 62.0));
        let now = now(&run, 62.0);
        assert_eq!(now.text(), format!("Writing the results {words}"));
        assert_eq!(now.share, Some(1.0));
    }
}

/// As the engine after 0.7.1 says it for the example Muncie.
#[test]
fn what_an_engine_really_says_is_followed() {
    let (mut run, t) = course();
    for (i, (said, words)) in [
        (
            r#""phase":"read","sim_hours":0,"total_hours":0,"step_seconds":0,"done":false"#,
            "Reading the model",
        ),
        (
            r#""phase":"setup","sim_hours":0,"total_hours":24,"step_seconds":0,"done":false"#,
            "Reading the model",
        ),
        (
            r#""phase":"setup","warmup":true,"sim_hours":0,"total_hours":24,"step_seconds":0,"done":false"#,
            "Warm-up",
        ),
        (
            r#""phase":"solve","sim_hours":0,"total_hours":24,"step_seconds":0,"done":false"#,
            "Computing 0 %, 02JAN1900 00:00",
        ),
        (
            r#""phase":"solve","sim_hours":4.375000000000045,"total_hours":24,"step_seconds":10,"done":false"#,
            "Computing 18 %, 02JAN1900 04:22",
        ),
        (
            r#""phase":"solve","sim_hours":23.999999999997996,"total_hours":24,"step_seconds":10,"done":false"#,
            "Computing 100 %, 03JAN1900 00:00",
        ),
        (
            r#""phase":"write","sim_hours":23.999999999997996,"total_hours":24,"step_seconds":10,"done":false"#,
            "Writing the results",
        ),
        (
            r#""phase":"write","sim_hours":23.999999999997996,"total_hours":24,"write_fraction":1.0000,"done":true"#,
            "Writing the results 100 %",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let said = Progress::parse(&format!(r#"{{"schema":"{SCHEMA}",{said}}}"#));
        run.hear(&said.unwrap(), at(t, i as f64));
        assert_eq!(run.standing(at(t, i as f64)).text(), words);
    }
}

#[test]
fn an_engine_that_says_nothing_has_only_the_time() {
    let t = Instant::now();
    let silent = Course::new(t, Some(false)).standing(at(t, 74.0));
    assert_eq!(
        (silent.word().as_str(), silent.reports),
        ("Computing 1:14", Some(false))
    );
    assert_eq!((silent.read().as_str(), silent.bar()), ("Computing", None));
    // Nobody can tell what this one will say.
    let unknown = Course::new(t, None).standing(at(t, 3700.0));
    assert_eq!(
        (unknown.word().as_str(), unknown.reports),
        ("Running 1:01:40", None)
    );
    // It speaks all the same.
    let mut speaks = Course::new(t, Some(false));
    speaks.hear(&line(json!({"phase": "read"})), at(t, 1.0));
    let speaks = speaks.standing(at(t, 1.0));
    assert_eq!(
        (speaks.text().as_str(), speaks.reports),
        ("Reading the model", Some(true))
    );
}

/// The engine is to name its phase. Engines that do, that don't and that do so now and then are followed
/// the same way.
#[test]
fn a_phase_is_taken_where_it_is_known() {
    for named in [
        [true; 6],
        [false; 6],
        [true, false, true, false, true, false],
    ] {
        let (mut run, t) = course();
        let lines = [
            ("read", 0.0, false, "Reading the model"),
            ("setup", 0.0, false, "Reading the model"),
            ("solve", 6.0, false, "Computing 25 %, 02JAN1900 06:00"),
            ("solve", 12.0, false, "Computing 50 %, 02JAN1900 12:00"),
            ("write", 24.0, true, "Writing the results"),
            ("write", 24.0, true, "Writing the results"),
        ];
        for (i, ((phase, hours, done, words), named)) in lines.into_iter().zip(named).enumerate() {
            // Without its phase, a line only comes once it computes.
            if !named && hours == 0.0 {
                continue;
            }
            let mut said = json!({"sim_hours": hours, "total_hours": 24, "done": done});
            if named {
                said["phase"] = phase.into();
            }
            run.hear(&line(said), at(t, i as f64));
            assert_eq!(
                run.standing(at(t, i as f64)).text(),
                words,
                "{named} {phase}"
            );
        }
    }
    // One that nobody knows, without a word of how far it is, says nothing of computing.
    let (mut run, t) = course();
    run.hear(&line(json!({"phase": "dance"})), at(t, 1.0));
    assert_eq!(run.standing(at(t, 1.0)).text(), "Reading the model");
    // An unknown word is as good as none, and is not shown.
    for phase in [json!("dance"), json!(7), json!(null)] {
        let (mut run, t) = course();
        let said = json!({"sim_hours": 6, "total_hours": 24, "phase": phase});
        run.hear(&line(said), at(t, 1.0));
        let words = run.standing(at(t, 1.0)).text();
        assert_eq!(words, "Computing 25 %, 02JAN1900 06:00");
    }
}

#[test]
fn a_warm_up_is_no_part_of_the_plan() {
    let marked = [
        json!({"sim_hours": 5, "total_hours": 24, "phase": "warmup"}),
        json!({"sim_hours": 5, "total_hours": 24, "phase": "solve", "warm_up": true}),
        json!({"sim_hours": 0, "total_hours": 0, "phase": "setup", "warmup": true}),
    ];
    for said in marked {
        let (mut run, t) = course();
        run.hear(&line(said.clone()), at(t, 1.0));
        let warm = run.standing(at(t, 1.0));
        assert_eq!((&*warm.text(), warm.bar()), ("Warm-up", None), "{said}");
        run.hear(&plain(0.0, 24.0), at(t, 2.0));
        // One that comes late changes nothing.
        run.hear(&line(said), at(t, 3.0));
        let words = run.standing(at(t, 3.0)).text();
        assert_eq!(words, "Computing 0 %, 02JAN1900 00:00");
    }
}

/// What is shown together was said together. A line that can't be true is passed over as a whole.
#[test]
fn a_line_counts_as_a_whole_or_not_at_all() {
    // Neither a number that JSON doesn't have nor another program's line is progress.
    for text in [
        format!(r#"{{"schema":"{SCHEMA}","sim_hours":NaN,"total_hours":24}}"#),
        r#"{"schema":"other"}"#.into(),
        "[progress] loop start".into(),
    ] {
        assert_eq!(Progress::parse(&text), None);
    }
    let (mut run, t) = course();
    let mut heard = |said: Progress| {
        run.hear(&said, t);
        run.standing(t).text()
    };
    // Before the first good one.
    for bad in [
        plain(3.0, 0.0),
        plain(-2.0, 24.0),
        plain(250.0, 24.0),
        plain(1.0, -24.0),
    ] {
        assert_eq!(heard(bad), "Reading the model");
    }
    assert_eq!(heard(line(json!({"sim_hours": 3}))), "Reading the model");
    let half = "Computing 50 %, 02JAN1900 12:00";
    assert_eq!(heard(plain(12.0, 24.0)), half);
    for bad in [
        // Another total, none, more than all of it, and an older one.
        plain(13.0, 48.0),
        plain(14.0, 0.0),
        line(json!({"sim_hours": 15})),
        plain(15.0, 6.0),
        plain(30.0, 24.0),
        plain(6.0, 24.0),
        plain(-1.0, 24.0),
    ] {
        assert_eq!(heard(bad), half, "{bad:?}");
    }
    // One whose numbers are something else says nothing at all, also of the stage.
    let good = json!({"sim_hours": 15, "total_hours": 24, "step_seconds": 10, "phase": "write",
        "write_fraction": 0.75});
    for key in ["sim_hours", "total_hours", "step_seconds", "write_fraction"] {
        for bad in [
            json!("bad"),
            json!("15"),
            json!(null),
            json!([15]),
            json!(true),
        ] {
            let mut said = good.clone();
            said[key] = bad;
            assert_eq!(heard(line(said.clone())), half, "{said}");
        }
    }
    assert_eq!(heard(plain(16.0, 24.0)), "Computing 66 %, 02JAN1900 16:00");
    // The last digits are rounded.
    let all = "Computing 100 %, 03JAN1900 00:00";
    assert_eq!(heard(plain(24.000000000000004, 24.0)), all);
    assert_eq!(heard(plain(23.999999999997996, 24.0)), all);
    assert_eq!(run.standing(t).share, Some(1.0));
    // 0.29 times 100 is less than 29.
    assert_eq!([0.29, 0.999].map(|s| percent(s, 1)), ["29 %", "99 %"]);
}

/// The calendar is that of the library that reads the result files.
#[test]
fn a_moment_is_exact_or_missing() {
    let after = |start: &str, seconds: f64| {
        let (mut run, t) = course();
        run.starts = moment(start);
        run.hear(&plain(seconds / 3600.0, 1e6), t);
        run.standing(t).moment()
    };
    assert_eq!(after("31Dec2023 23:59:50", 0.0), "31DEC2023 23:59");
    assert_eq!(after("31Dec2023 23:59:50", 20.0), "01JAN2024 00:00");
    assert_eq!(after("28Feb2024 24:00:00", 60.0), "29FEB2024 00:01");
    // No day, no such zone, a year with too many digits, and the end of all years.
    for start in [
        "29Feb1900 00:00:00",
        "01Jan2024 00:00:00 UTC",
        "01Jan99999999999999999 0000",
        "31Dec9999 23:00:00",
        ",,,",
        "",
    ] {
        assert_eq!(after(start, 7200.0), "", "{start}");
    }
}

#[test]
fn the_time_step_is_said_where_it_changes() {
    let (mut run, t) = course();
    let step = |hours: f64, s: f64| {
        line(json!({"sim_hours": hours, "total_hours": 24, "step_seconds": s}))
    };
    run.hear(&step(0.0, 0.0), t);
    run.hear(&step(6.0, 10.0), t);
    assert_eq!(run.standing(t).moment(), "02JAN1900 06:00");
    // 8.2 times 60 is a little less than 492.
    run.hear(&step(8.2, 2.5), t);
    assert_eq!(run.standing(t).moment(), "02JAN1900 08:12, time step 2.5 s");
    run.hear(&step(8.2, 0.00390625), t);
    let small = "02JAN1900 08:12, time step 0.003906 s";
    assert_eq!(run.standing(t).moment(), small);
}

/// It starts fast, as a plan whose floodplain is still dry does, and is then steady.
#[test]
fn the_time_left_is_that_of_the_last_part() {
    let (mut run, t) = course();
    let outlook = |run: &Course, s: usize| run.standing(at(t, s as f64)).outlook();
    hears(&mut run, t, 0, [0.0, 0.2]);
    let steady = |s: usize| 0.2 + 0.01 * (s - 1) as f64;
    hears(&mut run, t, 2, (2..6).map(steady));
    assert_eq!(outlook(&run, 5), "", "too early to tell");
    let (mut slow, _) = course();
    hears(&mut slow, t, 0, (0..15).map(|s| 0.001 * f64::from(s)));
    assert_eq!(outlook(&slow, 14), "", "too little to tell");
    let mut said = Vec::new();
    for s in 6..80 {
        hears(&mut run, t, s, [steady(s)]);
        // 80 % are left at 1 % a second. All of the run so far would be twice as fast.
        let left = run.standing(at(t, s as f64)).left.unwrap().as_secs_f64();
        assert!((left - (81 - s) as f64).abs() < 1.5, "{left} at {s}");
        said.push(outlook(&run, s));
    }
    said.dedup();
    assert_eq!(
        said[..3],
        ["about 1 min left", "about 55 s left", "about 50 s left"]
    );
    assert_eq!(said.len(), 12, "it went up again: {said:?}");
}

#[test]
fn a_run_that_gets_slower_takes_longer_and_the_number_stays_calm() {
    let (mut run, t) = course();
    // Twice as slow after every 20 seconds up to 80, and never quite the same from second to second.
    let mut share = 0.0;
    let mut said = Vec::new();
    for s in 0..130 {
        let speed = 0.02 / f64::from(1 << (s / 20).min(4));
        share += speed * if s % 2 == 0 { 1.15 } else { 0.85 };
        hears(&mut run, t, s, [share]);
        said.push(run.standing(at(t, s as f64)).left);
    }
    let lefts: Vec<f64> = said.iter().flatten().map(Duration::as_secs_f64).collect();
    let rises = lefts.windows(2).filter(|w| w[1] > w[0]).count();
    assert!((3..=9).contains(&rises), "it rose {rises} times: {lefts:?}");
    let (last, really) = (lefts.last().unwrap(), (1.0 - share) / (0.02 / 16.0));
    assert!((last / really - 1.0).abs() < 0.3, "{last} of {really}");
}

#[test]
fn a_time_is_only_as_exact_as_it_can_be() {
    let words = [0, 9, 27, 59, 60, 95, 299, 300, 3599, 7199, 7200, 90000].map(|s| {
        let text = rough(Duration::from_secs(s));
        assert!(!text.is_empty());
        text
    });
    assert_eq!(
        words,
        [
            "5 s",
            "5 s",
            "25 s",
            "55 s",
            "1 min",
            "1 min 30 s",
            "4 min 30 s",
            "5 min",
            "59 min",
            "119 min",
            "2 h",
            "25 h"
        ]
    );
}

#[test]
fn silence_is_said_at_every_stage() {
    let (mut run, t) = course();
    let outlook = |run: &Course, s: f64| run.standing(at(t, s)).outlook();
    // It promised a first word.
    assert_eq!(outlook(&run, 19.0), "");
    assert_eq!(outlook(&run, 20.0), "No news for 20 s");
    run.hear(&line(json!({"phase": "read"})), at(t, 30.0));
    assert_eq!(outlook(&run, 49.0), "");
    assert_eq!(outlook(&run, 50.0), "No news for 20 s");
    hears(&mut run, t, 50, (0..12).map(|s| 0.03 * f64::from(s)));
    assert_eq!(outlook(&run, 61.0), "about 20 s left");
    assert_eq!(outlook(&run, 80.9), "about 5 s left");
    assert_eq!(outlook(&run, 81.0), "No news for 20 s");
    let left = run.standing(at(t, 81.0)).left;
    assert_eq!(left, None, "several plans would still count it");
    assert_eq!(outlook(&run, 150.0), "No news for 1 min");
    // It speaks again, and that little took all this time.
    hears(&mut run, t, 151, [0.34]);
    assert_eq!(outlook(&run, 151.0), "about 99 min left");
    run.hear(&line(json!({"done": true})), at(t, 152.0));
    assert_eq!(outlook(&run, 171.0), "");
    assert_eq!(outlook(&run, 172.0), "No news for 20 s");
    // One that promised nothing owes nothing.
    for reports in [Some(false), None] {
        assert_eq!(outlook(&Course::new(t, reports), 999.0), "");
    }
}

/// What is still to come is the writing, and nobody knows how long that takes.
#[test]
fn no_time_is_left_once_all_is_computed() {
    for all in [1.0, 23.999999999997996 / 24.0] {
        let (mut run, t) = course();
        hears(&mut run, t, 0, (0..7).map(|s| f64::from(s) / 12.0));
        let before = run.standing(at(t, 6.0));
        assert_eq!(before.outlook(), "about 5 s left");
        // So soon after the one before it.
        run.hear(&plain(24.0 * all, 24.0), at(t, 6.1));
        let now = run.standing(at(t, 6.1));
        assert_eq!(now.text(), "Computing 100 %, 03JAN1900 00:00");
        let both = [now.clone(), now.clone()];
        let words = |going: &[Standing]| Overall::of(0, going, 0, false).text();
        assert_eq!(words(&both), "Engine: 0 of 2 plans, 100 % computed");
        assert_eq!(words(&[before, now]), "Engine: 0 of 2 plans, 75 % computed");
    }
}

/// It still speaks every second, and is no further.
#[test]
fn no_time_is_left_of_a_forecast_that_was_wrong() {
    let (mut run, t) = course();
    hears(&mut run, t, 0, (0..10).map(|s| 0.1 * f64::from(s)));
    hears(&mut run, t, 10, [0.9; 90]);
    let outlook = |run: &Course, s: f64| run.standing(at(t, s)).outlook();
    assert_eq!(outlook(&run, 9.5), "about 5 s left");
    for s in [10.0, 15.0, 20.0, 30.0, 99.0] {
        assert_eq!(outlook(&run, s), "", "after {s} s");
    }
    // The forecast is far away, and nothing moves.
    let (mut run, _) = course();
    hears(&mut run, t, 0, (0..12).map(|s| 0.01 * f64::from(s)));
    hears(&mut run, t, 12, [0.11; 60]);
    assert_eq!(outlook(&run, 39.0), "about 1 min left");
    assert_eq!(outlook(&run, 41.0), "");
    assert_eq!(outlook(&run, 71.0), "");
    // It goes on, and much slower.
    hears(&mut run, t, 72, [0.12]);
    assert!(outlook(&run, 72.0).ends_with("min left"));
}

/// The window of HEC-RAS counts in steps of 1 %, and shows a moment of its own.
#[test]
fn what_hec_ras_shows_is_followed_the_same_way() {
    let t = Instant::now();
    let mut run = Course::watched(t, Stage::Running);
    let shows = |run: &mut Course, s: f64, share: Option<f64>, clock: &str| {
        let moment = moment(&format!("02JAN1900 {clock}"));
        run.see(Stage::Computing, share, moment, at(t, s));
        run.standing(at(t, s))
    };
    run.see(Stage::Geometry, None, None, at(t, 1.0));
    assert_eq!(run.standing(at(t, 2.0)).text(), "Geometry preprocessor");
    shows(&mut run, 2.0, Some(0.0604), "01:27:00");
    shows(&mut run, 4.0, Some(0.0957), "02:17:50");
    let now = shows(&mut run, 10.0, Some(0.1309028), "03:20:50");
    assert_eq!(
        now.text(),
        "Computing 13 %, 02JAN1900 03:20, about 2 min left"
    );
    assert_eq!(now.bar(), Some(0.1309028));
    // What is missing in the window is left out.
    let now = shows(&mut run, 11.0, None, "24:00:00");
    assert!(now.text().starts_with("Computing, 03JAN1900 00:00"));
    assert_eq!(shows(&mut run, 12.0, Some(7.0), "").headline(), "Computing");
    // At midnight it is looked at after the new time and before the new day, or the other way round.
    let moments = |shown: [&str; 4]| {
        let mut run = Course::watched(t, Stage::Running);
        shown.map(|stamp| {
            run.see(Stage::Computing, Some(0.5), moment(stamp), t);
            run.standing(t).moment()
        })
    };
    let day_late = [
        "02JAN1900 23:59:50",
        "02JAN1900 00:00:00",
        "03JAN1900 00:00:10",
        "",
    ];
    let said = ["02JAN1900 23:59", "", "03JAN1900 00:00", ""];
    assert_eq!(moments(day_late), said);
    let day_early = [
        "03JAN1900 23:59:50",
        "03JAN1900 00:00:00",
        "",
        "03JAN1900 00:01:10",
    ];
    let said = ["03JAN1900 23:59", "", "", "03JAN1900 00:01"];
    assert_eq!(moments(day_early), said);
    // A long run takes minutes for 1 %.
    let mut run = Course::watched(t, Stage::Running);
    for i in 0..6 {
        let share = 0.1 + 0.01 * f64::from(i);
        shows(&mut run, 110.0 * f64::from(i), Some(share), "01:00:00");
    }
    let outlook = |s: f64| run.standing(at(t, s)).outlook();
    assert_eq!(outlook(550.0), "about 2 h left");
    assert_eq!(outlook(849.0), "about 2 h left");
    assert_eq!(outlook(851.0), "Last change in its window 5 min ago");
    run.see(Stage::Keeping, None, None, at(t, 552.0));
    assert_eq!(run.standing(at(t, 999.0)).text(), "Keeping the results");
}

/// A burst of lines is no reason to remember each.
#[test]
fn few_marks_are_kept_of_many_lines() {
    let (mut run, t) = course();
    for i in 0..100_000 {
        let share = f64::from(i) / 100_000.0;
        run.hear(&plain(24.0 * share, 24.0), at(t, 10.0 * share));
    }
    assert!(run.marks.len() < 50, "{}", run.marks.len());
}

#[test]
fn several_plans_are_counted_together() {
    let known = |share: f64, left: u64| Standing {
        stage: Stage::Computing,
        reports: Some(true),
        share: Some(share),
        left: Some(Duration::from_secs(left)),
        ..Standing::default()
    };
    let words = |done, going: &[Standing], waiting| Overall::of(done, going, waiting, false).text();
    let two = [known(0.5, 40), known(0.6, 90)];
    assert_eq!(words(2, &two, 1), "Engine: 2 of 5 plans, 62 % computed");
    let all = "Engine: 2 of 4 plans, 77 % computed";
    assert_eq!(words(2, &two, 0), format!("{all}, about 1 min 30 s left"));
    assert_eq!(
        Overall::of(2, &two, 0, false).read(),
        "Engine: 2 of 4 plans, 70 % computed"
    );
    // HEC-RAS computes others, and nobody knows how long that takes.
    assert_eq!(Overall::of(2, &two, 0, true).text(), all);
    // One that writes has computed all, and how long it writes is not known.
    let mut writes = known(1.0, 0);
    (writes.stage, writes.left) = (Stage::Writing, None);
    let all = "Engine: 0 of 2 plans, 75 % computed";
    assert_eq!(words(0, &[writes, known(0.5, 9)], 0), all);
    // How much of all is computed isn't known where that is not known of one.
    for (stage, reports) in [(Stage::Reading, true), (Stage::Computing, false)] {
        let silent = Standing {
            stage,
            reports: Some(reports),
            ..Standing::default()
        };
        assert_eq!(
            words(1, &[known(0.5, 40), silent], 0),
            "Engine: 1 of 3 plans"
        );
    }
}

#[test]
fn a_finished_run_says_what_took_how_long() {
    let took = |timings: Value| took(&json!({"timings": timings}));
    let all =
        json!({"read_s": 0.14, "setup_s": 0.16, "solve_s": 59.83, "write_s": 6, "total_s": 66});
    assert_eq!(
        took(all).unwrap(),
        "reading 0.1 s, setup 0.2 s, computing 59.8 s, writing 6.0 s"
    );
    let some = json!({"read_s": null, "setup_s": 2, "solve_s": null});
    assert_eq!(took(some).unwrap(), "setup 2.0 s");
    assert_eq!(took(json!(null)), None);
    assert_eq!(took(json!({"solve_s": "fast"})), None);
    let old = super::took(&json!({"engine_report": {"run_s": 31.25}}));
    assert_eq!(old.unwrap(), "computing 31.2 s");
}

#[test]
fn engine_072_coupled_progress_and_legacy_diffusion_wave() {
    // Recorded stderr, with the first two solve heartbeats separated to test the estimate.
    let (mut run, t) = course();
    for (s, raw) in [
        (
            0.,
            r#"{"schema":"fast-unsteady-progress/v1","phase":"read","sim_hours":0,"total_hours":0}"#,
        ),
        (
            1.,
            r#"{"schema":"fast-unsteady-progress/v1","phase":"setup","warmup":true,"sim_hours":0,"total_hours":24}"#,
        ),
        (
            2.,
            r#"{"schema":"fast-unsteady-progress/v1","phase":"solve","sim_hours":0,"total_hours":24}"#,
        ),
        (
            3.,
            r#"{"schema":"fast-unsteady-progress/v1","phase":"solve","sim_hours":2.9611111111111015,"total_hours":24}"#,
        ),
        (
            9.,
            r#"{"schema":"fast-unsteady-progress/v1","phase":"solve","sim_hours":3.372222222222211,"total_hours":24}"#,
        ),
    ] {
        run.hear(&Progress::parse(raw).unwrap(), at(t, s));
    }
    let now = run.standing(at(t, 9.));
    assert_eq!(now.simulated.as_deref(), Some("02JAN1900 03:22"));
    assert!(now.left.is_some() && now.share.unwrap() > 0.14);
    let legacy = r#"{"schema":"fast-unsteady-progress/v1","sim_hours":6,"total_hours":6,"steps":180,"step_seconds":120,"wall_seconds":0.345,"done":true}"#;
    let (mut old, t) = course();
    old.hear(&Progress::parse(legacy).unwrap(), t);
    assert_eq!(old.standing(t).share, Some(1.));
}

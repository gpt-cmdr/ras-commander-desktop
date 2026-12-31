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
    course.starts = crate::prepared::minutes("01Jan1900 2400");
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
    assert_eq!(now(&run, 3.0).bar(), Some(0.0));
    run.hear(&plain(0.0, 24.0), at(t, 4.0));
    assert_eq!(now(&run, 4.0).text(), "Computing 0 %, 02JAN1900 00:00");
    run.hear(&plain(8.08, 24.0), at(t, 5.0));
    assert_eq!(now(&run, 5.0).text(), "Computing 33 %, 02JAN1900 08:04");
    assert_eq!(now(&run, 5.0).read(), "Computing 30 %");
    run.hear(
        &line(json!({"sim_hours": 24, "total_hours": 24, "done": true})),
        at(t, 6.0),
    );
    let writes = now(&run, 60.0);
    assert_eq!(writes.text(), "Writing the results");
    assert_eq!((writes.bar(), writes.share), (Some(1.0), None));
    // It goes on after its last line, and says something that was meant for before it.
    run.hear(&plain(23.0, 24.0), at(t, 61.0));
    assert_eq!(now(&run, 61.0).text(), "Writing the results");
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
        json!({"sim_hours": -2, "total_hours": 24}),
    ];
    for said in marked {
        let (mut run, t) = course();
        run.hear(&line(said.clone()), at(t, 1.0));
        let warm = run.standing(at(t, 1.0));
        assert_eq!(
            warm.text(),
            "Computing, Warm-up before the simulated time",
            "{said}"
        );
        assert_eq!((warm.share, warm.bar()), (None, Some(0.0)));
        run.hear(&plain(0.0, 24.0), at(t, 2.0));
        // One that comes late changes nothing.
        run.hear(&line(said), at(t, 3.0));
        let words = run.standing(at(t, 3.0)).text();
        assert_eq!(words, "Computing 0 %, 02JAN1900 00:00");
    }
}

#[test]
fn numbers_that_make_no_sense_are_not_shown() {
    let (mut run, t) = course();
    let now = |run: &Course| run.standing(at(t, 1.0)).text();
    // Neither a number that JSON doesn't have nor another program's line is progress.
    for text in [
        format!(r#"{{"schema":"{SCHEMA}","sim_hours":NaN,"total_hours":24}}"#),
        r#"{"schema":"other"}"#.into(),
        "[progress] loop start".into(),
    ] {
        assert_eq!(Progress::parse(&text), None);
    }
    run.hear(&line(json!({"sim_hours": null, "total_hours": 24})), t);
    assert_eq!(now(&run), "Computing");
    run.hear(&plain(3.0, 0.0), t);
    assert_eq!(now(&run), "Computing, 02JAN1900 03:00");
    run.hear(&plain(12.0, 24.0), t);
    assert_eq!(now(&run), "Computing 50 %, 02JAN1900 12:00");
    // An older line came later.
    run.hear(&plain(6.0, 24.0), t);
    assert_eq!(now(&run), "Computing 50 %, 02JAN1900 12:00");
    run.hear(&plain(30.0, 24.0), t);
    assert_eq!(now(&run), "Computing 100 %, 03JAN1900 00:00");
    // 0.29 times 100 is less than 29.
    assert_eq!([0.29, 0.999].map(|s| percent(s, 1)), ["29 %", "99 %"]);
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
fn silence_is_said_while_it_computes_and_not_after() {
    let (mut run, t) = course();
    hears(&mut run, t, 0, (0..12).map(|s| 0.03 * f64::from(s)));
    let outlook = |run: &Course, s: f64| run.standing(at(t, s)).outlook();
    assert_eq!(outlook(&run, 11.0), "about 20 s left");
    assert_eq!(outlook(&run, 30.9), "about 5 s left");
    assert_eq!(outlook(&run, 31.0), "No news for 20 s");
    let left = run.standing(at(t, 31.0)).left;
    assert_eq!(left, None, "several plans would still count it");
    assert_eq!(outlook(&run, 100.0), "No news for 1 min");
    // It speaks again.
    hears(&mut run, t, 101, [0.34]);
    assert!(!outlook(&run, 101.0).contains("No news"));
    run.hear(&line(json!({"done": true})), at(t, 102.0));
    assert_eq!(
        outlook(&run, 200.0),
        "",
        "writing takes as long as it takes"
    );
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
    let words = |done, going: &[Standing], waiting| Overall::of(done, going, waiting).text();
    let two = [known(0.5, 40), known(0.6, 90)];
    assert_eq!(words(2, &two, 1), "2 of 5 done, 62 % of all");
    assert_eq!(
        words(2, &two, 0),
        "2 of 4 done, 77 % of all, about 1 min 30 s left"
    );
    assert_eq!(Overall::of(2, &two, 0).read(), "2 of 4 done, 70 % of all");
    // One that still reads has all before it, and one that writes has computed all.
    let mut reads = known(0.0, 0);
    (reads.stage, reads.share, reads.left) = (Stage::Reading, None, None);
    assert_eq!(words(0, &[reads.clone()], 1), "0 of 2 done, 0 % of all");
    reads.stage = Stage::Writing;
    assert_eq!(words(0, &[reads.clone()], 1), "0 of 2 done, 50 % of all");
    assert_eq!(words(0, &[reads], 0), "0 of 1 done, 99 % of all");
    // A share of all would leave out the one that says nothing.
    let silent = Standing {
        stage: Stage::Computing,
        reports: Some(false),
        ..Standing::default()
    };
    assert_eq!(words(1, &[known(0.5, 40), silent], 0), "1 of 3 done");
}

#[test]
fn a_finished_run_says_what_took_how_long() {
    let took = |timings: Value| took(&json!({"timings": timings}));
    let all =
        json!({"read_s": 0.14, "setup_s": 0.16, "solve_s": 59.83, "write_s": 6, "total_s": 66});
    assert_eq!(
        took(all).unwrap(),
        "reading 0.3 s, computing 59.8 s, writing 6.0 s"
    );
    let some = json!({"read_s": 2, "setup_s": null, "solve_s": null});
    assert_eq!(took(some).unwrap(), "reading 2.0 s");
    assert_eq!(took(json!(null)), None);
    assert_eq!(took(json!({"solve_s": "fast"})), None);
}

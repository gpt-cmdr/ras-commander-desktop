//! DSS and restart files that could not be moved with the results of their run.

use super::*;

const DSS: &str = "M.dss";
const RESTART: &str = "M.p07.02JAN2000 0000.rst";

/// The results are there, and the run says which of its other files are not, and where those are.
fn assert_late(model: &Model, run: &NativeRun, files: &[&str]) {
    assert_eq!(run.outcome(), Outcome::NotKeptYet, "{run:?}");
    assert!(run.output.as_ref().is_some_and(|p| p.is_file()), "{run:?}");
    assert!(!run.unresolved() && !run.other_window);
    let why = run.why().unwrap();
    for file in [DSS, RESTART] {
        let (first, _) = why.split_once("could not be kept yet.").unwrap();
        assert_eq!(first.contains(file), files.contains(&file), "{why}");
    }
    let copy = model.copies()[0].file_name().unwrap().to_owned();
    assert!(why.contains(copy.to_str().unwrap()), "{why}");
    assert!(why.ends_with("Press F5 to try again."), "{why}");
}

/// Plan p07 is done, and these of its files could not be moved.
fn late(name: &str, files: &[&str]) -> (Model, PathBuf, Vec<fs::File>) {
    let model = finished_alone(name);
    let copy = model.copies().remove(0);
    let held = files.iter().map(|f| alone(&copy.join(f))).collect();
    assert!(model.open().0.is_none());
    assert_eq!(model.records(), ["p07 written"]);
    (model, copy, held)
}

/// Writes into a file without another time, or with one.
fn rewrite(p: &Path, text: &str, same_time: bool) {
    let time = fs::metadata(p).unwrap().modified().unwrap();
    fs::write(p, text).unwrap();
    let time = match same_time {
        true => time,
        false => time + Duration::from_secs(5),
    };
    let file = fs::File::options().write(true).open(p).unwrap();
    file.set_modified(time).unwrap();
}

/// Everything is where the run wants it, and the copy and the note are gone.
fn assert_arrived(model: &Model) {
    let (_, runs) = model.open();
    model.assert_results(&runs, "p07", "plan 07\n");
    assert_eq!(runs[0].outcome(), Status::Written.into());
    model.assert_clean("arrived");
}

#[test]
fn a_file_in_use_waits_while_hec_ras_goes_on() {
    let model = Model::new("late, and the next plan");
    model.go();
    let mut window = model.window("compute 07 04", "ended");
    let copy = model.copies().remove(0);
    let held = alone(&copy.join(RESTART));
    fs::write(model.0.join("release"), "").unwrap();
    window.wait().unwrap();
    assert_eq!(model.records(), ["p07 written", "p04 written"]);
    let runs = model.list();
    assert_late(&model, &runs[0], &[RESTART]);
    model.assert_results(&runs, "p04", "plan 07\nplan 04\n");
    drop(held);
    assert_arrived(&model);
}

#[test]
fn a_file_that_is_free_again_arrives_at_the_next_opening() {
    let (model, copy, mut held) = late("late, and free again", &[DSS, RESTART]);
    assert_late(&model, &model.open().1[0], &[DSS, RESTART]);
    // The restart file is free first.
    held.pop();
    // Each try can take seconds, so only a person's reload does it.
    assert!(recover(&model.project(), &model.notes(), false).is_none());
    assert_late(&model, &model.list()[0], &[DSS, RESTART]);
    assert_late(&model, &model.open().1[0], &[DSS]);
    assert!(copy.join(DSS).is_file() && !copy.join(RESTART).exists());
    assert_eq!(fs::read(model.folder("p07").join(RESTART)).unwrap(), b"07");
    held.clear();
    assert_arrived(&model);
}

/// Somebody has put a file there meanwhile: the same one, or others.
#[test]
fn a_file_in_its_place_is_not_replaced() {
    for there in ["plan 07\n", "plan 70\n", "another and longer one\n"] {
        let (model, copy, held) = late("late, and one is there", &[DSS]);
        let place = model.folder("p07").join(DSS);
        fs::write(&place, there).unwrap();
        // Nobody knows what is in the one that can't be read.
        let unknown = model.open().1.remove(0);
        drop(held);
        if there == "plan 07\n" {
            assert_arrived(&model);
            continue;
        }
        for _ in 0..2 {
            let (_, runs) = model.open();
            assert_eq!(fs::read_to_string(copy.join(DSS)).unwrap(), "plan 07\n");
            assert_eq!(fs::read_to_string(&place).unwrap(), there);
            assert_eq!(runs[0].outcome(), Outcome::NotKeptYet, "{runs:?}");
            let why = runs[0].why().unwrap();
            assert!(why.contains("M.dss: it is there already"), "{why}");
        }
        assert_eq!(unknown.outcome(), Outcome::NotKeptYet, "{unknown:?}");
        fs::remove_file(&place).unwrap();
        assert_arrived(&model);
    }
}

/// It was there before anybody tried to keep the one that HEC-RAS wrote.
#[test]
fn a_file_that_was_there_first_is_not_replaced() {
    let model = finished_alone("late, and one was there first");
    let (copy, place) = (model.copies().remove(0), model.folder("p07").join(DSS));
    fs::write(&place, "plan 70\n").unwrap();
    for _ in 0..2 {
        let (_, runs) = model.open();
        assert_eq!(fs::read_to_string(&place).unwrap(), "plan 70\n");
        assert_eq!(fs::read_to_string(copy.join(DSS)).unwrap(), "plan 07\n");
        assert_eq!(runs[0].outcome(), Outcome::NotKeptYet, "{runs:?}");
        let why = runs[0].why().unwrap();
        assert!(why.contains("M.dss: it is there already"), "{why}");
    }
    fs::remove_file(&place).unwrap();
    assert_arrived(&model);
}

/// HEC-RAS itself still had it open. Windows can set the time of a file when it is closed.
#[test]
fn a_file_that_hec_ras_closes_a_moment_later_arrives() {
    use std::os::windows::fs::OpenOptionsExt as _;
    for long in [false, true] {
        let model = Model::new(&format!("late, closed later, {long}"));
        model.go();
        let mut window = model.window("compute 07 04", "ended");
        let source = model.copies()[0].join(RESTART);
        let mut held = fs::File::options();
        let held = held.read(true).write(true).share_mode(0).open(&source);
        let held = held.unwrap();
        fs::write(model.0.join("release"), "").unwrap();
        // It is noted by now, and nobody has given up yet.
        std::thread::sleep(Duration::from_millis(700));
        held.set_modified(SystemTime::now() + Duration::from_secs(5))
            .unwrap();
        let held = long.then_some(held);
        window.wait().unwrap();
        let runs = model.list();
        match held {
            Some(_) => assert_late(&model, &runs[0], &[RESTART]),
            None => model.assert_results(&runs, "p07", "plan 07\n"),
        }
        drop(held);
        assert_arrived(&model);
    }
}

#[test]
fn a_file_that_changed_after_hec_ras_had_finished_is_not_moved() {
    for (now, same_time) in [
        ("plan 07\nand more\n", true),
        ("p", true),
        ("plan 70\n", false),
    ] {
        let (model, copy, held) = late("late, and changed", &[DSS]);
        drop(held);
        rewrite(&copy.join(DSS), now, same_time);
        let place = model.folder("p07").join(DSS);
        for _ in 0..2 {
            let (_, runs) = model.open();
            assert_eq!(fs::read_to_string(copy.join(DSS)).unwrap(), now);
            assert!(!place.exists());
            assert_late(&model, &runs[0], &[DSS]);
            let why = runs[0].why().unwrap();
            assert!(why.contains("was changed after HEC-RAS had"), "{why}");
        }
        // Nor does it replace the good one that somebody has saved before.
        fs::write(&place, "plan 07\n").unwrap();
        model.open();
        assert_eq!(fs::read_to_string(&place).unwrap(), "plan 07\n");
        assert_eq!(fs::read_to_string(copy.join(DSS)).unwrap(), now);
    }
}

/// Has the note say what those of earlier versions did.
fn of_an_earlier_version(model: &Model) {
    change(&model.note(), |job| {
        let extras = job["extras"].as_object_mut().unwrap();
        extras.remove("late");
        extras.remove("noted");
    });
}

#[test]
fn a_note_of_an_earlier_version_says_nothing_about_what_arrived() {
    for what in ["by hand", "left"] {
        let (model, copy, held) = late(&format!("late, old note, {what}"), &[DSS]);
        of_an_earlier_version(&model);
        drop(held);
        let place = model.folder("p07").join(DSS);
        for _ in 0..2 {
            let (_, runs) = model.open();
            assert_eq!(fs::read_to_string(copy.join(DSS)).unwrap(), "plan 07\n");
            assert!(!place.exists());
            assert_late(&model, &runs[0], &[DSS]);
        }
        if what == "by hand" {
            fs::write(&place, "plan 70\n").unwrap();
            assert_eq!(model.open().1[0].outcome(), Outcome::NotKeptYet);
            fs::write(&place, "plan 07\n").unwrap();
            assert_arrived(&model);
        } else {
            let run = model.list().remove(0).leave(&model.notes());
            assert_eq!(run.outcome(), Outcome::NotKept, "{run:?}");
            model.open();
            assert!(copy.join(DSS).is_file());
        }
    }
}

/// HEC-RAS only read the DSS file in the copy, and everything that it wrote has arrived.
#[test]
fn a_note_of_an_earlier_version_waits_only_for_what_hec_ras_wrote() {
    let model = Model::new("late, old note, nothing missing");
    fs::write(model.0.join("model").join("rain.dss"), "rain").unwrap();
    model.go();
    let mut window = model.window("compute 07 04", "ended");
    let copy = model.copies().remove(0);
    let held = alone(&copy.join("M.g02"));
    fs::write(model.0.join("release"), "").unwrap();
    window.wait().unwrap();
    // A plan to come can read what the first one wrote, so that is still there too.
    assert!(copy.join("rain.dss").is_file() && copy.join(RESTART).is_file());
    of_an_earlier_version(&model);
    drop(held);
    assert_arrived(&model);
    model.assert_results(&model.list(), "p04", "plan 07\nplan 04\n");
}

#[test]
fn a_window_that_was_ended_between_two_files() {
    for what in ["free", "grown"] {
        let model = finished_alone(&format!("late, between two files, {what}"));
        let copy = model.copies().remove(0);
        let held = alone(&copy.join(RESTART));
        // The DSS file has arrived by then, and nobody has noted that.
        model.ended_at("open", "results");
        let folder = model.folder("p07");
        assert!(folder.join(DSS).is_file() && !copy.join(DSS).exists());
        drop(held);
        if what == "free" {
            assert_arrived(&model);
            continue;
        }
        fs::write(copy.join(RESTART), "07 and more").unwrap();
        let (_, runs) = model.open();
        assert_late(&model, &runs[0], &[RESTART]);
        assert!(copy.join(RESTART).is_file() && !folder.join(RESTART).exists());
    }
    // The same when they were tried again.
    let (model, copy, held) = late("late, between two late files", &[DSS, RESTART]);
    drop(held);
    fs::rename(copy.join(DSS), model.folder("p07").join(DSS)).unwrap();
    assert_arrived(&model);
}

#[test]
fn two_windows_with_a_late_file() {
    let (model, copy, held) = late("late, two windows", &[DSS]);
    let (note, record) = (model.note(), model.folder("p07").join("run.json"));
    let before = (read(&note), read(&record));
    drop(held);
    // The other one still works on a plan of the same order.
    let window = attempt::lock(note.parent().unwrap()).unwrap();
    let run = model.open().1.remove(0);
    assert_late(&model, &run, &[DSS]);
    let run = run.leave(&model.notes());
    assert_late(&model, &run, &[DSS]);
    let said = run.unsaved.as_ref().expect("nothing happened at the click");
    assert!(said.contains("Nothing was decided"), "{said}");
    assert_eq!((read(&note), read(&record)), before);
    assert_eq!(fs::read_to_string(copy.join(DSS)).unwrap(), "plan 07\n");
    drop(window);
    assert_arrived(&model);
}

/// Also when the window is ended by force meanwhile.
#[test]
fn late_files_are_left_where_they_are() {
    for at in ["", "written", "settled", "clearing"] {
        let (model, copy, held) = late(&format!("late, left there {at}-"), &[DSS]);
        if !at.is_empty() {
            model.ended_at("leave", at);
        }
        if at == "written" {
            // The record says so, but not yet the job.
            assert_late(&model, &model.open().1[0], &[DSS]);
        }
        let left = model.list().remove(0).leave(&model.notes());
        let whole = |run: &NativeRun| {
            assert_eq!(run.outcome(), Outcome::NotKept, "{at}: {run:?}");
            // The results are as good as before.
            assert_eq!(run.status(), Status::Written);
            assert!(run.output.as_ref().is_some_and(|p| p.is_file()));
            let why = run.why().unwrap();
            let stayed = format!("M.dss stayed in {}. {DELETE}", outside::shown(&copy));
            assert!(why.contains(&stayed) && !why.contains("F5"), "{why}");
        };
        whole(&left);
        drop(held);
        for _ in 0..2 {
            let (job, runs) = model.open();
            assert!(job.is_none());
            whole(&runs[0]);
            assert_eq!(fs::read_to_string(copy.join(DSS)).unwrap(), "plan 07\n");
            assert_eq!(fs::read_dir(model.notes()).unwrap().count(), 0, "{at}");
        }
    }
}

#[test]
fn a_late_file_that_arrives_after_all_is_not_left() {
    // The person's word was not noted to its end.
    let (model, _, held) = late("late, left and kept", &[DSS]);
    model.ended_at("leave", "written");
    drop(held);
    assert_arrived(&model);
    // It was with the project before the person said so.
    let (model, _, held) = late("late, left too late", &[DSS]);
    let run = model.list().remove(0);
    drop(held);
    model.open();
    let run = run.leave(&model.notes());
    model.assert_results(&[run], "p07", "plan 07\n");
}

/// One of two has been put there by hand before the person leaves them.
#[test]
fn only_what_is_missing_is_left() {
    let (model, copy, held) = late("late, one of two left", &[DSS, RESTART]);
    drop(held);
    fs::copy(copy.join(DSS), model.folder("p07").join(DSS)).unwrap();
    let run = model.list().remove(0).leave(&model.notes());
    assert_eq!(run.outcome(), Outcome::NotKept);
    let (why, lost) = (run.why().unwrap(), run.not_kept.as_ref().unwrap());
    assert!(why.contains(RESTART) && !why.contains(DSS), "{why}");
    assert!(lost.contains(RESTART) && !lost.contains(DSS), "{lost}");
}

/// The results of the next plan wait, and a file of the one before. Each is decided for itself, and what
/// was left stays there.
#[test]
fn a_late_file_and_results_of_another_plan_wait() {
    for first in ["p07", "p04"] {
        let model = Model::new(&format!("late, and results, first {first}"));
        model.go();
        let mut window = model.window("compute 07 04", "ended");
        let copy = model.copies().remove(0);
        let held = alone(&copy.join(RESTART));
        let place = model.folder("p04").join("M.p04.hdf");
        fs::create_dir(&place).unwrap();
        fs::write(model.0.join("release"), "").unwrap();
        window.wait().unwrap();
        let runs = model.list();
        assert_late(&model, &runs[0], &[RESTART]);
        assert!(runs[1].waits && runs[1].output.is_none());
        let run = runs.into_iter().find(|r| r.plan == first).unwrap();
        let run = run.leave(&model.notes());
        assert_eq!(run.outcome(), Outcome::NotKept, "{run:?}");
        let other = |n: usize| model.list()[n].outcome();
        assert_eq!(other((first == "p07").into()), Outcome::NotKeptYet);
        fs::remove_dir(&place).unwrap();
        drop(held);
        let (_, runs) = model.open();
        let ended = |r: &NativeRun| r.outcome() == Status::Written.into();
        let of = |plan: &str| runs.iter().find(|r| r.plan == plan).unwrap();
        for plan in ["p07", "p04"] {
            assert_eq!(ended(of(plan)), plan != first, "{runs:?}");
        }
        let stays = if first == "p07" { RESTART } else { "M.p04.hdf" };
        assert!(copy.join(stays).is_file(), "{first}");
        assert_eq!(fs::read_dir(model.notes()).unwrap().count(), 0);
    }
}

/// The results were moved before the window was ended. They don't wait for a text that nobody needs then.
#[test]
fn results_do_not_wait_for_the_text_of_the_plan() {
    for file in ["", DSS] {
        let model = finished_alone(&format!("text in use {file}-"));
        let copy = model.copies().remove(0);
        let late = (!file.is_empty()).then(|| alone(&copy.join(file)));
        model.ended_at("open", "results");
        assert!(model.folder("p07").join("M.p07.hdf").is_file());
        let text = alone(&copy.join("M.p07"));
        let (_, runs) = model.open();
        assert_eq!(model.records(), ["p07 written"], "{runs:?}");
        match late {
            None => model.assert_results(&runs, "p07", "plan 07\n"),
            Some(_) => assert_late(&model, &runs[0], &[DSS]),
        }
        assert!(runs[0].result_sha256.is_some() || runs[0].output.is_some());
        drop((text, late));
        assert_arrived(&model);
    }
}

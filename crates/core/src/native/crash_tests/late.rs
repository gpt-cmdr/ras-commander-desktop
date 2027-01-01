//! DSS and restart files that could not be moved with the results of their run. Nobody waits for them: the
//! copy stays, and the run names it.

use super::*;

const DSS: &str = "M.dss";
const RESTART: &str = "M.p07.02JAN2000 0000.rst";
const HDF: &str = "M.p07.hdf";

fn text(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn run<'a>(runs: &'a [NativeRun], plan: &str) -> &'a NativeRun {
    runs.iter().find(|r| r.plan == plan).unwrap()
}

/// The results are there, the copy is named, and so are these of its files and no others.
fn assert_left(copy: &Path, run: &NativeRun, files: &[&str]) {
    assert_eq!(run.outcome(), Outcome::NotKept, "{run:?}");
    assert!(run.output.as_ref().is_some_and(|p| p.is_file()), "{run:?}");
    assert!(!run.waits && !run.unresolved(), "{run:?}");
    let told = run.not_kept.as_ref().unwrap();
    for file in [DSS, RESTART] {
        assert_eq!(told.contains(file), files.contains(&file), "{told}");
    }
    assert!(told.ends_with(&outside::shown(copy)), "{told}");
}

/// Plan p07 is done, and these of its files could not be moved.
fn left(name: &str, files: &[&str]) -> (Model, PathBuf, Vec<fs::File>) {
    let model = finished_alone(name);
    let copy = model.copies().remove(0);
    let held = files.iter().map(|f| alone(&copy.join(f))).collect();
    let (job, runs) = model.open();
    assert!(job.is_none());
    assert_left(&copy, &runs[0], files);
    (model, copy, held)
}

/// Plans p07 and p04 are done. These files of the first could not be moved.
fn two(name: &str, files: &[&str]) -> (Model, PathBuf) {
    let model = Model::new(name);
    model.go();
    let mut window = model.window("compute 07 04", "ended");
    let copy = model.copies().remove(0);
    // The second plan writes to the same DSS file. Keep it waiting until the file is free.
    let gate = model.0.join("before 04");
    fs::create_dir(&gate).unwrap();
    let held: Vec<_> = files.iter().map(|f| alone(&copy.join(f))).collect();
    fs::write(model.0.join("release"), "").unwrap();
    let warning = model.folder("p07").join("not kept.txt");
    wait("the warning", || warning.exists());
    drop(held);
    fs::write(gate.join("go"), "").unwrap();
    window.wait().unwrap();
    (model, copy)
}

/// Plan p04 is done without this file, which nobody holds any more, and HEC-RAS is at p07.
fn before_p07(name: &str, file: &str) -> (Model, PathBuf, Child) {
    let model = Model::new(name);
    let window = model.window("compute 04 07", "ended");
    let copy = model.copies().remove(0);
    let held = alone(&copy.join(file));
    fs::write(model.0.join("release"), "").unwrap();
    let warning = model.folder("p04").join("not kept.txt");
    wait("the warning", || warning.exists());
    wait("p07", || model.0.join("hec-ras.pid").exists());
    drop(held);
    (model, copy, window)
}

/// What main's version leaves of two plans when the restart file of the first is held to the end.
fn of_main(name: &str, other: &str) -> (Model, PathBuf) {
    let model = Model::new(name);
    model.go();
    model.ended_at(&format!("compute 07 {other}"), "clearing");
    let copy = model.copies().remove(0);
    assert_eq!(text(&copy.join(RESTART)), "07");
    change(&model.note(), |job| {
        job["extras"].as_object_mut().unwrap().remove("began");
    });
    let folder = model.folder("p07");
    fs::remove_file(folder.join(RESTART)).unwrap();
    let why = "The process cannot access the file. (os error 32)";
    fs::write(folder.join("not kept.txt"), format!("{RESTART} ({why})\n")).unwrap();
    (model, copy)
}

fn no_note(model: &Model) {
    assert_eq!(fs::read_dir(model.notes()).unwrap().count(), 0);
}

#[test]
fn a_file_in_use_is_named_and_stays() {
    let (model, copy, held) = left("left, in use", &[DSS, RESTART]);
    let told = model.list()[0].not_kept.clone().unwrap();
    let first = told.lines().next().unwrap();
    assert_eq!(
        first,
        "M.dss could not be kept: another program has it open."
    );
    no_note(&model);
    drop(held);
    // That is final. Nothing is tried again, and no question comes of it.
    for _ in 0..2 {
        let (_, runs) = model.open();
        assert_left(&copy, &runs[0], &[DSS, RESTART]);
        assert_eq!(text(&copy.join(DSS)), "plan 07\n");
        assert_eq!(text(&copy.join(RESTART)), "07");
    }
    // The person has copied what they need and deletes the folder.
    fs::remove_dir_all(&copy).unwrap();
    assert!(model.open().1[0].output.is_some());
}

/// HEC-RAS goes on meanwhile. What a run says is in the copy is not taken out with a later plan.
#[test]
fn the_next_plan_takes_nothing_away() {
    for file in [DSS, RESTART] {
        let name = format!("left, next plan {file} {}", std::process::id());
        let (model, copy) = two(&name, &[file]);
        assert_eq!(model.records(), ["p07 written", "p04 written"]);
        let runs = model.list();
        assert_left(&copy, run(&runs, "p07"), &[file]);
        model.assert_results(&runs, "p04", "plan 07\nplan 04\n");
        assert!(copy.join(file).is_file());
        no_note(&model);
    }
}

/// The note of the job can be read but not replaced, so it goes on saying that the plan has not ended.
#[test]
fn a_note_that_cannot_be_saved_does_not_cost_the_file() {
    let model = finished_alone("left, and the note is held");
    let copy = model.copies().remove(0);
    let held = (for_reading(&model.note()), alone(&copy.join(DSS)));
    assert_left(&copy, &model.open().1[0], &[DSS]);
    drop(held);
    for _ in 0..2 {
        let (_, runs) = model.open();
        assert_eq!(text(&copy.join(DSS)), "plan 07\n");
        assert_left(&copy, &runs[0], &[DSS]);
    }
    no_note(&model);
}

/// The window was ended after the results were moved, and then somebody wrote into the file.
#[test]
fn a_file_that_was_rewritten_after_a_crash_is_not_published() {
    for now in ["70", "0707"] {
        let model = finished_alone(&format!("left, and rewritten {now}"));
        let copy = model.copies().remove(0);
        let held = alone(&copy.join(RESTART));
        model.ended_at("open", "results");
        drop(held);
        let later = fs::metadata(copy.join(RESTART))
            .unwrap()
            .modified()
            .unwrap();
        fs::write(copy.join(RESTART), now).unwrap();
        let file = fs::File::options().write(true).open(copy.join(RESTART));
        let later = later + Duration::from_secs(5);
        file.unwrap().set_modified(later).unwrap();
        let (_, runs) = model.open();
        assert_eq!(text(&copy.join(RESTART)), now);
        for name in [RESTART.to_owned(), format!("2-{RESTART}")] {
            assert!(!model.folder("p07").join(name).exists(), "{runs:?}");
        }
        assert_left(&copy, &runs[0], &[RESTART]);
    }
}

/// The window was ended while the first file was copied, and then somebody wrote into that. Only a part of it
/// is there, which can still be empty.
#[test]
fn a_part_says_that_moving_had_begun() {
    for part in ["", "plan 07\nPP"] {
        let model = finished_alone(&format!("left, a part of {}", part.len()));
        let copy = model.copies().remove(0);
        let folder = model.folder("p07");
        fs::write(folder.join("M.part"), part).unwrap();
        fs::write(copy.join(DSS), "other program\n").unwrap();
        for _ in 0..2 {
            let (_, runs) = model.open();
            assert_eq!(text(&copy.join(DSS)), "other program\n");
            assert!(!folder.join(DSS).exists() && !folder.join("M.part").exists());
            assert_left(&copy, &runs[0], &[]);
        }
    }
}

/// The DSS file has the name that a part has otherwise.
#[test]
fn a_file_that_was_just_moved_is_not_taken_for_a_part() {
    let model = Model::new("left, named like a part");
    let plan = model.0.join("model").join("M.p07");
    fs::write(&plan, text(&plan).replace(DSS, "Out.part")).unwrap();
    model.go();
    let mut window = model.window("compute 07", "results");
    fs::write(model.0.join("release"), "").unwrap();
    window.wait().unwrap();
    model.open();
    assert_eq!(model.records(), ["p07 written"]);
    assert_eq!(text(&model.folder("p07").join("Out.part")), "plan 07\n");
    model.assert_clean("named like a part");
}

/// A virus scanner reads the part of a file before that gets its name.
#[test]
fn a_part_that_is_read_for_a_moment_stops_nothing() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let model = Model::new("left, a part is read");
    let mut window = model.window("compute 04 07", "part of M.b04");
    let part = model.folder("p04").join("M.part");
    let reads = fs::File::options().read(true).share_mode(3).open(part);
    fs::write(model.0.join("release"), "").unwrap();
    std::thread::sleep(Duration::from_millis(550));
    drop(reads.unwrap());
    model.go();
    window.wait().unwrap();
    assert_eq!(model.records(), ["p07 written", "p04 written"]);
    let runs = model.list();
    model.assert_results(&runs, "p04", "plan 04\n");
    model.assert_results(&runs, "p07", "plan 04\nplan 07\n");
    model.assert_clean("a part is read");
}

/// The window was ended between two files. What is still in the copy stays there.
#[test]
fn what_was_begun_before_a_crash_is_not_gone_on_with() {
    let model = finished_alone("left, between two files");
    let copy = model.copies().remove(0);
    let folder = model.folder("p07");
    fs::rename(copy.join(DSS), folder.join(DSS)).unwrap();
    let (_, runs) = model.open();
    assert_eq!(text(&folder.join(DSS)), "plan 07\n");
    assert_eq!(text(&copy.join(RESTART)), "07");
    assert_left(&copy, &runs[0], &[]);
}

/// The record of the plan that succeeded can't be read for a moment, and the other one has failed.
#[test]
fn a_record_that_cannot_be_read_does_not_cost_the_file() {
    let (model, copy) = of_main("left, and the record is held", "05");
    assert_eq!(model.records(), ["p07 written", "p05 failed"]);
    let held = alone(&model.folder("p07").join("run.json"));
    model.open();
    drop(held);
    for _ in 0..2 {
        let (_, runs) = model.open();
        assert_eq!(text(&copy.join(RESTART)), "07");
        let told = run(&runs, "p05").not_kept.as_ref().unwrap();
        assert!(told.ends_with(&outside::shown(&copy)), "{told}");
        assert!(!told.contains(RESTART), "{told}");
        assert_eq!(run(&runs, "p05").outcome(), Status::Failed.into());
        assert_eq!(run(&runs, "p07").outcome(), Outcome::NotKept);
    }
    no_note(&model);
}

/// What the script said can be opened but not read. So nobody knows how the plan is, and all stays as it is.
#[test]
fn words_that_cannot_be_read_do_not_cost_the_file() {
    // In the window that gave the order, and in the next one.
    for next in [false, true] {
        let model = Model::new(&format!("left, and the words are held {next}"));
        let mut window = model.window("compute 07", "working");
        model.go();
        let words = fs::File::open(model.said("ended")).unwrap();
        wait("the script", || !runs_on(&model.script()));
        words.lock().unwrap();
        if next {
            window.kill().unwrap();
            window.wait().unwrap();
            model.open();
        } else {
            fs::write(model.0.join("release"), "").unwrap();
            window.wait().unwrap();
        }
        assert_eq!(model.records(), ["p07 running"]);
        assert_eq!(text(&model.copies()[0].join(DSS)), "plan 07\n");
        drop(words);
        model.assert_results(&model.open().1, "p07", "plan 07\n");
        model.assert_clean("words");
    }
}

/// The same when the run has named the file already, and only clearing up is left.
#[test]
fn words_that_cannot_be_read_at_the_end_do_not_cost_the_file() {
    let model = finished_alone("left, and the words are held at the end");
    let copy = model.copies().remove(0);
    let held = alone(&copy.join(DSS));
    let mut window = model.window("open", "clearing");
    drop(held);
    assert_left(&copy, &model.list()[0], &[DSS]);
    let words = fs::File::open(model.said("ended")).unwrap();
    words.lock().unwrap();
    fs::write(model.0.join("release"), "").unwrap();
    window.wait().unwrap();
    drop(words);
    for _ in 0..2 {
        assert_left(&copy, &model.open().1[0], &[DSS]);
        assert_eq!(text(&copy.join(DSS)), "plan 07\n");
    }
    no_note(&model);
}

/// The first plan's restart file is written to its end only while HEC-RAS is at the next plan.
#[test]
fn a_restart_file_is_not_put_beside_another_plan() {
    let restart = "M.p04.02JAN2000 0000.rst";
    let (model, copy, mut window) = before_p07("left, and written on", restart);
    fs::write(copy.join(restart), "04 done").unwrap();
    model.go();
    window.wait().unwrap();
    for _ in 0..2 {
        let (_, runs) = model.open();
        model.assert_results(&runs, "p07", "plan 04\nplan 07\n");
        let told = run(&runs, "p04").not_kept.as_ref().unwrap();
        assert!(told.contains(restart) && told.ends_with(&outside::shown(&copy)));
        assert_eq!(text(&copy.join(restart)), "04 done");
    }
}

/// The restart file of the first plan is with it already and is written once more, in one case with what the
/// other plan's has in it.
#[test]
fn a_restart_file_that_is_written_again_stays_with_its_plan() {
    for now in ["07", "70", "04"] {
        let model = Model::new(&format!("left, and written again {now}"));
        model.go();
        let mut window = model.window("compute 07 04", "taken");
        let copy = model.copies().remove(0);
        fs::write(copy.join(RESTART), now).unwrap();
        fs::write(model.0.join("release"), "").unwrap();
        window.wait().unwrap();
        let (_, runs) = model.open();
        model.assert_results(&runs, "p07", "plan 07\n");
        assert_eq!(text(&run(&runs, "p07").folder.join(RESTART)), "07");
        assert!(!run(&runs, "p04").folder.join(RESTART).exists());
        if now == "07" {
            model.assert_results(&runs, "p04", "plan 07\nplan 04\n");
            model.assert_clean("the same again");
        } else {
            assert_eq!(text(&copy.join(RESTART)), now);
            assert_left(&copy, run(&runs, "p04"), &[]);
        }
    }
}

/// Somebody writes into a file while it is compared with the one in the run's folder.
#[test]
fn a_file_that_changes_while_it_is_compared_keeps_the_copy() {
    let model = Model::new("left, and changed meanwhile");
    model.go();
    let mut window = model.window("compute 07 04", "compared");
    let copy = model.copies().remove(0);
    fs::write(copy.join(RESTART), "70").unwrap();
    fs::write(model.0.join("release"), "").unwrap();
    window.wait().unwrap();
    assert_eq!(text(&copy.join(RESTART)), "70");
    assert_left(&copy, run(&model.list(), "p04"), &[]);
}

/// The warning of an earlier version says whose file it is.
#[test]
fn a_file_is_not_named_with_another_plan() {
    let (model, copy) = of_main("left, and whose it is", "04");
    for _ in 0..2 {
        let (_, runs) = model.open();
        assert_eq!(text(&copy.join(RESTART)), "07");
        assert_left(&copy, run(&runs, "p07"), &[RESTART]);
        model.assert_results(&runs, "p04", "plan 07\nplan 04\n");
    }
    no_note(&model);
}

/// Nothing says what was in the copy at the beginning, or a file is another one by now than the run has.
#[test]
fn a_copy_goes_only_on_proof() {
    for what in ["no list", "another one", "gone"] {
        let model = Model::new(&format!("left, {what}"));
        model.go();
        model.ended_at("compute 07 04", "clearing");
        let copy = model.copies().remove(0);
        match what {
            "no list" => change(&model.note(), |job| {
                job["extras"].as_object_mut().unwrap().remove("began");
            }),
            "another one" => fs::write(copy.join(RESTART), "70").unwrap(),
            _ => fs::remove_dir_all(&copy).unwrap(),
        }
        let (_, runs) = model.open();
        model.assert_results(&runs, "p07", "plan 07\n");
        no_note(&model);
        if what == "gone" {
            model.assert_results(&runs, "p04", "plan 07\nplan 04\n");
            continue;
        }
        assert!(copy.join(RESTART).is_file());
        // Nobody knows whose it is.
        assert_left(&copy, run(&runs, "p04"), &[]);
    }
}

/// HEC-RAS opens DSS files that it only reads, and they have another time then.
#[test]
fn a_file_that_hec_ras_only_read_keeps_no_copy() {
    let model = Model::new("left, only read");
    fs::write(model.0.join("model").join("rain.dss"), "rain").unwrap();
    model.go();
    model.ended_at("compute 07", "ended");
    wait("the script", || !runs_on(&model.script()));
    let rain = fs::File::options()
        .write(true)
        .open(model.copies()[0].join("rain.dss"));
    let later = SystemTime::now() + Duration::from_secs(5);
    rain.unwrap().set_modified(later).unwrap();
    model.assert_results(&model.open().1, "p07", "plan 07\n");
    model.assert_clean("only read");
}

/// The owner's geometry, which a name in the copy or in the run's folder is a hard link to.
fn linked(model: &Model, link: &Path) -> PathBuf {
    let own = model.0.join("model").join("M.g02");
    fs::hard_link(&own, link).unwrap();
    own
}

/// Plan p07 is copied out, as p04 comes after it, and one of its files has such a name before.
fn copied_beside_a_link(at: &str, link: impl Fn(&Path, &Path) -> PathBuf) {
    let model = Model::new(&format!("left, hard link for {at}"));
    model.go();
    let mut window = model.window("compute 07 04", "ended");
    let own = linked(&model, &link(&model.copies()[0], &model.folder("p07")));
    fs::write(model.0.join("release"), "").unwrap();
    window.wait().unwrap();
    assert_eq!(text(&own), "Geom Title=G\n");
    model.assert_results(&model.list(), "p07", "plan 07\n");
}

#[test]
fn a_hard_link_for_a_part() {
    copied_beside_a_link("a part", |copy, _| copy.join("M.dss.part"));
}

/// It also looks as if a window had been ended while it copied, so the DSS file stays.
#[test]
fn a_hard_link_for_a_part_in_the_run() {
    let model = finished_alone("left, hard link for a part in the run");
    let own = linked(&model, &model.folder("p07").join("M.part"));
    let (_, runs) = model.open();
    assert_eq!(text(&own), "Geom Title=G\n");
    assert_left(&model.copies()[0], &runs[0], &[]);
}

#[test]
fn a_hard_link_for_the_messages() {
    copied_beside_a_link("messages", |_, run| run.join("messages of HEC-RAS.txt"));
}

#[test]
fn a_hard_link_for_the_warning() {
    let model = finished_alone("left, hard link for the warning");
    let copy = model.copies().remove(0);
    let warning = model.folder("p07").join("not kept.txt");
    let own = linked(&model, &warning);
    let held = alone(&copy.join(DSS));
    for _ in 0..2 {
        model.open();
        assert_eq!(text(&own), "Geom Title=G\n");
    }
    drop(held);
    assert!(text(&warning).contains(&outside::shown(&copy)));
    assert_eq!(text(&copy.join(DSS)), "plan 07\n");
}

#[test]
fn a_hard_link_for_the_tables() {
    let model = terrain_model("left, hard link for the tables");
    model.go();
    model.ended_at("geometry 07", "ended");
    wait("the script", || !runs_on(&model.script()));
    let own = linked(&model, &model.copies()[0].join("M.g02.hdf.part"));
    model.open();
    assert_eq!(model.records(), ["p07 written"]);
    assert_eq!(text(&own), "Geom Title=G\n");
}

#[test]
fn a_warning_that_cannot_be_read_is_no_proof() {
    let (model, copy, held) = left("left, and the warning is held", &[DSS]);
    drop(held);
    let warning = alone(&model.folder("p07").join("not kept.txt"));
    for _ in 0..2 {
        let (_, runs) = model.open();
        assert_eq!(runs[0].outcome(), Outcome::NotKept, "{runs:?}");
        let told = runs[0].not_kept.as_ref().unwrap();
        assert!(told.contains("can't be read now"), "{told}");
        assert_eq!(text(&copy.join(DSS)), "plan 07\n");
    }
    drop(warning);
    assert_left(&copy, &model.open().1[0], &[DSS]);
}

/// The next plan writes into the file that the first could not get. What the warning says can't be read then,
/// so it can name the copy.
#[test]
fn a_warning_that_cannot_be_read_stays_right() {
    let (model, copy, mut window) = before_p07("left, and the first warning is held", DSS);
    let warning = alone(&model.folder("p04").join("not kept.txt"));
    model.go();
    window.wait().unwrap();
    drop(warning);
    for _ in 0..2 {
        let (_, runs) = model.open();
        assert_left(&copy, run(&runs, "p04"), &[DSS]);
        model.assert_results(&runs, "p07", "plan 04\nplan 07\n");
        assert_eq!(text(&copy.join(DSS)), "plan 04\nplan 07\n");
    }
    no_note(&model);
}

/// The results are only in the copy then, so nothing may say that it can be deleted.
#[test]
fn nobody_is_told_to_delete_results_that_wait() {
    let model = finished_alone("left, and the results wait");
    let copy = model.copies().remove(0);
    let held = [DSS, "M.b07"].map(|f| alone(&copy.join(f)));
    let (_, runs) = model.open();
    assert_eq!(runs[0].outcome(), Outcome::NotKeptYet, "{runs:?}");
    assert!(runs[0].why().unwrap().contains(HDF));
    assert_eq!(runs[0].not_kept, None);
    drop(held);
    let (_, runs) = model.open();
    assert_left(&copy, &runs[0], &[DSS]);
    // Another plan can still need the folder.
    let told = runs[0].not_kept.as_ref().unwrap();
    assert!(
        told.contains("when no plan is running or waiting"),
        "{told}"
    );
}

/// The file is free by then, or a person has put it there, and only the warning is held.
#[test]
fn a_warning_that_cannot_be_replaced_stays_true() {
    for by_hand in [false, true] {
        let model = finished_alone(&format!("left, an old warning, {by_hand}"));
        let copy = model.copies().remove(0);
        let held = alone(&copy.join(DSS));
        model.ended_at("open", "results");
        drop(held);
        let folder = model.folder("p07");
        if by_hand {
            fs::copy(copy.join(DSS), folder.join(DSS)).unwrap();
        }
        let warning = for_reading(&folder.join("not kept.txt"));
        for _ in 0..2 {
            let (_, runs) = model.open();
            assert_left(&copy, &runs[0], &[DSS]);
            assert_eq!(text(&copy.join(DSS)), "plan 07\n");
            no_note(&model);
        }
        drop(warning);
    }
}

/// Something has the name of the warning. The copy stays, and a run says so as soon as it can.
#[test]
fn a_warning_that_cannot_be_written_comes_later() {
    let model = finished_alone("left, and no warning");
    let copy = model.copies().remove(0);
    let warning = model.folder("p07").join("not kept.txt");
    fs::create_dir(&warning).unwrap();
    let (_, runs) = model.open();
    assert_eq!(runs[0].outcome(), Outcome::NotKept, "{runs:?}");
    assert_eq!(text(&copy.join(DSS)), "plan 07\n");
    fs::remove_dir(&warning).unwrap();
    assert_left(&copy, &model.open().1[0], &[]);
    no_note(&model);
}

/// The results were moved before the window was ended. They don't wait for a text that nobody needs then.
#[test]
fn results_do_not_wait_for_the_text_of_the_plan() {
    for file in ["", DSS] {
        let model = finished_alone(&format!("text in use {file}-"));
        let copy = model.copies().remove(0);
        let held = (!file.is_empty()).then(|| alone(&copy.join(file)));
        model.ended_at("open", "results");
        assert!(model.folder("p07").join(HDF).is_file());
        let plan = alone(&copy.join("M.p07"));
        let (_, runs) = model.open();
        assert_eq!(model.records(), ["p07 written"], "{runs:?}");
        match held {
            None => model.assert_results(&runs, "p07", "plan 07\n"),
            Some(_) => assert_left(&copy, &runs[0], &[DSS]),
        }
        drop((plan, held));
        if file.is_empty() {
            model.open();
            model.assert_clean("text in use");
        }
    }
}

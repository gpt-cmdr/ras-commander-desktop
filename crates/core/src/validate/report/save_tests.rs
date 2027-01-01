use super::*;
use std::cell::RefCell;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

type Hold = Box<dyn Fn(&str)>;
thread_local! {
    static HOLD: RefCell<Option<Hold>> = const { RefCell::new(None) };
}

pub(super) fn pause(step: &str) {
    HOLD.with_borrow(|hold| {
        if let Some(hold) = hold {
            hold(step);
        }
    });
}

const STEPS: [&str; 2] = ["written", "looked"];

impl Target {
    /// Saves without a stop and without anything left behind.
    fn put_there(&self, html: &str) -> Result<(), String> {
        let left = self.save(html, &AtomicBool::new(false))?;
        assert_eq!(left.as_deref(), Some(""));
        Ok(())
    }
}

const NOT_IT: &str = "report.html is there already, and it isn't the file that you chose to replace. Choose another name.";

struct Spot(PathBuf);

impl Spot {
    fn new(name: &str) -> Self {
        let dir = format!("ras-gui-report-{name}-{}", std::process::id());
        let dir = std::env::temp_dir().join(dir);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("report.html")
    }

    /// The file dialog has just given this name.
    fn chosen(&self) -> Target {
        let file = self.file();
        let old = there(&file);
        Target::new(file, old)
    }

    /// Everything in the folder with what is in it.
    fn all(&self) -> Vec<(String, String)> {
        let text = |e: fs::DirEntry| {
            let text = fs::read_to_string(e.path()).unwrap_or_default();
            (e.file_name().into_string().unwrap(), text)
        };
        let all = fs::read_dir(&self.0).unwrap().flatten().map(text);
        let mut all: Vec<_> = all.collect();
        all.sort();
        all
    }

    fn only(&self, text: &str) {
        assert_eq!(self.all(), [("report.html".to_owned(), text.to_owned())]);
    }
}

impl Drop for Spot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A saver of another window, which stops at a step until it is let go.
struct Saver {
    there: Receiver<()>,
    go: Sender<()>,
    job: JoinHandle<Result<(), String>>,
}

impl Saver {
    fn new(target: Target, text: &'static str, step: &'static str) -> Self {
        let (at, there) = channel();
        let (go, gone) = channel();
        let job = std::thread::spawn(move || {
            let hold = move |now: &str| {
                if now == step {
                    at.send(()).unwrap();
                    gone.recv().unwrap();
                }
            };
            HOLD.set(Some(Box::new(hold)));
            target.put_there(text)
        });
        Self { there, go, job }
    }

    fn stopped(target: Target, text: &'static str, step: &'static str) -> Self {
        let saver = Self::new(target, text, step);
        saver.there.recv().unwrap();
        saver
    }

    fn end(self) -> Result<(), String> {
        let _ = self.go.send(());
        self.job.join().unwrap()
    }
}

#[test]
fn a_page_is_replaced_only_if_the_person_agreed_to_it() {
    let dir = Spot::new("replace");
    dir.chosen().put_there("one").unwrap();
    dir.only("one");
    let why = Target::new(dir.file(), None).put_there("two").unwrap_err();
    assert_eq!(why, "report.html is there already. Choose another name.");
    dir.only("one");
    dir.chosen().put_there("three").unwrap();
    dir.only("three");
    // One that is gone when it is its turn leaves a free name.
    let target = dir.chosen();
    fs::remove_file(dir.file()).unwrap();
    target.put_there("four").unwrap();
    dir.only("four");
}

#[test]
fn a_page_that_comes_after_the_dialog_stays() {
    let dir = Spot::new("comes");
    let target = dir.chosen();
    fs::write(dir.file(), "somebody's").unwrap();
    let taken = "report.html is there already. Choose another name.";
    assert_eq!(target.put_there("new").unwrap_err(), taken);
    dir.only("somebody's");
    for step in STEPS {
        fs::remove_file(dir.file()).unwrap();
        let saver = Saver::stopped(dir.chosen(), "new", step);
        fs::write(dir.file(), "somebody's").unwrap();
        assert_eq!(saver.end().unwrap_err(), taken, "{step}");
        dir.only("somebody's");
    }
    // The one to be replaced goes away, and another one comes.
    for step in STEPS {
        let target = dir.chosen();
        fs::remove_file(dir.file()).unwrap();
        let saver = Saver::stopped(target, "new", step);
        fs::write(dir.file(), "another").unwrap();
        saver.end().unwrap_err();
        dir.only("another");
    }
}

#[test]
fn a_page_that_is_no_longer_the_one_that_was_chosen_stays() {
    let dir = Spot::new("other");
    let date = |file: &Path| fs::metadata(file).unwrap().modified().unwrap();
    let set = |file: &Path, date| {
        let file = File::options().write(true).open(file).unwrap();
        file.set_modified(date).unwrap();
    };
    let changes: [(&str, &dyn Fn()); 3] = [
        ("size", &|| {
            let old = date(&dir.file());
            fs::write(dir.file(), "longer").unwrap();
            set(&dir.file(), old);
        }),
        ("time", &|| {
            let old = date(&dir.file());
            fs::write(dir.file(), "abc").unwrap();
            set(&dir.file(), old + Duration::from_secs(1));
        }),
        // Another file with the same size and time.
        ("file", &|| {
            let old = date(&dir.file());
            let other = dir.0.join("other");
            fs::write(&other, "abc").unwrap();
            set(&other, old);
            fs::rename(other, dir.file()).unwrap();
        }),
    ];
    for (what, change) in changes {
        for step in ["", "written", "looked"] {
            fs::write(dir.file(), "old").unwrap();
            let target = dir.chosen();
            let why = if step.is_empty() {
                change();
                target.put_there("new")
            } else {
                let saver = Saver::stopped(target, "new", step);
                change();
                saver.end()
            };
            assert_eq!(why.unwrap_err(), NOT_IT, "{what} {step}");
            dir.only(if what == "size" { "longer" } else { "abc" });
        }
    }
}

#[test]
fn of_two_windows_with_one_new_name_one_wins_whole() {
    for step in STEPS {
        let dir = Spot::new(&format!("two-{step}"));
        let (first, second) = (dir.chosen(), dir.chosen());
        let first = Saver::stopped(first, "first", step);
        second.put_there("second").unwrap();
        let why = first.end().unwrap_err();
        assert_eq!(why, "report.html is there already. Choose another name.");
        dir.only("second");
    }
}

#[test]
fn of_two_windows_that_replace_one_page_one_wins_whole() {
    for step in STEPS {
        let dir = Spot::new(&format!("both-{step}"));
        fs::write(dir.file(), "old").unwrap();
        let (first, second) = (dir.chosen(), dir.chosen());
        let first = Saver::stopped(first, "first", step);
        second.put_there("second").unwrap();
        assert_eq!(first.end().unwrap_err(), NOT_IT);
        dir.only("second");
    }
}

/// While the old page is out of the way, somebody else can take its name. Nothing of that is lost.
#[test]
fn a_page_that_comes_while_the_old_one_is_away_stays_and_so_does_the_old_one() {
    let dir = Spot::new("between");
    fs::write(dir.file(), "old").unwrap();
    let (first, second) = (dir.chosen(), dir.chosen());
    let first = Saver::stopped(first, "first", "taken");
    second.put_there("second").unwrap();
    let why = first.end().unwrap_err();
    let all = dir.all();
    let [(kept, old), (page, new)] = &all[..] else {
        panic!("{all:?}");
    };
    assert!(kept.starts_with("replaced report ") && kept.ends_with(".tmp"));
    assert_eq!(old, "old");
    assert_eq!((page.as_str(), new.as_str()), ("report.html", "second"));
    assert_eq!(
        why,
        format!(
            "report.html is there already. Choose another name. The file that was there is kept as {kept}."
        )
    );
}

#[test]
fn no_other_file_in_the_folder_is_touched() {
    let dir = Spot::new("others");
    fs::write(dir.file(), "old").unwrap();
    // The first of them was once a lock of this program.
    let others = [
        "RAS Commander Desktop is saving here.tmp",
        "replaced report 00000000.tmp",
        "unfinished report 00000000.tmp",
    ];
    for other in others {
        fs::write(dir.0.join(other), "other data").unwrap();
    }
    dir.chosen().put_there("new").unwrap();
    let all = dir.all();
    assert_eq!(all.len(), 4);
    for other in others {
        assert!(all.contains(&(other.into(), "other data".into())));
    }
    assert_eq!(fs::read_to_string(dir.file()).unwrap(), "new");
}

#[test]
fn a_stop_counts_until_the_old_page_is_taken() {
    for (step, text) in [("written", "old"), ("looked", "old"), ("taken", "new")] {
        for old in [true, false] {
            let dir = Spot::new(&format!("stop-{step}-{old}"));
            if old {
                fs::write(dir.file(), "old").unwrap();
            }
            let stop = std::sync::Arc::new(AtomicBool::new(false));
            let now = stop.clone();
            HOLD.set(Some(Box::new(move |at| {
                now.fetch_or(at == step, Ordering::Relaxed);
            })));
            let left = dir.chosen().save("new", &stop).unwrap();
            HOLD.set(None);
            assert_eq!(left.is_some(), text == "new", "{step}");
            if old || text == "new" {
                dir.only(text);
            } else {
                assert!(dir.all().is_empty());
            }
        }
    }
}

/// A check for viruses or an index reads the new file. Windows then lets nobody move or remove it.
#[cfg(windows)]
#[test]
fn a_file_that_is_read_meanwhile_is_waited_for_or_named() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let dir = Spot::new("read");
    let of = |start: &str| {
        let all = dir.all().into_iter().map(|f| f.0);
        all.into_iter().find(|f| f.starts_with(start)).unwrap()
    };
    let hold = |name: &str| {
        let mut held = File::options();
        let held = held.read(true).share_mode(1);
        held.open(dir.0.join(name)).unwrap()
    };
    // For a moment, which nobody notices.
    fs::write(dir.file(), "old").unwrap();
    let saver = Saver::stopped(dir.chosen(), "new", "looked");
    let held = hold(&of("unfinished report "));
    saver.go.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!saver.job.is_finished());
    drop(held);
    saver.job.join().unwrap().unwrap();
    dir.only("new");
    // Too long: the old page is back, and the person is told what is left.
    let saver = Saver::stopped(dir.chosen(), "third", "looked");
    let name = of("unfinished report ");
    let held = hold(&name);
    let why = saver.end().unwrap_err();
    assert!(
        why.starts_with("The report wasn't saved. ")
            && why.ends_with(&format!(
                ". {name} is left in the folder. You can delete it."
            )),
        "{why}"
    );
    drop(held);
    fs::remove_file(dir.0.join(name)).unwrap();
    dir.only("new");
    // The same of a page that may not be replaced, and of one that was.
    let saver = Saver::stopped(dir.chosen(), "fourth", "written");
    let name = of("unfinished report ");
    let held = hold(&name);
    fs::write(dir.file(), "another").unwrap();
    let why = saver.end().unwrap_err();
    assert_eq!(
        why,
        format!("{NOT_IT} {name} is left in the folder. You can delete it.")
    );
    drop(held);
    fs::remove_file(dir.0.join(name)).unwrap();
    dir.only("another");
    let (stop, held) = (AtomicBool::new(false), std::rc::Rc::new(RefCell::new(None)));
    let (place, keep) = (dir.0.clone(), held.clone());
    HOLD.set(Some(Box::new(move |at| {
        if at == "placed" {
            let old = fs::read_dir(&place).unwrap().flatten().map(|e| e.path());
            let old = old
                .into_iter()
                .find(|p| p.extension() != Some("html".as_ref()));
            let mut file = File::options();
            *keep.borrow_mut() = Some(file.read(true).share_mode(1).open(old.unwrap()).unwrap());
        }
    })));
    let left = dir.chosen().save("fifth", &stop).unwrap().unwrap();
    HOLD.set(None);
    let name = of("replaced report ");
    assert_eq!(
        left,
        format!(" {name} is left in the folder. You can delete it.")
    );
    assert_eq!(fs::read_to_string(dir.file()).unwrap(), "fifth");
    drop(held);
}

/// The process that the next test ends. It does nothing by itself.
#[test]
fn a_saver_in_a_process_of_its_own() {
    let (Some(dir), Ok(step)) = (
        std::env::var_os("REPORT_SAVER"),
        std::env::var("REPORT_STOPS"),
    ) else {
        return;
    };
    let dir = std::mem::ManuallyDrop::new(Spot(dir.into()));
    let ready = dir.0.with_extension("ready");
    HOLD.set(Some(Box::new(move |now| {
        if now == step {
            fs::write(&ready, now).unwrap();
            std::thread::sleep(Duration::from_secs(60));
        }
    })));
    let _ = dir.chosen().put_there("new");
}

#[test]
fn a_forced_end_leaves_the_old_page_whole_and_what_is_left_says_what_it_is() {
    let (page, new, old) = ("report.html", "unfinished report ", "replaced report ");
    let cases: [(_, _, &[(&str, &str)]); 5] = [
        (true, "written", &[(page, "old"), (new, "new")]),
        (true, "looked", &[(page, "old"), (new, "new")]),
        (true, "taken", &[(old, "old"), (new, "new")]),
        (true, "placed", &[(old, "old"), (page, "new")]),
        (false, "looked", &[(new, "new")]),
    ];
    // Side by side, because each of them starts a program.
    std::thread::scope(|all| {
        for (before, step, left) in cases {
            all.spawn(move || ended(before, step, left));
        }
    });
}

fn ended(old: bool, step: &str, left: &[(&str, &str)]) {
    let dir = Spot::new(&format!("end-{old}-{step}"));
    if old {
        fs::write(dir.file(), "old").unwrap();
    }
    let ready = dir.0.with_extension("ready");
    let _ = fs::remove_file(&ready);
    let test = "validate::report::save::tests::a_saver_in_a_process_of_its_own";
    let mut saver = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env("REPORT_SAVER", &dir.0)
        .env("REPORT_STOPS", step)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(40);
    while !ready.exists() {
        assert!(Instant::now() < end, "{step}");
        std::thread::sleep(Duration::from_millis(10));
    }
    saver.kill().unwrap();
    saver.wait().unwrap();
    fs::remove_file(ready).unwrap();
    let all = dir.all();
    assert_eq!(all.len(), left.len(), "{step}: {all:?}");
    for ((name, text), (start, wanted)) in all.iter().zip(left) {
        assert!(name.starts_with(start) && text == wanted, "{step}: {all:?}");
    }
    // Nothing of it is in the way of the next one.
    dir.chosen().put_there("next").unwrap();
    assert_eq!(fs::read_to_string(dir.file()).unwrap(), "next");
}

#[test]
fn long_names_work_or_are_refused_before_anything_is_written() {
    let dir = Spot::new("long");
    let name = |letters: usize| dir.0.join("x".repeat(letters - 5) + ".html");
    for letters in [250, 255] {
        let file = name(letters);
        Target::new(file.clone(), None).put_there("one").unwrap();
        Target::new(file.clone(), there(&file))
            .put_there("two")
            .unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "two");
        fs::remove_file(file).unwrap();
    }
    let too = "The name is too long. Choose a shorter one.";
    // The ending that a name gets counts too.
    for file in [name(256), dir.0.join("x".repeat(251))] {
        let target = Target::new(file, None);
        assert_eq!(target.free().unwrap_err(), too);
        assert_eq!(target.put_there("one").unwrap_err(), too);
    }
    assert!(dir.all().is_empty());
}

#[test]
fn model_files_are_never_written() {
    let dir = Spot::new("model");
    for name in ["M.prj", "M.p01.hdf", "M.g01", "M"] {
        let file = dir.0.join(name);
        fs::write(&file, "model").unwrap();
        // Even if somebody agreed to it.
        let target = Target::new(file.clone(), there(&file));
        target.put_there("new").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "model");
        let page = dir.0.join(format!("{name}.html"));
        assert_eq!(target.path(), page);
        target.put_there("again").unwrap_err();
        assert_eq!(fs::read_to_string(page).unwrap(), "new");
    }
}

#[test]
fn without_a_folder_or_with_a_full_drive_one_sentence_says_why() {
    let dir = Spot::new("gone");
    let target = Target::new(dir.0.join("gone/report.html"), None);
    let why = target.put_there("new").unwrap_err();
    assert!(
        why.starts_with("The report wasn't saved. ") && !why.contains("os error"),
        "{why}"
    );
    assert!(!why.contains("gone") && dir.all().is_empty(), "{why}");
    let why = target.said(io::ErrorKind::StorageFull.into());
    assert_eq!(why, "The report wasn't saved. The drive is full.");
    // A folder can have the name of a page.
    fs::create_dir(dir.file()).unwrap();
    dir.chosen().put_there("new").unwrap_err();
    assert_eq!(dir.all().len(), 1);
}

/// As a browser, Excel or a check for viruses hold a file.
#[cfg(windows)]
#[test]
fn a_page_that_another_program_holds_stays() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let dir = Spot::new("held");
    fs::write(dir.file(), "old").unwrap();
    // Nobody else may read it; may write it; may take it away.
    for share in [0, 1, 3] {
        let mut held = File::options();
        let held = held.read(true).share_mode(share).open(dir.file()).unwrap();
        let why = dir.chosen().put_there("new").unwrap_err();
        drop(held);
        assert_eq!(
            why,
            "The report wasn't saved: another program has report.html open. Close it there, or choose another name."
        );
        dir.only("old");
    }
}

#[cfg(windows)]
#[test]
fn what_another_program_still_writes_in_the_old_page_is_not_lost() {
    let dir = Spot::new("writer");
    fs::write(dir.file(), "old").unwrap();
    // It lets the file be moved and removed, and goes on writing wherever it is.
    let mut writer = File::options().append(true).open(dir.file()).unwrap();
    let saver = Saver::stopped(dir.chosen(), "new", "looked");
    saver.go.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    writer.write_all(b" and more").unwrap();
    writer.sync_all().unwrap();
    assert_eq!(
        saver.job.join().unwrap().unwrap_err(),
        "The report wasn't saved: another program has report.html open. Close it there, or choose another name."
    );
    dir.only("old and more");
    drop(writer);
    // Once it is in its other place nobody can begin to.
    let begins = std::rc::Rc::new(std::cell::Cell::new(0));
    let (folder, seen) = (dir.0.clone(), begins.clone());
    HOLD.set(Some(Box::new(move |now| {
        if let "taken" | "placed" = now {
            let files = fs::read_dir(&folder).unwrap().flatten();
            let old = files
                .map(|e| e.path())
                .find(|p| name(p).starts_with("replaced report "));
            let writer = File::options().append(true).open(old.unwrap());
            assert!(in_use(&writer.unwrap_err()), "{now}");
            seen.set(seen.get() + 1);
        }
    })));
    dir.chosen().put_there("new").unwrap();
    HOLD.set(None);
    assert_eq!(begins.get(), 2);
    dir.only("new");
}

#[cfg(windows)]
#[test]
fn a_page_that_may_not_be_written_stays() {
    let dir = Spot::new("read-only");
    fs::write(dir.file(), "old").unwrap();
    let set = |on: bool| {
        let mut may = dir.file().metadata().unwrap().permissions();
        may.set_readonly(on);
        fs::set_permissions(dir.file(), may).unwrap();
    };
    set(true);
    let why = dir.chosen().put_there("new").unwrap_err();
    set(false);
    assert!(
        why.starts_with("The report wasn't saved. Access was denied."),
        "{why}"
    );
    dir.only("old");
}

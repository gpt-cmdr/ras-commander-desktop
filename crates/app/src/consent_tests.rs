//! Agent access and the street map, which a click turns on and off for this start and the next ones.

use super::map_tests::{Asked, folder, started, started_in, ticked};
use super::tests::*;
use super::*;
use egui::Key as K;
use egui_kittest::{Harness, kittest::Queryable as _};
use ras_gui_core::commands::Command;
use ras_gui_core::consents::Consents;

const SIGN: &str = "Street map: on";
const OFF: &str = "Turn the street map off";
/// Both of them, the street map first.
const BOTH: (bool, bool) = (true, true);
const NONE: (bool, bool) = (false, false);

/// What a program that starts now reads: the settings from one folder and what was left on from another.
pub(super) fn settings_in(dir: &Path) -> Settings {
    let local = dir.join("local");
    Settings {
        consents: Some(Consents::new(&local, "PC", "user")),
        ..settings::load_from(Some(dir.join("choices")))
    }
}

/// What is on at the next start.
fn next(dir: &Path) -> (bool, bool) {
    let left = settings_in(dir).consents.unwrap().left().unwrap();
    (left.street_map, left.agent_access)
}

fn now(h: &Harness<'static, App>) -> (bool, bool) {
    let app = h.state();
    assert_eq!(h.query_by_label(SIGN).is_some(), app.map.streets);
    (app.map.streets, app.agent.server.is_some())
}

/// Clicks both switches where they are.
fn click(h: &mut Harness<'static, App>) {
    press(h, "Street map");
    h.state_mut().agent.shown = true;
    h.run_steps(3);
    press(h, "Allow an agent to use this window");
    h.state_mut().agent.shown = false;
    h.run_steps(2);
    // Nothing of this window asks for tiles any more when those of the next one are counted.
    settle(h);
}

/// What is said of the two, the newest first.
fn said(h: &Harness<'static, App>) -> Vec<String> {
    let all = h.state().notices.iter();
    let of = all.filter(|(kind, _)| matches!(kind, Notice::Consent(..)));
    of.map(|(_, text)| text.clone()).collect()
}

/// A click on the street map's switch, while `meanwhile` happens and before this window has done and
/// saved it.
fn slowly(
    h: &mut Harness<'static, App>,
    on: bool,
    meanwhile: impl FnOnce(),
    works: Result<(), String>,
) {
    h.state_mut().decide(Consent::StreetMap, on, |app| {
        meanwhile();
        works.and_then(|()| app.map.set_streets(on))
    });
    h.run_steps(3);
}

#[test]
fn each_is_off_until_a_click_and_stays_as_it_was_left() {
    let _window = one_window();
    let asked = Asked::new();
    let dir = folder("left on");
    let choices = dir.join("choices");
    let start = || {
        let (h, tiles) = asked.during(|| started(&dir));
        assert_eq!((tiles > 0, ticked(&h)), (h.state().map.streets, now(&h).0));
        h
    };
    let mut a = start();
    assert_eq!((now(&a), next(&dir)), (NONE, NONE));
    click(&mut a);
    assert_eq!((now(&a), next(&dir)), (BOTH, BOTH));
    // It is on in another window that starts, with an address and a token of its own.
    let mut b = start();
    assert_eq!(now(&b), BOTH);
    let server = |h: &Harness<'static, App>| {
        let server = h.state().agent.server.as_ref().unwrap();
        (server.url().to_owned(), server.token().to_owned())
    };
    let (one, two) = (server(&a), server(&b));
    assert!(one.0 != two.0 && one.1 != two.1);

    // The folder of the settings, as it was while they were on, and as an earlier trial left it.
    b.state().settings.save().unwrap();
    let copy = dir.join("copy");
    copy_folder(&choices, &copy);
    click(&mut b);
    // Each window stays as it is, and the last click counts at the next start.
    assert_eq!((now(&a), now(&b), next(&dir)), (BOTH, NONE, NONE));
    std::fs::remove_dir_all(&choices).unwrap();
    copy_folder(&copy, &choices);
    let own = choices.join("ras-commander-desktop");
    std::fs::create_dir_all(own.join("on")).unwrap();
    for old in ["agent-access", "street-map"] {
        std::fs::write(own.join("on").join(old), "").unwrap();
    }
    assert_eq!(now(&start()), NONE);
    // Another choice in the window where they are still on, and settings that are damaged.
    a.state_mut().settings.dark = true;
    a.state().settings.save().unwrap();
    assert_eq!(now(&start()), NONE);
    std::fs::write(own.join("settings.json"), "{").unwrap();
    assert_eq!(now(&start()), NONE);
    assert!(said(&a).is_empty() && said(&b).is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        if from.is_dir() {
            copy_folder(&from, &to);
        } else {
            std::fs::copy(from, to).unwrap();
        }
    }
}

#[test]
fn a_click_is_saved_once_it_is_done_and_one_that_fails_undoes_no_other() {
    let _window = one_window();
    let _asked = Asked::new();
    let dir = folder("two windows");
    let (mut a, mut b) = (started(&dir), started(&dir));
    let streets = || next(&dir).0;
    // The other window clicks while this one is still busy with its own click.
    for on in [true, false] {
        let other = |b: &mut Harness<'static, App>| {
            assert_eq!(streets(), !on, "it is done first");
            slowly(b, !on, || (), Ok(()));
        };
        slowly(&mut a, on, || other(&mut b), Ok(()));
        assert_eq!((now(&a).0, now(&b).0, streets()), (on, !on, on));
    }
    // What can't be turned on here is not saved, and what the other window saved meanwhile stays.
    let no_map = || Err("no map".into());
    for other in [false, true] {
        let meanwhile = || slowly(&mut b, other, || (), Ok(()));
        slowly(&mut a, true, meanwhile, no_map());
        assert_eq!((now(&a).0, now(&b).0, streets()), (false, other, other));
        let why = "The street map could not be turned on here: no map.";
        assert_eq!(said(&a), [why]);
    }
    press(&mut a, AGAIN);
    assert!(said(&a).is_empty() && !streets());
    // An Off is saved, also where it fails.
    slowly(&mut b, true, || (), Ok(()));
    slowly(&mut b, false, || assert!(streets()), no_map());
    assert_eq!((now(&b).0, streets()), (true, false));
    assert_eq!(
        said(&b),
        ["The street map could not be turned off here: no map."]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Turns the street map on in a window that is closed then, with the list of its layers.
fn leave_on(dir: &Path) {
    let mut h = started(dir);
    press(&mut h, "Layers");
    press(&mut h, "Street map");
    press(&mut h, "Layers");
    assert!(next(dir).0);
}

#[test]
fn with_the_layers_closed_the_window_says_that_the_street_map_is_on_and_turns_it_off() {
    let _window = one_window();
    let asked = Asked::new();
    let dir = folder("street sign");
    let own = dir.join("choices/ras-commander-desktop");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("settings.json"), r#"{"no_layers":true}"#).unwrap();
    for keys in [false, true] {
        leave_on(&dir);
        let (mut h, tiles) = asked.during(|| started(&dir));
        assert!(tiles > 0 && h.query_by_label("Street map").is_none());
        turn_off(&mut h, keys);
        assert!(!next(&dir).0);
        let ((), tiles) = asked.during(|| {
            h.state_mut().map.zoom_full().unwrap();
            settle(&mut h);
        });
        assert_eq!((tiles, h.state().map.tile_sources()), (0, 0));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn without_a_project_the_window_says_that_the_street_map_is_on_and_turns_it_off() {
    let _window = one_window();
    let asked = Asked::new();
    let dir = folder("street sign alone");
    let kept = settings_in(&dir).consents.unwrap();
    kept.set(Consent::StreetMap, true).unwrap();
    let mut app = App::new(settings_in(&dir));
    app.engine = None;
    app.as_left(&egui::Context::default());
    let mut h = harness(app);
    let ((), tiles) = asked.during(|| {
        for size in [[900.0, 560.0], SIZE] {
            h.set_size(size.into());
            h.run_steps(4);
            let sign = h.get_by_label(SIGN).rect();
            assert!(h.ctx.content_rect().contains_rect(sign), "{sign:?}");
            picture(&mut h, &format!("street map on, no project, {}", size[0]));
        }
    });
    turn_off(&mut h, false);
    assert_eq!((tiles, now(&h), next(&dir)), (0, NONE, NONE));
    assert!(h.state().notices.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

fn turn_off(h: &mut Harness<'static, App>, keys: bool) {
    if keys {
        h.get_by_label(SIGN).focus();
        h.run_steps(2);
        h.key_press(K::Enter);
        h.run_steps(3);
        h.get_by_label(OFF).focus();
        h.run_steps(2);
        h.key_press(K::Enter);
        h.run_steps(3);
    } else {
        press(h, SIGN);
        h.run_steps(2);
        h.get_by_label_contains("Its tiles come from openstreetmap.org");
        press(h, OFF);
        h.run_steps(2);
    }
    assert!(h.query_by_label(SIGN).is_none() && h.query_by_label(OFF).is_none());
    assert!(!h.state().map.streets);
}

const UNSAVED: &str = "is on, but that could not be saved. The next start may be different.";

/// Opens what is under **Details**, which has to name the file, and closes it again.
fn details(h: &mut Harness<'static, App>, dir: &Path, name: &str) {
    press(h, "Details");
    h.run_steps(2);
    let file = settings_in(dir).consents.unwrap().file;
    h.get_by_label_contains(&file.display().to_string());
    picture(h, name);
    h.key_press(K::Escape);
    h.run_steps(2);
    // An agent reads what the window says, and not where the user's folders are.
    let ctx = h.ctx.clone();
    let state = h.state_mut().perform(Command::ProjectState, &ctx);
    let errors = state.unwrap().value["errors"].to_string();
    assert!(errors.contains(&said(h)[0]), "{errors}");
    assert!(!errors.contains("allowed"), "{errors}");
}

#[test]
fn an_on_that_cannot_be_saved_says_so_with_one_notice_of_each() {
    let _window = one_window();
    let _asked = Asked::new();
    let dir = folder("session");
    let mut h = started_in(Harness::builder().wgpu(), &dir);
    // Nowhere to keep it.
    let kept = h.state_mut().settings.consents.take();
    click(&mut h);
    assert_eq!(now(&h), BOTH);
    let two = ["Agent access", "The street map"].map(|name| format!("{name} {UNSAVED}"));
    assert_eq!(said(&h), two);
    assert!(h.query_by_label("Details").is_none());
    click(&mut h);
    assert!(said(&h).is_empty() && now(&h) == NONE);
    h.state_mut().settings.consents = kept;

    // A file where the folder should be.
    let folder = dir.join("local").join("ras-commander-desktop");
    std::fs::create_dir_all(dir.join("local")).unwrap();
    std::fs::write(&folder, "").unwrap();
    for _ in 0..2 {
        slowly(&mut h, true, || (), Ok(()));
    }
    assert_eq!(said(&h), two[1..]);
    assert!(h.query_by_label(AGAIN).is_none());
    details(&mut h, &dir, "street map on, not kept");
    std::fs::remove_file(&folder).unwrap();
    slowly(&mut h, true, || (), Ok(()));
    assert!(said(&h).is_empty() && next(&dir).0);
    std::fs::remove_dir_all(&dir).unwrap();
}

const AGAIN: &str = "Turn off again";

/// The file, held by another program that lets others read it or not.
#[cfg(windows)]
fn hold(dir: &Path, read: bool) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    let file = settings_in(dir).consents.unwrap().file;
    let mut held = std::fs::File::options();
    let held = held.read(true).share_mode(read.into());
    held.open(file).unwrap()
}

#[cfg(windows)]
#[test]
fn an_off_that_cannot_be_saved_can_be_clicked_again_and_an_on_over_an_on_promises_nothing() {
    let _window = one_window();
    let _asked = Asked::new();
    let dir = folder("off again");
    let mut h = started_in(Harness::builder().wgpu(), &dir);
    click(&mut h);
    let held = hold(&dir, true);
    click(&mut h);
    assert_eq!((now(&h), next(&dir)), (NONE, BOTH));
    let two = ["Agent access", "The street map"]
        .map(|name| format!("{name} is off in this window. It may be on again at the next start."));
    assert_eq!(said(&h), two);
    // The newest is on top.
    press(&mut h, AGAIN);
    assert_eq!(said(&h), two);
    details(&mut h, &dir, "off, not written");
    drop(held);
    press(&mut h, AGAIN);
    assert_eq!((said(&h), next(&dir)), (two[1..].to_vec(), (true, false)));
    press(&mut h, AGAIN);
    assert!(said(&h).is_empty() && now(&h) == NONE && next(&dir) == NONE);

    // Another window saved that it is on, and this one can't.
    let other = settings_in(&dir).consents.unwrap();
    other.set(Consent::StreetMap, true).unwrap();
    let held = hold(&dir, true);
    slowly(&mut h, true, || (), Ok(()));
    assert_eq!(said(&h), [format!("The street map {UNSAVED}")]);
    assert!(h.query_by_label(AGAIN).is_none());
    drop(held);
    assert!(now(&h).0 && next(&dir).0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn agent_access_that_fails_at_the_start_is_tried_again_unless_it_is_turned_off() {
    let _window = one_window();
    let dir = folder("no start");
    let kept = settings_in(&dir).consents.unwrap();
    kept.set(Consent::AgentAccess, true).unwrap();
    let mut app = App::new(settings_in(&dir));
    app.engine = None;
    app.start(|_, on| if on { Err("no port".into()) } else { Ok(()) });
    let mut h = harness(app);
    let why = "Agent access could not be turned on: no port. The next start tries again.";
    assert_eq!(said(&h), [why]);
    assert_eq!((now(&h), next(&dir)), (NONE, (false, true)));
    picture(&mut h, "agent access, not started");
    press(&mut h, AGAIN);
    assert!(said(&h).is_empty() && next(&dir) == NONE);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(windows)]
#[test]
fn a_file_that_cannot_be_read_at_the_start_is_off_and_says_so_once() {
    let _window = one_window();
    let asked = Asked::new();
    let dir = folder("unreadable");
    let mut h = started(&dir);
    click(&mut h);
    drop(h);
    let held = hold(&dir, false);
    let (mut h, tiles) = asked.during(|| started_in(Harness::builder().wgpu(), &dir));
    assert_eq!((tiles, now(&h)), (0, NONE));
    let why = "Agent access and the street map are off. How they were left could not be read.";
    assert_eq!(said(&h), [why]);
    details(&mut h, &dir, "not read at the start");
    drop(held);
    // A click on either is the next word.
    slowly(&mut h, true, || (), Ok(()));
    assert!(said(&h).is_empty() && next(&dir) == BOTH);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(windows)]
mod pipe {
    use super::*;
    use ras_gui_core::mcp::{Message, channel};
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    const OFF: &str = "The person hasn't allowed agents yet";

    // Each window owns a pipe named for its process. Run the helper on another thread
    // in that same process so both ends use this test program's file.
    #[test]
    fn window() {
        let Some(dir) = std::env::var_os("PIPE_TEST_FOLDER") else {
            return;
        };
        let (pipe, helper) = channel::test_pair().unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new(settings_in(Path::new(&dir)));
        if std::env::var_os("PIPE_TEST_FAIL").is_some() {
            app.start(|_, on| {
                assert!(on);
                Err("no port".into())
            });
            assert!(app.notices.iter().any(|(_, s)| s
                == "Agent access could not be turned on: no port. The next start tries again."));
        } else {
            app.as_left(&ctx);
        }
        app.agent_channel(Ok(pipe), &ctx);
        let helper = std::thread::spawn(helper);
        while !helper.is_finished() {
            if let Some(server) = &app.agent.server
                && let Some(Message::Call { reply, .. }) = server.messages().pop()
            {
                app.switch(Consent::AgentAccess, false, &ctx);
                reply
                    .send(Ok(serde_json::json!({"project":"private"}).into()))
                    .unwrap();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        helper.join().unwrap();
    }

    fn replies(fail: bool, expected: &[&str]) {
        let _window = one_window();
        let dir = folder("pipe consent");
        settings_in(&dir)
            .consents
            .unwrap()
            .set(Consent::AgentAccess, true)
            .unwrap();
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "consent_tests::pipe::window", "--nocapture"])
            .env("PIPE_TEST_FOLDER", &dir);
        if fail {
            cmd.env("PIPE_TEST_FAIL", "1");
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut replies = Vec::new();
        for _ in expected {
            writeln!(
                input,
                r#"{{"id":1,"method":"tools/call","params":{{"name":"project_state"}}}}"#
            )
            .unwrap();
            let line = lines
                .find_map(|l| {
                    let s = l.unwrap();
                    Some(s[s.find('{')?..].to_owned())
                })
                .unwrap();
            let v: serde_json::Value = serde_json::from_str(&line).unwrap();
            replies.push(v["result"].clone());
        }
        drop(input);
        assert!(child.wait().unwrap().success());
        let saved = next(&dir).1;
        remove(&dir);
        for (reply, text) in replies.iter().zip(expected) {
            assert_eq!(
                *reply,
                serde_json::json!({"isError":true,"content":[{"type":"text","text":text}]})
            );
        }
        assert_eq!(saved, fail);
    }

    #[test]
    fn saved_access_then_switched_off_during_a_call() {
        replies(
            false,
            &["Agent access was switched off during this call.", OFF],
        );
    }

    #[test]
    fn failed_start_keeps_the_pipe_closed_and_the_choice_for_next_time() {
        replies(true, &[OFF]);
    }
}

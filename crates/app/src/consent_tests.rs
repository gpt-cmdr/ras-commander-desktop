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
    std::fs::create_dir_all(&local).unwrap();
    Settings {
        consents: Some(Consents::new(local, "PC", "user")),
        ..settings::load_from(Some(dir.join("choices")))
    }
}

/// What is on at the next start.
fn next(dir: &Path) -> (bool, bool) {
    let settings = settings_in(dir);
    let is_on = |what: Consent| what.is_on(&settings);
    (is_on(Consent::StreetMap), is_on(Consent::AgentAccess))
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
}

/// What is said of the two, the newest first.
fn said(h: &Harness<'static, App>) -> Vec<String> {
    let all = h.state().notices.iter();
    let of = all.filter(|(kind, _)| matches!(kind, Notice::Consent(..)));
    of.map(|(_, text)| text.clone()).collect()
}

/// A click on the street map's switch, while `meanwhile` happens and before this window has done it.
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
fn the_last_click_counts_whichever_window_takes_longer_to_do_it() {
    let _window = one_window();
    let _asked = Asked::new();
    let dir = folder("two windows");
    let (mut a, mut b) = (started(&dir), started(&dir));
    let streets = || next(&dir).0;
    // Off in the other window, while this one is still turning it on.
    let off = |b: &mut Harness<'static, App>| {
        assert!(streets(), "a yes counts from the click on");
        slowly(b, false, || (), Ok(()));
        assert!(!streets());
    };
    slowly(&mut a, true, || off(&mut b), Ok(()));
    assert_eq!((now(&a).0, now(&b).0, streets()), (true, false, false));
    // On in the other window, while this one is still turning it off.
    let on = |b: &mut Harness<'static, App>| {
        assert!(!streets(), "an off counts from the click on");
        slowly(b, true, || (), Ok(()));
    };
    slowly(&mut a, false, || on(&mut b), Ok(()));
    assert_eq!((now(&a).0, now(&b).0, streets()), (false, true, true));
    // One that comes to nothing takes back what it said itself, and not what the other window did.
    let no = || Err("no map".to_owned());
    slowly(&mut a, true, || (), no());
    assert_eq!((now(&a).0, streets()), (false, true));
    slowly(&mut b, false, || (), Ok(()));
    slowly(&mut a, true, || assert!(streets()), no());
    assert_eq!((now(&a).0, streets()), (false, false));
    assert_eq!(said(&a), ["The street map could not be turned on: no map"]);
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
    let settings = settings_in(&dir);
    settings.consents.unwrap().give("street-map").unwrap();
    let mut app = App::new(settings_in(&dir));
    app.engine = None;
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

#[test]
fn one_notice_of_each_is_there_until_the_next_click_on_it() {
    let _window = one_window();
    let _asked = Asked::new();
    let dir = folder("notices");
    let mut h = started_in(Harness::builder().wgpu(), &dir);
    // Nowhere to keep it.
    let kept = h.state_mut().settings.consents.take();
    click(&mut h);
    assert_eq!(now(&h), BOTH);
    let session = "is on for this session only. It could not be kept for the next start.";
    let two = [
        format!("Agent access {session}"),
        format!("The street map {session}"),
    ];
    assert_eq!(said(&h), two);
    assert!(h.query_by_label("Details").is_none());
    click(&mut h);
    assert!(said(&h).is_empty() && now(&h) == NONE);
    h.state_mut().settings.consents = kept;

    // A file where the folder should be.
    let folder = dir.join("local").join("ras-commander-desktop");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::write(&folder, "").unwrap();
    for _ in 0..2 {
        slowly(&mut h, true, || (), Ok(()));
    }
    assert_eq!(said(&h), two[1..]);
    press(&mut h, "Details");
    h.run_steps(2);
    h.get_by_label_contains(&folder.display().to_string());
    picture(&mut h, "street map on, not kept");
    h.key_press(K::Escape);
    h.run_steps(2);
    // An agent reads what the window says, and not where the user's folders are.
    let ctx = h.ctx.clone();
    let state = h.state_mut().perform(Command::ProjectState, &ctx);
    let errors = state.unwrap().value["errors"].to_string();
    assert!(
        errors.contains(session) && !errors.contains("local"),
        "{errors}"
    );
    std::fs::remove_file(&folder).unwrap();
    slowly(&mut h, true, || (), Ok(()));
    assert!(said(&h).is_empty() && next(&dir).0);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        let file = folder.join("allowed");
        let file = std::fs::read_dir(file).unwrap().next().unwrap().unwrap();
        let mut held = std::fs::File::options();
        let held = held.read(true).share_mode(1).open(file.path()).unwrap();
        for _ in 0..2 {
            slowly(&mut h, false, || (), Ok(()));
            let said = said(&h);
            let stays = "The street map is off in this window. It will be on at the next start";
            assert!(said.len() == 1 && said[0].starts_with(stays), "{said:?}");
        }
        assert!(next(&dir).0, "it said so");
        press(&mut h, "Details");
        h.run_steps(2);
        h.get_by_label_contains(&file.path().display().to_string());
        picture(&mut h, "street map off, not removed");
        h.key_press(K::Escape);
        h.run_steps(2);
        drop(held);
    }
    slowly(&mut h, false, || (), Ok(()));
    assert!(said(&h).is_empty() && next(&dir) == NONE);
    std::fs::remove_dir_all(&dir).unwrap();
}

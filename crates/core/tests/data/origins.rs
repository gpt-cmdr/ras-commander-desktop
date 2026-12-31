//! Made-up results and records for 2.8 and 2.8a.
use super::*;
use ras_gui_core::engine::Solver;
use ras_gui_core::validate::inspect;
const RESULTS: &str = "Results/Unsteady";
const SUMMARY: &str = "Results/Unsteady/Summary";

fn say(f: &mut File, path: &str, name: &str, value: &str) {
    f.say(path, name, &[], Values::Text(texts(&[value])));
}

fn solver() -> File {
    let mut f = mixed();
    say(&mut f, "", "File Version", "HEC-RAS 7.0.2 October 2026");
    say(
        &mut f,
        RESULTS,
        "Fast Unsteady Producer",
        "ras-commander-fast-unsteady 0.7.1",
    );
    say(&mut f, RESULTS, "Fast Unsteady Solver", "faer");
    say(
        &mut f,
        SUMMARY,
        "Run Time Window",
        "not recorded (placeholder)",
    );
    f
}

#[test]
fn a_solver_result_copied_over_hec_ras_is_still_the_solvers() {
    let mut f = solver();
    // The solver can keep the original file's summary and write an empty clock.
    say(&mut f, SUMMARY, "Computation Time Total", "00:00:00");
    f.say(SUMMARY, "Maximum WSEL Error", &[], Values::F32(vec![0.75]));
    f.say(
        SUMMARY,
        "Maximum number of cores",
        &[],
        Values::I32(vec![8]),
    );
    say(&mut f, RESULTS, "Fast Unsteady Execution Target", "host");
    say(
        &mut f,
        RESULTS,
        "Fast Unsteady Provenance",
        r#"{"physics":"hecras-702","rain_scale":1.5,"unqualified_features_used":["plan.breach"]}"#,
    );
    let c = both(&mixed(), &f);
    let run = &c.files[1].origin.file;
    assert_eq!(run.program, Some("Fast Unsteady Engine"));
    assert_eq!(run.version.as_deref(), Some("0.7.1"));
    assert_eq!(run.solver, Some(Solver::Faer.label()));
    assert_eq!(run.device, Some("processor"));
    assert_eq!(run.physics, Some("7.0.2"));
    assert_eq!(run.rain_scale, Some(1.5));
    assert!(run.features_used.as_ref().unwrap()[0].contains("breach"));
    assert_eq!(
        (run.cores, run.seconds, run.largest_error),
        (None, None, None)
    );
}

#[test]
fn a_placeholder_is_refused_with_the_reason() {
    let mut f = solver();
    say(&mut f, RESULTS, "Fast Unsteady Placeholder", "TRUE");
    assert!(tried(&mixed(), &f, None).is_err_and(|e| e.contains("placeholder")));
}

#[test]
fn only_hec_ras_of_the_same_version_counts_as_a_repeat() {
    let mut older = mixed();
    say(
        &mut older,
        RESULTS,
        "Program Version",
        "HEC-RAS 6.6 September 2024",
    );
    let c = repeated(&mixed(), &solver(), &older, &solver());
    assert_eq!(c.excluded.len(), 2);
    assert!(
        c.excluded
            .iter()
            .all(|r| r.reason.contains(".hdf") && r.reason.contains("HEC-RAS"))
    );
    assert!(c.excluded.iter().any(|r| r.reason.contains("6.6")));
    assert_eq!(c.files.len(), 2);
    let c = repeated(&solver(), &mixed(), &mixed(), &mixed());
    assert_eq!(c.files.len(), 2);
    let mut unknown = mixed();
    say(&mut unknown, RESULTS, "Program Version", "");
    say(&mut unknown, "", "File Version", "HEC-RAS 7.0.2");
    let c = repeated(&mixed(), &solver(), &unknown, &mixed());
    assert_eq!(c.files.len(), 3);
    assert_eq!(c.files[2].origin.file.program, Some("HEC-RAS"));
}

#[test]
fn when_it_went_unstable_and_the_largest_error() {
    let mut f = mixed();
    say(&mut f, SUMMARY, "Solution", "Unsteady Went Unstable");
    say(
        &mut f,
        SUMMARY,
        "Time Stamp Solution Went Unstable",
        "01JAN2024 23:00:00",
    );
    f.say(SUMMARY, "Maximum WSEL Error", &[], Values::F32(vec![0.125]));
    let c = both(&f, &mixed());
    let run = &c.files[0].origin.file;
    assert_eq!(run.largest_error, Some(0.125));
    assert_eq!(run.finished, Some(false));
    assert_eq!(run.unstable.unwrap().to_string(), "2024-01-01 23:00:00");
}

#[test]
fn steps_done_again_and_steps_not_recorded() {
    let mut f = solver();
    f.say(
        SUMMARY,
        "Fast Unsteady Redone Steps",
        &[],
        Values::I32(vec![3]),
    );
    let c = both(&f, &mixed());
    assert_eq!(c.files[0].origin.file.steps_redone, Some(3));
    let found = &c.files[1].origin;
    assert_eq!(
        (
            found.file.steps_redone,
            found.file.steps_not_converged,
            found.file.finished
        ),
        (None, None, None)
    );
    let words = found.to_string();
    for label in [
        "Steps done again",
        "Steps that did not converge",
        "Finished",
        "Largest water surface error",
        "Went unstable",
        "Slimmed",
    ] {
        assert!(words.contains(&format!("{label}: not recorded")), "{words}");
    }
    assert!(!words.contains("none"));
}

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;

// File names deliberately say nothing about who wrote what.
fn recorded<T>(
    f: &File,
    mut record: Value,
    check: impl FnOnce(&std::path::Path, &Written) -> T,
) -> T {
    let pair = written(&mixed(), &mixed());
    let dir = pair.0[0].with_extension("run");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("M.p01.hdf");
    let bytes = f.bytes();
    fs::write(&path, &bytes).unwrap();
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    if record.get("result_sha256").is_none() {
        record["result_sha256"] = json!(digest);
    }
    fs::write(dir.join("run.json"), record.to_string()).unwrap();
    let result = check(&path, &pair);
    fs::remove_dir_all(dir).unwrap();
    result
}

fn with_record(f: &File, record: Value) -> Comparison {
    recorded(f, record, |path, pair| {
        let c = compare(path, &pair.0[1], None, &AtomicBool::new(false), &|_| {})
            .unwrap()
            .unwrap();
        let one = inspect(path, &AtomicBool::new(false)).unwrap().unwrap();
        assert_eq!(one, c.files[0]);
        assert!(inspect(path, &AtomicBool::new(true)).unwrap().is_none());
        c
    })
}

fn native_record() -> Value {
    json!({"schema":"ras-commander-desktop-hec-ras-run/v1","plan":"p01","hec_ras":"7.0.2",
      "started_ms":1700000000000u64,"read_ms":12,"seconds":27.5})
}

fn engine_record() -> Value {
    json!({"schema":"ras-fast-gui-run/v1","plan":"p01","status":"written",
      "engine":"private-folder","computer":"private-computer","input":"private-input",
      "output":"M.p01.hdf","arguments":["solve","private-input","--threads","3",
      "--solver","mkl","--follow-ras-exactly","--ruleset","7.0","--allow-unqualified-ruleset",
      "--allow-unqualified-feature","plan.breach"],"started_unix":1700000000,"wall_seconds":41.5,
      "exit_code":0,"report":{"producer":"ras-commander-fast-unsteady 0.7.0","placeholder":false,
      "output_profile":"full","ruleset":"hecras_7_0","solution":"computed",
      "engine_report":{"solver":"mkl","threads":3,"converged_steps":{"steps_not_converged":2,"steps_redone":0}}}})
}

#[test]
fn a_native_run_made_here_and_a_result_found_in_the_project() {
    let mut f = mixed();
    say(
        &mut f,
        SUMMARY,
        "Solution",
        "Unsteady Finished Successfully",
    );
    say(
        &mut f,
        SUMMARY,
        "Run Time Window",
        "25DEC2026 08:41:06 to 25DEC2026 08:44:55",
    );
    say(&mut f, SUMMARY, "Computation Time Total", "00:03:50");
    say(
        &mut f,
        "Plan Data/Plan Parameters",
        "2D Matrix Solver",
        "Pardiso",
    );
    f.say(
        SUMMARY,
        "Maximum number of cores",
        &[],
        Values::I32(vec![4]),
    );
    let c = with_record(&f, native_record());
    let here = &c.files[0].origin;
    assert_eq!(here.file.program, Some("HEC-RAS"));
    assert_eq!(here.file.version.as_deref(), Some("7.0.2"));
    assert_eq!(here.file.solver, Some("Pardiso"));
    assert_eq!(
        here.file.started.unwrap().to_string(),
        "2026-12-25 08:41:06"
    );
    assert_eq!(
        (here.file.cores, here.file.seconds, here.file.finished),
        (Some(4), Some(230.), Some(true))
    );
    assert_eq!(here.record.as_ref().unwrap().seconds, Some(27.5));
    assert!(here.source().contains("Made here"));
    assert!(here.to_string().contains("file 230, run record 27.5"));
    assert_eq!(
        c.files[1].origin.source(),
        "as found: which files it was made from isn't recorded"
    );
}

#[test]
fn a_solver_run_made_here_keeps_both_accounts() {
    let c = with_record(&solver(), engine_record());
    let here = &c.files[0].origin;
    let r = here.record.as_ref().unwrap();
    assert_eq!(r.seconds, Some(41.5));
    assert_eq!(r.cores, Some(3));
    assert_eq!(r.solver, Some(Solver::Mkl.label()));
    assert_eq!(
        (r.rules, r.rules_allowed, r.follow_ras),
        (Some("7.0"), Some(true), Some(true))
    );
    assert!(r.permissions.as_ref().unwrap()[0].contains("breach"));
    assert_eq!((r.steps_redone, r.steps_not_converged), (Some(0), Some(2)));
    assert_eq!(r.slim, Some(false));
    let words = here.to_string();
    assert!(words.contains("file 0.7.1, run record 0.7.0"));
    assert!(words.contains(Solver::Faer.label()) && words.contains(Solver::Mkl.label()));
    assert!(!words.contains("private"));
}

#[test]
fn a_run_that_ended_early_without_a_solution_message() {
    let mut f = mixed();
    say(&mut f, PLAN, "Simulation End Time", "02JAN2024 03:00:00");
    let c = both(&f, &mixed());
    assert_eq!(c.files[0].origin.file.finished, Some(false));
}

#[test]
fn no_record_for_other_bytes_or_an_old_or_failed_run() {
    let mut changed = solver();
    say(&mut changed, RESULTS, "Fast Unsteady Solver", "amgg");
    assert_eq!(changed.bytes().len(), solver().bytes().len());
    let other: [u8; 32] = Sha256::digest(changed.bytes()).into();
    for mut r in [native_record(), engine_record()] {
        r["result_sha256"] = json!(other);
        r["report"]["placeholder"] = json!(true);
        assert!(
            with_record(&solver(), r.clone()).files[0]
                .origin
                .record
                .is_none()
        );
        r["result_sha256"] = Value::Null;
        assert!(
            with_record(&solver(), r.clone()).files[0]
                .origin
                .record
                .is_none()
        );
        r.as_object_mut().unwrap().remove("result_sha256");
        r["status"] = json!("failed");
        r["error"] = json!("private");
        assert!(with_record(&solver(), r).files[0].origin.record.is_none());
    }
}

#[test]
fn only_recognised_words_leave_the_file_and_record() {
    let mut f = solver();
    for (path, name) in [
        (RESULTS, "Project File Name"),
        (RESULTS, "Program Name"),
        (RESULTS, "Program Version"),
        (RESULTS, "Fast Unsteady Solver"),
        (RESULTS, "Fast Unsteady Producer"),
        (RESULTS, "Fast Unsteady Execution Target"),
        (SUMMARY, "Time Stamp Solution Went Unstable"),
        (SUMMARY, "Run Time Window"),
    ] {
        say(&mut f, path, name, "private-name");
    }
    say(
        &mut f,
        RESULTS,
        "Fast Unsteady Provenance",
        r#"{"unqualified_features_used":["private-name"]}"#,
    );
    let mut r = engine_record();
    r["report"]["engine_report"]["solver"] = json!("private-solver");
    r["arguments"]
        .as_array_mut()
        .unwrap()
        .extend([json!("--allow-unqualified-feature"), json!("private-key")]);
    let c = with_record(&f, r);
    let origin = &c.files[0].origin;
    assert!(!format!("{origin:?} {origin}").contains("private"));
}

#[test]
fn a_solver_record_can_be_the_only_warning_that_it_is_a_placeholder() {
    let mut record = engine_record();
    record["report"]["placeholder"] = json!(true);
    recorded(&solver(), record, |path, pair| {
        let go = AtomicBool::new(false);
        assert!(
            inspect(path, &go)
                .unwrap_err()
                .reason
                .contains("placeholder")
        );
        let c = compare_with_repeats(&pair.0[0], &pair.0[1], &[path], None, &go, &|_| {})
            .unwrap()
            .unwrap();
        assert!(c.excluded[0].reason.contains("placeholder"));
    });
}

#[test]
fn older_hec_ras_releases_and_a_slim_solver_profile() {
    for version in ["5.0.7", "6.6"] {
        let mut f = mixed();
        say(
            &mut f,
            RESULTS,
            "Program Version",
            &format!("HEC-RAS {version}"),
        );
        let c = repeated(&f, &mixed(), &f, &f);
        assert_eq!(c.files.len(), 4);
        assert_eq!(c.files[3].origin.file.version.as_deref(), Some(version));
    }
    let mut r = engine_record();
    r["report"]["output_profile"] = json!("fim-slim");
    r["report"]["engine_report"]["converged_steps"] = Value::Null;
    let mut f = solver();
    say(&mut f, RESULTS, "Fast Unsteady Execution Target", "cuda");
    say(&mut f, RESULTS, "Fast Unsteady Solver", "gpu-amg-vram");
    let c = with_record(&f, r);
    let origin = &c.files[0].origin;
    assert_eq!(origin.file.device, Some("graphics card"));
    assert_eq!(origin.file.solver, Some(Solver::GpuAmgVram.label()));
    let r = origin.record.as_ref().unwrap();
    assert_eq!(
        (r.slim, r.steps_redone, r.steps_not_converged),
        (Some(true), None, None)
    );
}

#[test]
fn an_unknown_solution_and_a_preview_version_are_not_proof() {
    let mut f = mixed();
    say(&mut f, SUMMARY, "Solution", "not recorded");
    say(&mut f, RESULTS, "Program Version", "HEC-RAS 7.0.2 Beta 5");
    let c = both(&f, &mixed());
    assert_eq!(c.files[0].origin.file.finished, None);
    assert_eq!(repeated(&mixed(), &solver(), &f, &mixed()).files.len(), 3);
}

#[test]
fn a_solver_record_excludes_a_repeat_even_when_the_file_says_hec_ras() {
    let mut f = mixed();
    f.say("", "Run Number", &[], Values::I32(vec![4]));
    recorded(&f, engine_record(), |path, pair| {
        let go = AtomicBool::new(false);
        let result = inspect(path, &go).unwrap().unwrap();
        assert_eq!(result.origin.file.program, Some("HEC-RAS"));
        assert_eq!(
            result.origin.record.unwrap().program,
            Some("Fast Unsteady Engine")
        );
        let c = compare_with_repeats(&pair.0[0], &pair.0[1], &[path], None, &go, &|_| {})
            .unwrap()
            .unwrap();
        assert_eq!(c.files.len(), 2);
        assert!(c.excluded[0].reason.contains("Fast Unsteady Engine"));
    });
}

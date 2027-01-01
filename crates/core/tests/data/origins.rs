//! Made-up results and records for 2.8 and 2.8a.
use super::*;
use ras_gui_core::engine::Solver;
use ras_gui_core::validate::{Distance, Fact::*, HashIssue, RecordIssue, inspect};
fn feet(value: f64) -> ras_gui_core::validate::Fact<Distance> {
    Known(Distance {
        value,
        unit: Some("ft"),
    })
}
const RESULTS: &str = "Results/Unsteady";
const SUMMARY: &str = "Results/Unsteady/Summary";

pub(super) fn say(f: &mut File, path: &str, name: &str, value: &str) {
    f.say(path, name, &[], Values::Text(texts(&[value])));
}

pub(super) fn solver() -> File {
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
    // The error is computed. The core setting and the empty clock are not measurements.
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
    assert_eq!(run.program, Known("Fast Unsteady Engine"));
    assert_eq!(run.version, Known("0.7.1".to_owned()));
    assert_eq!(run.solver, Known(Solver::Faer.label()));
    assert_eq!(run.device, Known("processor"));
    assert_eq!(run.rules, Known("7.0"));
    assert_eq!(run.rain_scale, Known(1.5));
    assert_eq!(
        run.permissions,
        Known(texts(&["A structure that breaches"]))
    );
    assert_eq!(
        (run.cores, run.computation_seconds, run.cross_section_error),
        (Missing, Missing, feet(0.75))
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
    assert_eq!(c.files[2].origin.file.program, Known("HEC-RAS"));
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
    assert_eq!(run.cross_section_error, feet(0.125));
    assert_eq!(run.finished, Known(false));
    assert_eq!(
        {
            let Known(at) = run.unstable else { panic!() };
            at.to_string()
        },
        "2024-01-01 23:00:00"
    );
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
    assert_eq!(c.files[0].origin.file.steps_redone, Known(3));
    let found = &c.files[1].origin;
    assert_eq!(
        (
            found.file.steps_redone,
            found.file.steps_not_converged,
            found.file.finished
        ),
        (NotApplicable, Missing, Missing)
    );
    assert_eq!(found.file.unstable, Missing);
    assert_eq!(found.file.slim, Missing);
    assert_eq!(found.file.cross_section_error, Missing);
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

pub(super) fn with_record(f: &File, record: Value) -> Comparison {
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

pub(super) fn engine_record() -> Value {
    json!({"schema":"ras-fast-gui-run/v1","plan":"p01","status":"written",
      "engine":"private-folder","computer":"private-computer","input":"private-input",
      "output":"M.p01.hdf","arguments":["solve","private-input","--threads","3",
      "--solver","mkl","--follow-ras-exactly","--ruleset","7.0","--allow-unqualified-ruleset",
      "--allow-unqualified-feature","plan.breach"],"started_unix":1700000000,"wall_seconds":41.5,
      "exit_code":0,"report":{"producer":"ras-commander-fast-unsteady 0.7.0","placeholder":false,
      "provenance":{"granted":["plan.breach"]},"output_profile":"full","ruleset":"hecras_7_0","solution":"computed",
      "engine_report":{"solver":"mkl","threads":3,"converged_steps":{"steps_not_converged":2,"steps_redone":0}}}})
}

#[test]
fn keep_mesh_is_known_only_from_the_matching_record() {
    for choice in [None, Some(true), Some(false)] {
        let mut record = native_record();
        if let Some(kept) = choice {
            record["mesh_kept"] = json!(kept);
        }
        let c = with_record(&mixed(), record);
        assert_eq!(c.files[0].origin.record.as_ref().unwrap().mesh_kept, choice);
        assert_eq!(c.files[0].origin.file.mesh_kept, None);
        let report =
            ras_gui_core::validate::report::make(&c, &Default::default(), Err("No map"), [b""; 2]);
        let (page, data) = report.split_once("application/json").unwrap();
        for part in [page, data] {
            assert_eq!(
                part.matches("Keep the 2D mesh").count(),
                usize::from(choice.is_some())
            );
            if let Some(on) = choice {
                assert!(part.contains(if on {
                    "Keep the 2D mesh: on"
                } else {
                    "Keep the 2D mesh: off"
                }));
            }
        }
    }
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
    assert_eq!(here.file.program, Known("HEC-RAS"));
    assert_eq!(here.file.version, Known("7.0.2".to_owned()));
    assert_eq!(here.file.solver, Known("Pardiso"));
    assert_eq!(
        {
            let Known(at) = here.file.started_local else {
                panic!()
            };
            at.to_string()
        },
        "2026-12-25 08:41:06"
    );
    assert_eq!(
        (
            here.file.cores,
            here.file.computation_seconds,
            here.file.finished
        ),
        (Known(4), Known(230.), Known(true))
    );
    let r = here.record.as_ref().unwrap();
    assert_eq!(r.wall_seconds, Known(27.5));
    assert_eq!(
        r.started_utc,
        Known(ras_gui_core::validate::Moment(1700000000000))
    );
    assert_eq!(r.started_local, Missing);
    assert_eq!(c.files[1].origin.record, Err(RecordIssue::Absent));
}

#[test]
fn a_solver_run_made_here_keeps_both_accounts() {
    let c = with_record(&solver(), engine_record());
    let here = &c.files[0].origin;
    let r = here.record.as_ref().unwrap();
    assert_eq!(r.wall_seconds, Known(41.5));
    assert_eq!(r.cores, Known(3));
    assert_eq!(r.solver, Known(Solver::Mkl.label()));
    assert_eq!(
        (r.rules, r.rules_allowed, r.follow_ras),
        (Known("7.0"), Known(true), Known(true))
    );
    assert_eq!(r.permissions, Known(texts(&["A structure that breaches"])));
    assert_eq!(
        (r.steps_redone, r.steps_not_converged),
        (Known(0), Known(2))
    );
    assert_eq!(r.slim, Known(false));
    assert_eq!(here.file.version, Known("0.7.1".to_owned()));
    assert_eq!(r.version, Known("0.7.0".to_owned()));
    assert_eq!(here.file.solver, Known(Solver::Faer.label()));
    assert_eq!(r.requested_solver, Known(Solver::Mkl.label()));
    assert!(!format!("{here:?}").contains("private"));
}

#[test]
fn a_run_that_ended_early_without_a_solution_message() {
    let mut f = mixed();
    say(&mut f, PLAN, "Simulation End Time", "02JAN2024 03:00:00");
    let c = both(&f, &mixed());
    assert_eq!(c.files[0].origin.file.finished, Known(false));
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
                .is_err()
        );
        r["result_sha256"] = Value::Null;
        assert!(
            with_record(&solver(), r.clone()).files[0]
                .origin
                .record
                .is_err()
        );
        r.as_object_mut().unwrap().remove("result_sha256");
        r["status"] = json!("failed");
        r["error"] = json!("private");
        assert!(with_record(&solver(), r).files[0].origin.record.is_err());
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
    assert!(!format!("{origin:?}").contains("private"));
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
        assert_eq!(c.files[3].origin.file.version, Known(version.to_owned()));
    }
    let mut r = engine_record();
    r["report"]["output_profile"] = json!("fim-slim");
    r["report"]["engine_report"]["converged_steps"] = Value::Null;
    let mut f = solver();
    say(
        &mut f,
        RESULTS,
        "Fast Unsteady Execution Target",
        "cuda-resident",
    );
    say(&mut f, RESULTS, "Fast Unsteady Solver", "gpu-amg-vram");
    let c = with_record(&f, r);
    let origin = &c.files[0].origin;
    assert_eq!(origin.file.device, Known("graphics card"));
    assert_eq!(origin.file.solver, Known(Solver::GpuAmgVram.label()));
    let r = origin.record.as_ref().unwrap();
    assert_eq!(
        (r.slim, r.steps_redone, r.steps_not_converged),
        (Known(true), Missing, Missing)
    );
}

#[test]
fn an_unknown_solution_and_a_preview_version_are_not_proof() {
    let mut f = mixed();
    say(&mut f, SUMMARY, "Solution", "not recorded");
    say(&mut f, RESULTS, "Program Version", "HEC-RAS 7.0.2 Beta 5");
    let c = both(&f, &mixed());
    assert_eq!(c.files[0].origin.file.finished, Unknown);
    assert_eq!(repeated(&mixed(), &solver(), &f, &mixed()).files.len(), 3);
}

#[test]
fn a_solver_record_excludes_a_repeat_even_when_the_file_says_hec_ras() {
    let mut f = mixed();
    f.say("", "Run Number", &[], Values::I32(vec![4]));
    recorded(&f, engine_record(), |path, pair| {
        let go = AtomicBool::new(false);
        let result = inspect(path, &go).unwrap().unwrap();
        assert_eq!(result.origin.file.program, Known("HEC-RAS"));
        assert_eq!(
            result.origin.record.unwrap().program,
            Known("Fast Unsteady Engine")
        );
        let c = compare_with_repeats(&pair.0[0], &pair.0[1], &[path], None, &go, &|_| {})
            .unwrap()
            .unwrap();
        assert_eq!(c.files.len(), 2);
        assert!(c.excluded[0].reason.contains("Fast Unsteady Engine"));
    });
}

const LOG: &str = "Results/Summary/Compute Messages (text)";
fn log(f: &mut File, line: &str) {
    f.put(LOG, &[1], Values::Text(texts(&[line])));
}

#[test]
fn the_zero_for_an_unsolved_reach_is_not_a_cell_error() {
    let mut f = pure([1.; 3]);
    f.say(SUMMARY, "Maximum WSEL Error", &[], Values::F32(vec![0.]));
    log(
        &mut f,
        "Maximum iteration location\t\tCell\t WSEL\tERROR\tITERATIONS\r\n\r\n01JAN2024 22:10:00  Area\tCell #\t  12\t  5.23\t   0.380\t20\r\n\r\n01JAN2024 22:10:20  Area\tCell #\t  13\t  5.63\t   0.426\t21\r\n\r\nThe maximum cell wsel error was     6.50\r\nFinished Unsteady Flow Simulation\r\n",
    );
    let c = both(&f, &mixed());
    let run = &c.files[0].origin.file;
    assert_eq!(run.cross_section_error, NotApplicable);
    assert_eq!(run.steps_not_converged, Known(2));
    assert_eq!(run.cell_error, feet(6.5));
    assert_eq!(run.storage_area_error, NotApplicable);
}

#[test]
fn storage_and_cross_sections_have_separate_errors() {
    let mut f = mixed();
    f.say(SUMMARY, "Maximum WSEL Error", &[], Values::F32(vec![0.125]));
    log(&mut f, "The maximum storage area wsel error was     0.145");
    let c = both(&f, &mixed());
    assert_eq!(c.files[0].origin.file.storage_area_error, feet(0.145));
    assert_eq!(c.files[0].origin.file.cross_section_error, feet(0.125));
}

#[test]
fn a_version_without_a_year_and_a_preview_keep_their_identity() {
    for (one, two, want) in [
        ("6.1 September", "6.1.0 September 2021", "6.1"),
        ("5.0.6 November", "5.0.6", "5.0.6"),
        ("6.7 Beta 5 October 2025", "6.7 Beta 5", "6.7 Beta 5"),
        ("6.3.1 September 2022", "6.3.1 October 2022", "6.3.1"),
    ] {
        let mut a = mixed();
        let mut b = mixed();
        say(
            &mut a,
            RESULTS,
            "Program Version",
            &format!("HEC-RAS {one}"),
        );
        say(
            &mut b,
            RESULTS,
            "Program Version",
            &format!("HEC-RAS {two}"),
        );
        let c = repeated(&a, &mixed(), &b, &b);
        assert_eq!(c.files.len(), 4);
        assert_eq!(c.files[0].origin.file.version, Known(want.to_owned()));
    }
}

#[test]
fn the_one_dimensional_method_and_its_log() {
    let mut f = solver();
    say(
        &mut f,
        RESULTS,
        "Fast Unsteady Producer",
        "ras-commander-fast-unsteady 0.4.0-exp",
    );
    say(&mut f, RESULTS, "Fast Unsteady Solver", "native-skyline");
    log(
        &mut f,
        "Computation steps: 800; linear solves: 1234; non-converged steps: 0",
    );
    let c = both(&f, &mixed());
    let run = &c.files[0].origin.file;
    assert_eq!(run.version, Known("0.4.0-exp".to_owned()));
    assert_eq!(run.steps_not_converged, Known(0));
    assert_eq!(run.solver, Known("1D skyline"));
}

#[test]
fn no_advice_or_automatic_solver_grants_in_permissions() {
    let keys = json!([
        "solver.gpu_dw_vram",
        "solver.gpu_swe",
        "solver.amg_swe_elm",
        "solver.faer_fv_stage",
        "physics.ras2025_explicit",
        "geometry.2d_bridges",
        "plan.breach"
    ]);
    let mut r = engine_record();
    r["report"]["provenance"]["granted"] = keys.clone();
    let mut f = solver();
    say(
        &mut f,
        RESULTS,
        "Fast Unsteady Provenance",
        &json!({"unqualified_features_used":keys}).to_string(),
    );
    let c = with_record(&f, r);
    let words = format!("{:?}", c.files[0].origin);
    for word in ["Choose", "not covered", "prepare"] {
        assert!(!words.contains(word));
    }
    let expected = Known(texts(&[
        "Multigrid with SWE-ELM",
        "Pure Rust with a downstream stage on a 1D finite-volume reach",
        "RAS 2025 explicit",
        "2D bridges",
        "A structure that breaches",
    ]));
    assert_eq!(c.files[0].origin.file.permissions, expected);
    assert_eq!(
        c.files[0].origin.record.as_ref().unwrap().permissions,
        expected
    );
}

#[test]
fn a_long_run_and_an_explicit_no_instability() {
    let mut f = mixed();
    say(&mut f, SUMMARY, "Computation Time Total", "**:**:**");
    log(&mut f, "Unsteady Flow Computations\t38:00:00");
    say(
        &mut f,
        SUMMARY,
        "Run Time Window",
        "01JAN2024 08:00:00 to 02JAN2024 22:00:00",
    );
    say(
        &mut f,
        SUMMARY,
        "Time Stamp Solution Went Unstable",
        "Not Applicable",
    );
    let c = both(&f, &mixed());
    assert_eq!(
        c.files[0].origin.file.computation_seconds,
        Known(38. * 3600.)
    );
    assert_eq!(c.files[0].origin.file.unstable, NotApplicable);
}

#[test]
fn a_present_record_cannot_always_be_tied_to_this_result() {
    let mut r = engine_record();
    r["result_sha256"] = Value::Null;
    let c = with_record(&solver(), r);
    assert_eq!(c.files[0].origin.record, Err(RecordIssue::Unverified));
    assert_eq!(c.files[1].origin.record, Err(RecordIssue::Absent));
}

#[test]
fn versions_in_the_file_and_record_must_agree_before_counting_a_repeat() {
    for (release, accepted) in [("6.1", true), ("6.6", false), ("future", false)] {
        let mut r = native_record();
        r["hec_ras"] = json!(release);
        let mut a = mixed();
        say(
            &mut a,
            RESULTS,
            "Program Version",
            "HEC-RAS 6.1.0 September 2021",
        );
        let mut b = a.clone();
        say(&mut b, RESULTS, "Program Version", "HEC-RAS 6.1 September");
        let paths = written(&a, &solver());
        recorded(&b, r, |path, _| {
            let c = compare_with_repeats(
                &paths.0[0],
                &paths.0[1],
                &[path],
                None,
                &AtomicBool::new(false),
                &|_| {},
            )
            .unwrap()
            .unwrap();
            assert_eq!(c.excluded.is_empty(), accepted);
            if !accepted {
                assert!(c.excluded[0].reason.contains(if release == "future" {
                    "not understood"
                } else {
                    "6.6"
                }));
            }
        });
    }
}

#[test]
fn an_unknown_or_mixed_matrix_solver_is_not_the_first_areas_solver() {
    for (second, want) in [("PARDISO", Known("Pardiso")), ("other", Unknown)] {
        let mut f = mixed();
        f.say(
            "Plan Data/Plan Parameters",
            "2D Matrix Solver",
            &[2],
            Values::Text(texts(&["PARDISO", second])),
        );
        f.say(SUMMARY, "Maximum WSEL Error", &[], Values::F32(vec![-0.5]));
        let c = both(&f, &mixed());
        assert_eq!(c.files[0].origin.file.solver, want);
        assert_eq!(c.files[0].origin.file.cross_section_error, Unknown);
    }
}

#[test]
fn a_log_with_unrecognised_lines_or_without_an_error_is_not_a_zero() {
    let mut f = mixed();
    log(
        &mut f,
        "The maximum cell wsel error was about 6 ft\nThe maximum storage area wsel error was ***",
    );
    let c = both(&f, &mixed());
    let a = &c.files[0].origin.file;
    assert_eq!(
        (a.cell_error, a.storage_area_error, a.steps_not_converged),
        (Unknown, Unknown, NotListed)
    );
    let b = &c.files[1].origin.file;
    assert_eq!(
        (b.cell_error, b.storage_area_error, b.steps_not_converged),
        (Missing, Missing, Missing)
    );
    f.put(LOG, &[1], Values::I32(vec![1]));
    assert_eq!(
        both(&f, &mixed()).files[0].origin.file.cell_error,
        Unreadable
    );
}

#[test]
fn errors_in_metres_keep_their_unit() {
    let mut f = mixed();
    say(&mut f, "", "Units System", "SI Units");
    f.say(SUMMARY, "Maximum WSEL Error", &[], Values::F32(vec![0.25]));
    log(
        &mut f,
        "The maximum cell wsel error was     0.12\nThe maximum storage area wsel error was     0.145",
    );
    let c = both(&f, &f);
    let a = &c.files[0].origin.file;
    let metres = |value| {
        Known(Distance {
            value,
            unit: Some("m"),
        })
    };
    assert_eq!(
        (a.cell_error, a.storage_area_error, a.cross_section_error),
        (metres(0.12), metres(0.145), metres(0.25))
    );
}

#[test]
fn a_placeholder_in_the_solution_alone_is_refused() {
    let mut f = solver();
    say(
        &mut f,
        SUMMARY,
        "Solution",
        "PLACEHOLDER - fast-unsteady P0 skeleton, no hydraulics computed",
    );
    assert!(tried(&mixed(), &f, None).is_err_and(|e| e.contains("placeholder")));
}

#[test]
fn a_missing_output_and_another_schema_cannot_claim_a_result() {
    for (key, v, why) in [
        ("output", Value::Null, RecordIssue::Unverified),
        ("schema", json!("other"), RecordIssue::UnknownSchema),
    ] {
        let mut r = engine_record();
        r[key] = v;
        assert_eq!(with_record(&solver(), r).files[0].origin.record, Err(why));
    }
}

#[test]
fn hash_failures_stay_distinct_from_an_old_record() {
    for mut r in [native_record(), engine_record()] {
        for (reason, want) in [
            ("read_failed", RecordIssue::Hash(HashIssue::ReadFailed)),
            ("stopped", RecordIssue::Hash(HashIssue::Stopped)),
        ] {
            r["result_sha256"] = Value::Null;
            r["result_hash_issue"] = json!(reason);
            assert_eq!(
                with_record(&mixed(), r.clone()).files[0].origin.record,
                Err(want)
            );
        }
    }
}

#[test]
fn an_oversized_record_is_not_read() {
    recorded(&mixed(), native_record(), |path, _| {
        let record = path.with_file_name("run.json");
        let mut file = fs::OpenOptions::new().append(true).open(&record).unwrap();
        use std::io::Write;
        let spaces = vec![b' '; 1024 * 1024];
        for _ in 0..64 {
            file.write_all(&spaces).unwrap();
        }
        drop(file);
        let r = inspect(path, &AtomicBool::new(false)).unwrap().unwrap();
        assert_eq!(r.origin.record, Err(RecordIssue::Unreadable));
    });
}

#[test]
fn a_link_cannot_supply_the_run_record() {
    recorded(&mixed(), native_record(), |path, _| {
        let actual = path.with_file_name("actual.json");
        let record = path.with_file_name("run.json");
        fs::rename(&record, &actual).unwrap();
        #[cfg(windows)]
        if let Err(e) = std::os::windows::fs::symlink_file(&actual, &record) {
            if e.raw_os_error() == Some(1314) {
                return;
            }
            panic!("{e}");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&actual, &record).unwrap();
        let r = inspect(path, &AtomicBool::new(false)).unwrap().unwrap();
        assert_eq!(r.origin.record, Err(RecordIssue::Unreadable));
    });
}

#[test]
fn a_message_does_not_end_the_table() {
    let mut f = mixed();
    say(
        &mut f,
        SUMMARY,
        "Time Stamp Solution Went Unstable",
        "Not Applicable",
    );
    log(
        &mut f,
        concat!(
            "Maximum iteration location\t\tRS\t WSEL\tERROR\tITERATIONS\n",
            "01JAN2024 22:10:00  River\tReach\t100\t5.23\t0.38\t20\n",
            "Solution solver went unstable, iteration 18 at 01JAN2024 22:10:10\n",
            "01JAN2024 22:10:20  River\tReach\t200\t5.63\t0.42\t20\n",
            "Finished Unsteady Flow Simulation\n"
        ),
    );
    let c = both(&f, &mixed());
    let r = &c.files[0].origin.file;
    assert_eq!(r.steps_not_converged, Known(2));
    assert_eq!(r.unstable, NotApplicable);
    let Known(at) = r.log_instability else {
        panic!()
    };
    assert_eq!(at.to_string(), "2024-01-01 22:10:10");
}

#[test]
fn every_feature_in_describe_has_a_name() {
    // Non-solver opt_in_keys in 0.7.0, 0.7.1 and the 0.7.2 trial.
    let keys = [
        "event.2d_rainfall",
        "plan.2d_adaptive_time_step",
        "plan.breach",
        "geometry.same_mesh_experimental",
        "geometry.coupled_bridges",
        "geometry.direct_1d_2d_interface",
        "plan.2d_equation_set",
        "geometry.2d_infiltration.courant",
        "geometry.2d_percent_impervious.courant",
        "event.2d_rainfall.straddling_step",
        "geometry.2d_infiltration_deficit_constant",
        "plan.2d_with_fv1d",
        "geometry.calibration_region_output.2d_diffusion_wave",
        "geometry.2d_infiltration.swe_elm",
        "geometry.calibration_region_output.2d_swe_elm",
        "bc.2d_normal_depth.swe_elm",
        "geometry.2d_multiple_areas",
        "geometry.2d_infiltration_green_ampt",
        "ic.prior_ws",
        "geometry.coupled_2d_multiple_areas",
        "structure.lateral_culvert_to_2d",
        "structure.lateral_gate_to_2d",
        "geometry.2d_bridges",
        "bc.2d_internal_line",
        "geometry.pool_network",
        "geometry.lateral_gate_and_culvert",
        "geometry.reach_pump",
        "structure.inline_gate_centerline",
        "native_iteration_cap",
        "dw.native_partial_structure_seeds",
        "geometry.modified_puls_experimental",
        "structure.bridge_curve_memory",
        "structure.inline_ic_native",
        "structure.inline_gate_regimes",
        "geometry.2d_ic_points",
        "plan.2d_adaptive_time_step.short_step",
        "bc.2d_precipitation_hydrograph",
        "ic.2d_startup_mode",
        "restart.write_time_name",
        "plan.weir_submergence_decay_exponent",
        "geometry.same_mesh_crest_above_last_knot",
        "run.slab_checkpoint",
        "plan.2d_advanced_convergence",
        "event.wind",
        "physics.swe_hll_tsg",
        "physics.swe_sx",
        "physics.ras2025_explicit",
    ];
    let mut f = solver();
    say(
        &mut f,
        RESULTS,
        "Fast Unsteady Provenance",
        &json!({"unqualified_features_used":keys.to_vec()}).to_string(),
    );
    let c = both(&f, &mixed());
    let Known(names) = &c.files[0].origin.file.permissions else {
        panic!()
    };
    assert_eq!(names.len(), keys.len());
    for (name, key) in names.iter().zip(keys) {
        assert!(
            !name.is_empty() && name != key && *name != "Unrecognised feature",
            "{key}"
        );
    }
}

#[test]
fn permissions_in_older_results_and_two_future_features() {
    let mut f = solver();
    say(
        &mut f,
        SUMMARY,
        "Fast Unsteady Unqualified Features Used",
        "geometry.pool_network",
    );
    let mut r = engine_record();
    r["report"]["provenance"]["granted"] = json!(["geometry.xyz", "geometry.abc"]);
    let c = with_record(&f, r);
    let origin = &c.files[0].origin;
    assert_eq!(origin.file.permissions, Known(texts(&["Pool network"])));
    assert_eq!(
        origin.record.as_ref().unwrap().permissions,
        Known(texts(&["geometry.xyz", "geometry.abc"]))
    );
}

#[test]
fn a_river_has_no_cells_ponds_or_solver_permissions() {
    let mut f = river(&TIMES, "02Jan2024 01:00:00", &[[0.; 2]; 4]);
    log(&mut f, "Finished Unsteady Flow Simulation");
    let c = both(&f, &mixed());
    let r = &c.files[0].origin.file;
    assert_eq!(
        (r.cell_error, r.storage_area_error),
        (NotApplicable, NotApplicable)
    );
    assert_eq!(r.permissions, NotApplicable);
    assert_eq!(r.rules, NotApplicable);
    assert_eq!(r.rain_scale, NotApplicable);
    assert_eq!(r.steps_redone, NotApplicable);
}

#[test]
fn a_newer_schema_is_distinct_from_damage() {
    for mut r in [native_record(), engine_record()] {
        r["schema"] = json!(r["schema"].as_str().unwrap().replace("/v1", "/v2"));
        let c = with_record(&mixed(), r);
        assert_eq!(c.files[0].origin.record, Err(RecordIssue::UnknownSchema));
    }
}

#[test]
fn local_clock_changes_do_not_change_elapsed_seconds() {
    let mut f = mixed();
    say(&mut f, SUMMARY, "Computation Time Total", "**:**:**");
    say(
        &mut f,
        SUMMARY,
        "Run Time Window",
        "14MAR2027 01:30:00 to 14MAR2027 05:30:00",
    );
    let mut g = f.clone();
    log(&mut g, "Unsteady Flow Computations  03:00:00");
    let c = both(&g, &f);
    assert_eq!(c.files[0].origin.file.computation_seconds, Known(10800.));
    assert_eq!(c.files[1].origin.file.computation_seconds, Unknown);
}

#[test]
fn a_missing_unit_does_not_erase_the_number() {
    let mut f = mixed();
    f.attributes
        .remove(&(String::new(), "Units System".to_owned()));
    log(&mut f, "The maximum storage area wsel error was     0.145");
    let paths = written(&f, &mixed());
    let r = inspect(&paths.0[0], &AtomicBool::new(false))
        .unwrap()
        .unwrap()
        .origin
        .file;
    assert!(matches!(
        r.storage_area_error,
        Known(Distance {
            value: 0.145,
            unit: None
        })
    ));
}

#[test]
fn geometry_alone_does_not_mean_sections_were_computed() {
    let mut f = mixed();
    f.say(SUMMARY, "Maximum WSEL Error", &[], Values::F32(vec![0.]));
    f.remove(&time("Cross Sections/Water Surface"));
    f.remove(&high("Cross Sections/Maximum Water Surface"));
    let paths = written(&f, &mixed());
    let r = inspect(&paths.0[0], &AtomicBool::new(false))
        .unwrap()
        .unwrap();
    assert_eq!(r.origin.file.cross_section_error, NotApplicable);
}

#[test]
fn an_incomplete_table_cannot_give_a_count_or_a_maximum() {
    let mut f = mixed();
    let table = "Maximum iteration location RS WSEL ERROR ITERATIONS\n01JAN2024 22:10:00  River\tReach\t100\t5.23\t0.38\t20\n";
    log(
        &mut f,
        &format!("{table}The maximum cell wsel error was 0.1"),
    );
    let mut g = f.clone();
    log(
        &mut g,
        &format!("{table}01JAN2024 22:10:20\nFinished Unsteady Flow Simulation"),
    );
    let c = both(&f, &g);
    assert_eq!(c.files[0].origin.file.cell_error, Unknown);
    for file in c.files {
        assert_eq!(file.origin.file.steps_not_converged, Unknown);
    }
}

fn messages(body: &str) -> ras_gui_core::validate::Run {
    let mut f = mixed();
    log(&mut f, body);
    both(&f, &f).files[0].origin.file.clone()
}

#[test]
fn issue110_unrecognised_instability_is_not_absent() {
    assert_eq!(
        messages("2D Solution went unstable").log_instability,
        Unknown
    );
}

const ROW: &str = "01JAN2024 22:10:00  Area\tCell #\t12\t5.23\t0.38\t20";
fn count_steps(column: &str, body: &str) -> ras_gui_core::validate::Fact<u64> {
    messages(&format!("Maximum iteration location {column} WSEL ERROR ITERATIONS\n{body}\nFinished Unsteady Flow Simulation")).steps_not_converged
}

#[test]
fn issue110_a_cell_row_without_the_label_counts() {
    assert_eq!(count_steps("Cell", &ROW.replace("\tCell #", "")), Known(1));
}

#[test]
fn issue110_time_step_messages_are_not_rows() {
    let next = ROW.replace("22:10:00", "22:10:20");
    assert_eq!(
        count_steps(
            "Cell",
            &format!("{ROW}\n01JAN2024 22:10:15 timestep = 15 (sec)\n{next}")
        ),
        Known(2)
    );
}

#[test]
fn issue110_discarded_trials_cannot_be_counted() {
    assert_eq!(
        count_steps("Cell", &format!("{ROW}\nOptimization trial # 2")),
        Unknown
    );
}

#[test]
fn issue110_future_permission_keeps_the_other_names() {
    let mut f = solver();
    say(
        &mut f,
        RESULTS,
        "Fast Unsteady Provenance",
        r#"{"unqualified_features_used":["event.wind","new_feature"]}"#,
    );
    assert_eq!(
        both(&f, &f).files[0].origin.file.permissions,
        Known(texts(&["Wind", "new_feature"]))
    );
}

#[test]
fn a_short_row_is_only_known_for_cells() {
    assert_eq!(count_steps("RS", &ROW.replace("\tCell #", "")), Unknown);
}

#[test]
fn issue110_wrong_column_count() {
    assert_eq!(
        count_steps("Cell", "01JAN2024 22:10:00  Area\t12\t0.38\t20"),
        Unknown
    );
}

#[test]
fn issue110_unrecognised_heading() {
    assert_eq!(count_steps("Station", ROW), Unknown);
}

#[test]
fn issue110_duplicate_maximum() {
    let line = "The maximum cell wsel error was 0.1\n";
    assert_eq!(messages(&line.repeat(2)).cell_error, Unknown);
}

#[test]
fn issue110_zero_cores() {
    let mut f = mixed();
    f.say(
        SUMMARY,
        "Maximum number of cores",
        &[],
        Values::I32(vec![0]),
    );
    assert_eq!(both(&f, &f).files[0].origin.file.cores, Unknown);
}

#[test]
fn issue110_instability_time_overrides_success() {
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
        "Time Stamp Solution Went Unstable",
        "01JAN2024 23:00:00",
    );
    assert_eq!(both(&f, &f).files[0].origin.file.finished, Known(false));
}

#[test]
fn issue110_a_short_read_is_refused() {
    let pair = written(&mixed(), &mixed());
    let [a, b] = &pair.0;
    let f = fs::OpenOptions::new().write(true).open(a).unwrap();
    f.set_len(4 << 20).unwrap();
    let er = compare(a, b, None, &AtomicBool::new(false), &|p| {
        if p > 0. {
            f.set_len(1 << 20).unwrap();
        }
    })
    .unwrap_err();
    assert!(er.reason.contains("cut off while"), "{er:?}");
}

#[test]
fn engine_072_reports_the_device_and_threads_that_did_the_work() {
    let mut v = engine_record();
    let report = &mut v["report"];
    report["engine_report"]["solver"] = json!("gpu-amg");
    report["threads"] = json!(1);
    report["execution_backend"] = json!("cpu_delegated");
    report["provenance"]["execution_target"] = json!("host");
    let c = with_record(&solver(), v);
    let r = c.files[0].origin.record.as_ref().unwrap();
    assert_eq!(r.cores, Known(1));
    assert_eq!(r.device, Known("processor only"));
    for (cpu, device) in [
        (None, "graphics card"),
        (Some(0), "graphics card"),
        (Some(2), "processor and graphics card"),
    ] {
        let mut v = engine_record();
        v["report"]["execution_backend"] = json!("hybrid");
        v["report"]["engine_report"]["gpu_amg"] =
            json!({"cpu_delegated_solves":cpu,"gpu_solves":120});
        let c = with_record(&solver(), v);
        assert_eq!(
            c.files[0].origin.record.as_ref().unwrap().device,
            Known(device)
        );
    }

    let mut old = engine_record();
    old["report"]["engine_report"] = json!({"solver":"native-skyline","run_s":0.0024531});
    let c = with_record(&solver(), old);
    assert_eq!(c.files[0].origin.record.as_ref().unwrap().cores, Missing);
}

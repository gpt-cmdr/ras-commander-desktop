//! A run record supplements the result only when the whole-file hash matches.
use super::*;
use crate::engine::{self, Record, Status};
use crate::native::NativeRun;

fn started(ms: Option<u64>) -> Fact<Moment> {
    Fact::read(ms, |ms| {
        i64::try_from(ms).ok().filter(|&v| v > 0).map(Moment)
    })
}

fn solver_record(r: &Record) -> Run {
    let report = &r.report;
    let engine = &report["engine_report"];
    let provenance = &report["provenance"];
    let args = &r.arguments;
    let (redone, kept) = r.step_counts();
    let follow = engine["converged_steps"].get("follow_ras_exactly");
    Run {
        program: Known(FAST),
        version: Fact::read(report.get("producer"), |s| {
            release_number(s.as_str()?.strip_prefix(PRODUCER)?, false)
        }),
        solver: Fact::read(
            r.solver().or_else(|| provenance["linear_solver"].as_str()),
            solver,
        ),
        requested_solver: Fact::read(r.asked(), solver),
        device: match report.get("execution_backend") {
            Some(v) => Fact::read(Some(v), |s| match s.as_str()? {
                "cpu" => Some("processor"),
                "cpu_delegated" => Some("processor only"),
                "hybrid" if r.solves("cpu_delegated_solves").is_some_and(|n| n > 0) => {
                    Some("processor and graphics card")
                }
                "gpu" | "hybrid" => Some("graphics card"),
                _ => None,
            }),
            None => Fact::read(provenance.get("execution_target"), |s| device(s.as_str()?)),
        },
        rain_scale: Fact::read(provenance.get("rain_scale"), Value::as_f64),
        // The command line only records the request.
        cores: Fact::read(
            report.get("threads").or_else(|| engine.get("threads")),
            |_| r.threads(),
        ),
        rules: match report.get("ruleset") {
            None => Fact::optional(r.solved_as().map(|v| v.flag())),
            rules => Fact::read(rules, |v| match v.as_str()? {
                "hecras_7_0" => Some("7.0"),
                "hecras_6_6" => Some("6.6"),
                _ => None,
            }),
        },
        follow_ras: match follow {
            Some(v) => Fact::read(Some(v), Value::as_bool),
            None => Fact::optional((!args.is_empty()).then(|| r.follows_ras())),
        },
        rules_allowed: Known(args.iter().any(|a| a == "--allow-unqualified-ruleset")),
        permissions: grants(provenance.get("granted")),
        started_utc: started(r.started_unix.checked_mul(1000)),
        wall_seconds: Fact::read(r.wall_seconds, |s| (s >= 0.).then_some(s)),
        computation_seconds: Fact::read(r.compute_seconds(), |s| (s >= 0.).then_some(s)),
        slim: Fact::read(report.get("output_profile"), |v| match v.as_str()? {
            "full" => Some(false),
            s if s.starts_with("fim-slim") => Some(true),
            _ => None,
        }),
        finished: Fact::read(report.get("solution"), |v| {
            (v == "computed").then_some(true)
        }),
        steps_redone: Fact::optional(redone),
        steps_not_converged: Fact::optional(kept),
        ..Run::default()
    }
}

pub(in crate::validate) fn read(path: &Path, digest: [u8; 32]) -> Got<Result<Run, RecordIssue>> {
    use RecordIssue::*;
    let bytes = match engine::run_bytes(&path.with_file_name("run.json")) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Err(Absent)),
        Err(_) => return Ok(Err(Unreadable)),
    };
    let tied = |hash, issue| match issue {
        Some(why) => Err(Hash(why)),
        None if hash == Some(digest) => Ok(()),
        None => Err(Unverified),
    };
    if let Some(r) = NativeRun::parse(&bytes) {
        if r.status() != Status::Written {
            return Ok(Err(Unverified));
        }
        return Ok(tied(r.result_sha256, r.result_hash_issue).map(|_| Run {
            version: Fact::read((!r.hec_ras.is_empty()).then_some(&r.hec_ras), |v| {
                release_number(v, true)
            }),
            mesh_kept: r.mesh_kept,
            started_utc: started(Some(r.started_ms)),
            wall_seconds: Fact::read(r.seconds, |s| (s >= 0.).then_some(s)),
            slim: Known(false),
            ..Run::hec()
        }));
    }
    let Some(r) = Record::parse(&bytes).filter(|r| r.schema == engine::SCHEMA) else {
        #[derive(serde::Deserialize)]
        struct Header {
            schema: String,
        }
        return Ok(Err(match serde_json::from_slice::<Header>(&bytes) {
            Ok(h) if !matches!(h.schema.as_str(), engine::SCHEMA | NativeRun::SCHEMA) => {
                UnknownSchema
            }
            _ => Unreadable,
        }));
    };
    if r.status != Status::Written || r.output.is_none() {
        return Ok(Err(Unverified));
    }
    if let Err(why) = tied(r.result_sha256, r.result_hash_issue) {
        return Ok(Err(why));
    }
    if r.report["placeholder"] == true || r.report["solution"] == "placeholder" {
        return Err(no_result(path));
    }
    Ok(Ok(solver_record(&r)))
}

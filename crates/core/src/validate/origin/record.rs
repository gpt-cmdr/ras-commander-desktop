//! A run record supplements the result only when the whole-file hash matches.
use super::*;
use crate::engine::{self, Record, Status};
use crate::native::NativeRun;
use crate::validate::HashIssue;
use std::io::Read;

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
    let rules = match report.get("ruleset") {
        Some(v) => match v.as_str() {
            Some("hecras_7_0") => Known("7.0"),
            Some("hecras_6_6") => Known("6.6"),
            _ => Unknown,
        },
        None => Fact::optional(r.solved_as().map(engine::Version::flag)),
    };
    let grants = match provenance.get("granted") {
        Some(v) => Fact::read(Some(v), |v| {
            Some(permissions(v.as_array()?.iter().filter_map(Value::as_str)))
        }),
        None if args.is_empty() => Missing,
        None => Known(permissions(
            args.windows(2)
                .filter(|a| a[0] == "--allow-unqualified-feature")
                .map(|a| a[1].as_str()),
        )),
    };
    let follow = engine["converged_steps"].get("follow_ras_exactly");
    let threads = args.windows(2).find(|a| a[0] == "--threads");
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
        device: Fact::read(provenance.get("execution_target"), |s| device(s.as_str()?)),
        rain_scale: Fact::read(provenance.get("rain_scale"), Value::as_f64),
        cores: match engine.get("threads") {
            Some(v) => Fact::read(Some(v), |v| v.as_u64().filter(|&n| n > 0)),
            None => Fact::read(threads, |a| a[1].parse().ok().filter(|&n| n > 0)),
        },
        rules,
        follow_ras: match follow {
            Some(v) => Fact::read(Some(v), Value::as_bool),
            None => Fact::optional((!args.is_empty()).then(|| r.follows_ras())),
        },
        rules_allowed: Fact::optional(
            (!args.is_empty()).then(|| args.iter().any(|a| a == "--allow-unqualified-ruleset")),
        ),
        permissions: grants,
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

fn bytes(path: &Path) -> Result<Vec<u8>, RecordIssue> {
    use RecordIssue::*;
    let record = path.with_file_name("run.json");
    let limit = crate::META_BYTES as u64;
    let info = record.symlink_metadata().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Absent,
        _ => Unreadable,
    })?;
    if !info.is_file() || info.len() > limit {
        return Err(Unreadable);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(record)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|_| Unreadable)?;
    if bytes.len() as u64 > limit {
        return Err(Unreadable);
    }
    Ok(bytes)
}

pub(in crate::validate) fn read(path: &Path, digest: [u8; 32]) -> Got<Result<Run, RecordIssue>> {
    use RecordIssue::*;
    let bytes = match bytes(path) {
        Ok(b) => b,
        Err(e) => return Ok(Err(e)),
    };
    let tied = |hash, issue| match issue {
        Some(HashIssue::Stopped) => Err(HashStopped),
        Some(HashIssue::ReadFailed) => Err(HashFailed),
        None if hash == Some(digest) => Ok(()),
        None => Err(Unverified),
    };
    if let Some(r) = NativeRun::parse(&bytes) {
        if r.status() != Status::Written {
            return Ok(Err(Unverified));
        }
        return Ok(tied(r.result_sha256, r.result_hash_issue).map(|_| Run {
            program: Known(HEC),
            version: Fact::read(Some(r.hec_ras.as_str()).filter(|s| !s.is_empty()), version),
            started_utc: started(Some(r.started_ms)),
            wall_seconds: Fact::read(r.seconds, |s| (s >= 0.).then_some(s)),
            slim: Known(false),
            ..Run::default()
        }));
    }
    let Ok(r) = serde_json::from_slice::<Record>(&bytes) else {
        return Ok(Err(Unreadable));
    };
    if r.schema != engine::SCHEMA || r.status != Status::Written || r.output.is_none() {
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

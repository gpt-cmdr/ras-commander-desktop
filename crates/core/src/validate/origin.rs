//! Evidence carried by a result, and by a record of these exact bytes.
//! Only recognised values leave the reader. Titles, paths, logs and free text stay out.
use super::job::{Got, Not, stopped};
use super::read::{File, number, texts};
use super::{Moment, ROOM, Refused, ResultFile, identity};
use crate::engine::{self, Record, Solver, Status};
use crate::native::NativeRun;
use ras_commander_fast_hdf::hdf::DecodeBudget;
use ras_commander_fast_hdf::hdf::metadata::TypedAttribute;
use ras_commander_fast_hdf::hdf::time::parse_hec_stamp;
use serde_json::Value;
use std::fmt;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const HEC: &str = "HEC-RAS";
const FAST: &str = "Fast Unsteady Engine";
const PRODUCER: &str = "ras-commander-fast-unsteady";

#[derive(Clone, Debug, PartialEq)]
pub struct Origin {
    pub file: Run,
    /// Only a record beside the file with a matching whole-file hash.
    pub record: Option<Run>,
}

/// What one source says. Missing fields mean "not recorded", including the step counts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub program: Option<&'static str>,
    pub version: Option<String>,
    pub solver: Option<&'static str>,
    pub follow_ras: Option<bool>,
    pub rules: Option<&'static str>,
    pub physics: Option<&'static str>,
    pub rules_allowed: Option<bool>,
    pub permissions: Option<Vec<&'static str>>,
    pub features_used: Option<Vec<&'static str>>,
    pub rain_scale: Option<f64>,
    pub cores: Option<u64>,
    pub device: Option<&'static str>,
    /// Local clock in the HDF, UTC in a run record.
    pub started: Option<Moment>,
    pub seconds: Option<f64>,
    pub slim: Option<bool>,
    pub finished: Option<bool>,
    pub unstable: Option<Moment>,
    /// In the length unit of the result.
    pub largest_error: Option<f64>,
    pub steps_not_converged: Option<u64>,
    pub steps_redone: Option<u64>,
}

/// Inspect one result without starting a comparison. None if cancelled.
pub fn inspect(path: &Path, cancel: &AtomicBool) -> Result<Option<ResultFile>, Refused> {
    let read = || -> Got<ResultFile> {
        stopped(cancel)?;
        let budget = DecodeBudget::new(ROOM as u64 / 2, Duration::from_secs(10))
            .map_err(|e| e.to_string())?;
        let file = File::open(path, 0, budget.into(), ROOM / 16, cancel)?;
        let found = identity::hashes(&[&file], cancel, true).remove(0)?;
        file.unchanged()?;
        Ok(found)
    };
    let result = read();
    if stopped(cancel).is_err() {
        Ok(None)
    } else {
        result.map(Some).map_err(Into::into)
    }
}

fn text<'a>(attrs: &'a [TypedAttribute], name: &str) -> &'a str {
    texts(attrs, name).first().map_or("", |t| t.trim())
}

pub(super) fn placeholder(results: &[TypedAttribute], summary: &[TypedAttribute]) -> bool {
    let key = "Fast Unsteady Placeholder";
    text(results, key).eq_ignore_ascii_case("true")
        || text(results, key) == "1"
        || number(results, key) == Some(1.)
        || text(summary, "Solution").starts_with("PLACEHOLDER")
}

pub(super) fn no_result(path: &Path) -> Not {
    format!(
        "{} is a solver placeholder. It holds no computed results.",
        path.display()
    )
    .into()
}

fn version(value: &str) -> Option<String> {
    let mut words = value.split_whitespace();
    let release = words.next()?;
    // The month of release is not a version. Don't collapse a preview into a final release.
    if let Some(month) = words.next() {
        let year = words.next()?;
        if !matches!(
            month,
            "January"
                | "February"
                | "March"
                | "April"
                | "May"
                | "June"
                | "July"
                | "August"
                | "September"
                | "October"
                | "November"
                | "December"
        ) || year.len() != 4
            || !year.bytes().all(|b| b.is_ascii_digit())
            || words.next().is_some()
        {
            return None;
        }
    }
    let mut parts = release.split('.');
    ((2..=4).contains(&parts.clone().count())
        && parts.all(|p| !p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit())))
    .then(|| release.to_owned())
}

fn time(value: &str) -> Option<Moment> {
    Some(Moment(
        parse_hec_stamp(value).ok()?.timestamp.ms_since_epoch(),
    ))
}

fn duration(value: &str) -> Option<f64> {
    let mut parts = value.split(':');
    let mut next = || parts.next()?.parse::<u32>().ok();
    let (h, m, s) = (next()?, next()?, next()?);
    (parts.next().is_none() && m < 60 && s < 60)
        .then(|| f64::from(h) * 3600. + f64::from(m * 60 + s))
}

fn count(attrs: &[TypedAttribute], name: &str) -> Option<u64> {
    if let Some(n) = number(attrs, name) {
        return (n.fract() == 0. && (0.0..=u32::MAX as f64).contains(&n)).then_some(n as u64);
    }
    text(attrs, name).parse().ok()
}

fn device(target: &str) -> Option<&'static str> {
    match target {
        "host" | "cpu" => Some("processor"),
        "gpu" | "cuda" | "device" => Some("graphics card"),
        _ => None,
    }
}

fn feature(key: &str) -> &'static str {
    crate::refusals::feature_text(key).unwrap_or("Unrecognised feature")
}

impl Run {
    pub(super) fn read(
        results: &[TypedAttribute],
        summary: &[TypedAttribute],
        plan: &[TypedAttribute],
        root: &[TypedAttribute],
    ) -> Self {
        let name = text(results, "Program Name");
        let release = text(results, "Program Version");
        let solution = text(summary, "Solution");
        let mut run = Self {
            finished: match solution {
                "Unsteady Finished Successfully" => Some(true),
                "Unsteady Went Unstable" | "Unsteady Failed" | "Unsteady Stopped" => Some(false),
                _ => None,
            },
            ..Self::default()
        };
        // The solver can inherit HEC-RAS's file format, plan, error, cores and clock.
        // Its production markers take precedence even when the other labels remain.
        if name.starts_with(PRODUCER)
            || release.starts_with(PRODUCER)
            || results
                .iter()
                .chain(summary)
                .any(|a| a.name.starts_with("Fast Unsteady "))
        {
            run.program = Some(FAST);
            let p: Value =
                serde_json::from_str(text(results, "Fast Unsteady Provenance")).unwrap_or_default();
            run.version = [
                text(results, "Fast Unsteady Producer"),
                release,
                p["producer"].as_str().unwrap_or_default(),
            ]
            .into_iter()
            .find_map(|s| version(s.strip_prefix(PRODUCER)?));
            run.solver = Solver::from_flag(text(results, "Fast Unsteady Solver"))
                .or_else(|| Solver::from_flag(p["linear_solver"].as_str()?))
                .map(Solver::label);
            run.device = device(text(results, "Fast Unsteady Execution Target"))
                .or_else(|| device(p["execution_target"].as_str()?));
            run.rain_scale = p["rain_scale"]
                .as_f64()
                .or_else(|| number(summary, "Fast Unsteady Rain Scale"));
            run.physics = match p["physics"]
                .as_str()
                .unwrap_or(text(summary, "Fast Unsteady Physics"))
            {
                "hecras-702" => Some("7.0.2"),
                "hecras-66" => Some("6.6"),
                _ => None,
            };
            run.features_used = p["unqualified_features_used"]
                .as_array()
                .map(|keys| keys.iter().filter_map(Value::as_str).map(feature).collect());
            let key = "Fast Unsteady Redone Steps";
            run.steps_redone = count(summary, key).or_else(|| count(results, key));
            return run;
        }
        if matches!(name, "HEC-RAS" | "HEC-RAS - River Analysis System")
            || (name.is_empty() && release.starts_with("HEC-RAS "))
        {
            run.program = Some(HEC);
            let source = if release.is_empty() {
                text(root, "File Version")
            } else {
                release
            };
            run.version = version(source.strip_prefix(HEC).unwrap_or(source));
            run.device = Some("processor");
            let solvers = texts(plan, "2D Matrix Solver");
            run.solver = match solvers
                .first()
                .filter(|s| solvers.iter().all(|other| other == *s))
                .map(String::as_str)
                .unwrap_or_default()
            {
                "Pardiso" | "PARDISO" => Some("Pardiso"),
                "SOR" => Some("SOR"),
                _ => None,
            };
        }
        run.started = text(summary, "Run Time Window")
            .split_once(" to ")
            .and_then(|(s, _)| time(s));
        run.seconds = duration(text(summary, "Computation Time Total"));
        run.cores = count(summary, "Maximum number of cores").filter(|&n| n > 0);
        run.largest_error = number(summary, "Maximum WSEL Error").filter(|v| *v >= 0.);
        run.unstable = time(text(summary, "Time Stamp Solution Went Unstable"));
        if run.unstable.is_some() {
            run.finished = Some(false);
        }
        run
    }

    fn solver_record(r: &Record) -> Self {
        let report = &r.report;
        let (steps_redone, steps_not_converged) = r.step_counts();
        let args = &r.arguments;
        let rules = match report["ruleset"].as_str() {
            Some("hecras_7_0") => Some("7.0"),
            Some("hecras_6_6") => Some("6.6"),
            _ => r.solved_as().map(engine::Version::flag),
        };
        let provenance = &report["provenance"];
        let permissions = provenance["granted"]
            .as_array()
            .map(|keys| keys.iter().filter_map(Value::as_str).map(feature).collect())
            .or_else(|| {
                (!args.is_empty()).then(|| {
                    args.windows(2)
                        .filter(|a| a[0] == "--allow-unqualified-feature")
                        .map(|a| feature(&a[1]))
                        .collect()
                })
            });
        Self {
            program: Some(FAST),
            version: report["producer"]
                .as_str()
                .and_then(|s| version(s.strip_prefix(PRODUCER)?)),
            solver: r
                .solver()
                .or_else(|| provenance["linear_solver"].as_str())
                .and_then(Solver::from_flag)
                .map(Solver::label),
            device: provenance["execution_target"].as_str().and_then(device),
            rain_scale: provenance["rain_scale"].as_f64(),
            cores: report["engine_report"]["threads"]
                .as_u64()
                .or_else(|| {
                    args.windows(2).find(|a| a[0] == "--threads")?[1]
                        .parse()
                        .ok()
                })
                .filter(|&n| n > 0),
            rules,
            follow_ras: report["engine_report"]["converged_steps"]["follow_ras_exactly"]
                .as_bool()
                .or_else(|| (!args.is_empty()).then(|| r.follows_ras())),
            rules_allowed: (!args.is_empty())
                .then(|| args.iter().any(|a| a == "--allow-unqualified-ruleset")),
            permissions,
            started: r.started_unix.checked_mul(1000).and_then(started),
            seconds: r.wall_seconds.filter(|s| *s >= 0.),
            slim: match report["output_profile"].as_str() {
                Some("full") => Some(false),
                Some(s) if s.starts_with("fim-slim") => Some(true),
                _ => None,
            },
            finished: (report["solution"] == "computed").then_some(true),
            steps_redone,
            steps_not_converged,
            ..Self::default()
        }
    }
}

fn started(ms: u64) -> Option<Moment> {
    i64::try_from(ms).ok().filter(|&ms| ms > 0).map(Moment)
}

pub(super) fn record(path: &Path, digest: [u8; 32]) -> Got<Option<Run>> {
    let Some(folder) = path.parent() else {
        return Ok(None);
    };
    let record = folder.join("run.json");
    let limit = crate::META_BYTES as u64;
    if !record
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= limit)
    {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    if std::fs::File::open(record)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .is_err()
        || bytes.len() as u64 > limit
    {
        return Ok(None);
    }
    if let Some(r) = NativeRun::parse(&bytes) {
        if r.status() != Status::Written || r.result_sha256 != Some(digest) {
            return Ok(None);
        }
        return Ok(Some(Run {
            program: Some(HEC),
            version: version(&r.hec_ras),
            started: started(r.started_ms),
            seconds: r.seconds.filter(|s| *s >= 0.),
            slim: Some(false),
            ..Run::default()
        }));
    }
    let Ok(r) = serde_json::from_slice::<Record>(&bytes) else {
        return Ok(None);
    };
    if r.schema != engine::SCHEMA
        || r.status != Status::Written
        || r.output.is_none()
        || r.result_sha256 != Some(digest)
    {
        return Ok(None);
    }
    if r.report["placeholder"] == true || r.report["solution"] == "placeholder" {
        return Err(no_result(path));
    }
    Ok(Some(Run::solver_record(&r)))
}

impl Origin {
    fn hec_version(&self, which: &str) -> Got<&str> {
        if self.file.program == Some(FAST)
            || self
                .record
                .as_ref()
                .is_some_and(|r| r.program == Some(FAST))
        {
            return Err(format!(
                "The {which} names the {FAST} as its writer. Only HEC-RAS results count as repeats."
            )
            .into());
        }
        if self.file.program == Some(HEC)
            && let Some(version) = self.file.version.as_deref()
        {
            if let Some(other) = self.record.as_ref().and_then(|r| r.version.as_deref())
                && other != version
            {
                return Err(format!(
                    "The {which} says HEC-RAS {version} and its run record says HEC-RAS {other}."
                )
                .into());
            }
            return Ok(version);
        }
        Err(format!("Which version of HEC-RAS wrote the {which} is unknown.").into())
    }

    pub(super) fn check_repeat(&self, other: &Self) -> Got<()> {
        let first = self.hec_version("first result")?;
        let next = other.hec_version("repeat")?;
        if first != next {
            return Err(format!(
                "The repeat is from HEC-RAS {next} and the first result from HEC-RAS {first}."
            )
            .into());
        }
        Ok(())
    }

    pub fn source(&self) -> &'static str {
        match self.record {
            Some(_) => "Made here, with its run record",
            None => "as found: which files it was made from isn't recorded",
        }
    }
}

// Show both sources when they differ. A clock time in the file has no time zone.
impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}", self.source())?;
        let blank = Run::default();
        let a = &self.file;
        let b = self.record.as_ref().unwrap_or(&blank);
        let yes = |v: bool| if v { "yes" } else { "no" };
        let list = |keys: &Vec<&str>| {
            if keys.is_empty() {
                "0".to_string()
            } else {
                keys.join(" ")
            }
        };
        fn line<T: fmt::Display + PartialEq>(
            f: &mut fmt::Formatter<'_>,
            label: &str,
            file: Option<T>,
            record: Option<T>,
        ) -> fmt::Result {
            write!(f, "{label}: ")?;
            match (file, record) {
                (Some(x), Some(y)) if x != y => writeln!(f, "file {x}, run record {y}"),
                (Some(x), _) | (_, Some(x)) => writeln!(f, "{x}"),
                _ => writeln!(f, "not recorded"),
            }
        }
        line(f, "Program", a.program, b.program)?;
        line(f, "Version", a.version.as_ref(), b.version.as_ref())?;
        line(f, "Solver", a.solver, b.solver)?;
        line(
            f,
            "Follow HEC-RAS exactly",
            a.follow_ras.map(yes),
            b.follow_ras.map(yes),
        )?;
        line(f, "HEC-RAS rules", a.rules, b.rules)?;
        line(f, "HEC-RAS physics", a.physics, b.physics)?;
        line(
            f,
            "Permission to use these rules",
            a.rules_allowed.map(yes),
            b.rules_allowed.map(yes),
        )?;
        line(
            f,
            "Permissions",
            a.permissions.as_ref().map(list),
            b.permissions.as_ref().map(list),
        )?;
        line(
            f,
            "Features used with permission",
            a.features_used.as_ref().map(list),
            b.features_used.as_ref().map(list),
        )?;
        line(f, "Rain multiplier", a.rain_scale, b.rain_scale)?;
        line(f, "Cores", a.cores, b.cores)?;
        line(f, "Processor or graphics card", a.device, b.device)?;
        line(
            f,
            "Started",
            a.started.map(|m| m.to_string()),
            b.started.map(|m| format!("{m} UTC")),
        )?;
        line(f, "Duration in seconds", a.seconds, b.seconds)?;
        line(f, "Slimmed", a.slim.map(yes), b.slim.map(yes))?;
        line(f, "Finished", a.finished.map(yes), b.finished.map(yes))?;
        line(f, "Went unstable", a.unstable, b.unstable)?;
        line(
            f,
            "Largest water surface error",
            a.largest_error,
            b.largest_error,
        )?;
        line(
            f,
            "Steps that did not converge",
            a.steps_not_converged,
            b.steps_not_converged,
        )?;
        line(f, "Steps done again", a.steps_redone, b.steps_redone)
    }
}

//! What the file says, kept separately from a record of the same bytes.
//! Free text can contain private names. Only recognised values leave this reader.
use super::job::{Got, Not, stopped};
use super::read::{File, number, texts};
use super::{Moment, ROOM, Refused, ResultFile, identity};
use crate::engine::Solver;
use ras_commander_fast_hdf::hdf::DecodeBudget;
use ras_commander_fast_hdf::hdf::metadata::TypedAttribute;
use ras_commander_fast_hdf::hdf::time::parse_hec_stamp;
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

mod messages;
mod record;
pub(super) use record::read as record;
const HEC: &str = "HEC-RAS";
const FAST: &str = "Fast Unsteady Engine";
const PRODUCER: &str = "ras-commander-fast-unsteady";

#[derive(Clone, Debug, PartialEq)]
pub struct Origin {
    pub file: Run,
    pub record: Result<Run, RecordIssue>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordIssue {
    Absent,
    /// There is a record but it cannot be tied to these bytes.
    Unverified,
    Unreadable,
    HashFailed,
    HashStopped,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Fact<T> {
    #[default]
    Missing,
    Known(T),
    /// Present, but in a form we don't recognise.
    Unknown,
    Unreadable,
    NotApplicable,
    /// A readable log has no line for this value.
    NotListed,
}
use Fact::*;

impl<T> Fact<T> {
    fn read<V>(input: Option<V>, parse: impl FnOnce(V) -> Option<T>) -> Self {
        match input {
            None => Missing,
            Some(v) => parse(v).map_or(Unknown, Known),
        }
    }
    fn optional(value: Option<T>) -> Self {
        value.map_or(Missing, Known)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Distance {
    pub value: f64,
    /// ft or m, as stated in the result.
    pub unit: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub program: Fact<&'static str>,
    pub version: Fact<String>,
    pub solver: Fact<&'static str>,
    pub requested_solver: Fact<&'static str>,
    pub follow_ras: Fact<bool>,
    pub rules: Fact<&'static str>,
    pub rules_allowed: Fact<bool>,
    pub permissions: Fact<Vec<&'static str>>,
    pub rain_scale: Fact<f64>,
    pub cores: Fact<u64>,
    pub device: Fact<&'static str>,
    pub started_local: Fact<Moment>,
    pub started_utc: Fact<Moment>,
    pub computation_seconds: Fact<f64>,
    pub wall_seconds: Fact<f64>,
    pub slim: Fact<bool>,
    pub finished: Fact<bool>,
    pub unstable: Fact<Moment>,
    pub cross_section_error: Fact<Distance>,
    pub cell_error: Fact<Distance>,
    pub storage_area_error: Fact<Distance>,
    pub steps_not_converged: Fact<u64>,
    pub steps_redone: Fact<u64>,
}
/// Inspect one result without starting a comparison. None if cancelled.
pub fn inspect(path: &Path, cancel: &AtomicBool) -> Result<Option<ResultFile>, Refused> {
    let read = || -> Got<ResultFile> {
        stopped(cancel)?;
        let budget = DecodeBudget::new(ROOM as u64 / 2, Duration::from_secs(10))
            .map_err(|e| e.to_string())?;
        let file = File::open(path, 0, budget.into(), ROOM / 16, cancel)?;
        inspected(&file, cancel)
    };
    let result = read();
    if stopped(cancel).is_err() {
        Ok(None)
    } else {
        result.map(Some).map_err(Into::into)
    }
}

fn inspected(file: &File, cancel: &AtomicBool) -> Got<ResultFile> {
    let found = identity::hashes(&[file], cancel, true).remove(0)?;
    file.unchanged()?;
    Ok(found)
}

fn text<'a>(attrs: &'a [TypedAttribute], name: &str) -> Option<&'a str> {
    attrs.iter().find(|a| a.name == name)?;
    Some(texts(attrs, name).first().map_or("", |s| s.trim()))
}

pub(super) fn placeholder(results: &[TypedAttribute], summary: &[TypedAttribute]) -> bool {
    text(results, "Fast Unsteady Placeholder") == Some("TRUE")
        || text(summary, "Solution").is_some_and(|s| s.starts_with("PLACEHOLDER"))
}

pub(super) fn no_result(path: &Path) -> Not {
    format!(
        "{} is a solver placeholder. It holds no computed results.",
        path.display()
    )
    .into()
}

fn version(input: &str) -> Option<String> {
    release_number(input, true)
}

fn release_number(input: &str, hec: bool) -> Option<String> {
    let mut words = input.split_whitespace();
    let release = words.next()?;
    let numeric = release.strip_suffix("-exp").unwrap_or(release);
    let digits = |s: &str| !s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit());
    let mut parts = numeric.split('.');
    if !(2..=4).contains(&parts.clone().count()) || !parts.all(digits) {
        return None;
    }
    let mut v = release.to_string();
    if hec && numeric == release && numeric.matches('.').count() == 2 && numeric.ends_with(".0") {
        v.truncate(v.len() - 2);
    }
    let mut suffix = words.next();
    if let Some(stage @ ("Beta" | "Alpha" | "RC")) = suffix {
        let n = words.next()?;
        if !digits(n) {
            return None;
        }
        v = format!("{v} {stage} {n}");
        suffix = words.next();
    }
    let months =
        "January February March April May June July August September October November December";
    if let Some(month) = suffix
        && (!months.split_whitespace().any(|m| m == month)
            || words.next().is_some_and(|y| y.len() != 4 || !digits(y))
            || words.next().is_some())
    {
        return None;
    }
    Some(v)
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

fn count(attrs: &[TypedAttribute], name: &str) -> Fact<u64> {
    Fact::read(text(attrs, name), |s| {
        let n = number(attrs, name).or_else(|| s.parse().ok())?;
        (n.fract() == 0. && (0.0..=u32::MAX as f64).contains(&n)).then_some(n as u64)
    })
}

fn solver(key: &str) -> Option<&'static str> {
    match key {
        "native-skyline" => Some("1D skyline"),
        _ => Solver::from_flag(key).map(Solver::label),
    }
}

fn device(target: &str) -> Option<&'static str> {
    match target {
        "host" => Some("processor"),
        "cuda-resident" => Some("graphics card"),
        _ => None,
    }
}

// Choosing a solver grants its own keys. They are not permissions for features of the plan.
fn permissions<'a>(keys: impl Iterator<Item = &'a str>) -> Vec<&'static str> {
    let mut names = Vec::new();
    for key in keys {
        let name = match key {
            k if k.starts_with("solver.") => continue,
            "geometry.2d_bridges" => "2D bridges",
            "plan.breach" => "A structure that breaches",
            "physics.ras2025_explicit" => "RAS 2025 explicit",
            "geometry.direct_1d_2d_interface" => "Direct 1D and 2D connection",
            "geometry.same_mesh_connection" | "geometry.same_mesh_connection_lines" => {
                "Connection within a 2D area"
            }
            "geometry.storage_areas" => "Storage areas",
            "geometry.structures" => "Hydraulic structures",
            "geometry.coupled_bridges" => "Bridges in a coupled model",
            "geometry.sa_2d_connections" => "Storage area and 2D connections",
            "geometry.river_crossings" => "River crossings",
            "geometry.coupled_2d_multiple_areas" => "Multiple coupled 2D areas",
            "physics.swe_sx" => "SWE-SX",
            "geometry.2d_multiple_areas" => "Multiple 2D areas",
            "plan.2d_adaptive_time_step" => "Adaptive time step",
            "plan.2d_equation_set" => "2D equation set",
            "plan.flow_roughness_factors" => "Flow roughness factors",
            "ic.restart_file" => "Restart file",
            _ => "Unrecognised feature",
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

impl Run {
    pub(super) fn read(
        results: &[TypedAttribute],
        summary: &[TypedAttribute],
        plan: Got<Vec<TypedAttribute>>,
        root: &[TypedAttribute],
    ) -> Self {
        let name = text(results, "Program Name");
        let release = text(results, "Program Version");
        let fast = name
            .into_iter()
            .chain(release)
            .any(|s| s.starts_with(PRODUCER))
            || results
                .iter()
                .chain(summary)
                .any(|a| a.name.starts_with("Fast Unsteady "));
        let mut run = Self {
            finished: Fact::read(text(summary, "Solution"), |s| match s {
                "Unsteady Finished Successfully" => Some(true),
                "Unsteady Went Unstable" => Some(false),
                _ => None,
            }),
            unstable: match text(summary, "Time Stamp Solution Went Unstable") {
                Some("Not Applicable") => NotApplicable,
                stamp => Fact::read(stamp, time),
            },
            ..Self::default()
        };
        if matches!(run.unstable, Known(_)) {
            run.finished = Known(false)
        }
        if fast {
            run.program = Known(FAST);
            let provenance = text(results, "Fast Unsteady Provenance");
            let p: Value = provenance
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default();
            let producer = text(results, "Fast Unsteady Producer")
                .or_else(|| release.filter(|s| s.starts_with(PRODUCER)))
                .or_else(|| p["producer"].as_str());
            run.version = Fact::read(producer, |s| {
                release_number(s.strip_prefix(PRODUCER)?, false)
            });
            run.solver = Fact::read(
                text(results, "Fast Unsteady Solver").or_else(|| p["linear_solver"].as_str()),
                solver,
            );
            run.device = Fact::read(
                text(results, "Fast Unsteady Execution Target")
                    .or_else(|| p["execution_target"].as_str()),
                device,
            );
            run.permissions = Fact::read(p.get("unqualified_features_used"), |v| {
                Some(permissions(v.as_array()?.iter().filter_map(Value::as_str)))
            });
            if provenance.is_some() && !p.is_object() {
                run.permissions = Unreadable
            }
            run.rain_scale = Fact::read(p.get("rain_scale"), Value::as_f64);
            if run.rain_scale == Missing {
                run.rain_scale = Fact::read(text(summary, "Fast Unsteady Rain Scale"), |_| {
                    number(summary, "Fast Unsteady Rain Scale")
                });
            }
            run.rules = Fact::read(
                p["physics"]
                    .as_str()
                    .or_else(|| text(summary, "Fast Unsteady Physics")),
                |s| match s {
                    "hecras-702" => Some("7.0"),
                    "hecras-66" => Some("6.6"),
                    "ras2025-explicit" => Some("RAS 2025 explicit"),
                    _ => None,
                },
            );
            let key = "Fast Unsteady Redone Steps";
            run.steps_redone = count(summary, key);
            if run.steps_redone == Missing {
                run.steps_redone = count(results, key);
            }
            // The engine writes an empty clock and the plan's core setting, not elapsed time or usage.
            return run;
        }
        if matches!(name, Some("HEC-RAS" | "HEC-RAS - River Analysis System"))
            || name.is_none() && release.is_some_and(|s| s.starts_with("HEC-RAS "))
        {
            run.program = Known(HEC);
            run.version = Fact::read(release.or_else(|| text(root, "File Version")), |s| {
                version(s.strip_prefix(HEC).unwrap_or(s))
            });
            run.device = Known("processor");
            run.solver = match plan {
                Err(_) => Unreadable,
                Ok(plan) => {
                    let solvers = texts(&plan, "2D Matrix Solver");
                    Fact::read(text(&plan, "2D Matrix Solver"), |s| match s {
                        "Pardiso" | "PARDISO"
                            if solvers.iter().all(|v| v.eq_ignore_ascii_case(s)) =>
                        {
                            Some("Pardiso")
                        }
                        _ => None,
                    })
                }
            };
        } else if name.is_some() || release.is_some() {
            run.program = Unknown;
            run.version = Unknown
        }
        let window = text(summary, "Run Time Window");
        let span = window.and_then(|s| s.split_once(" to "));
        run.started_local = Fact::read(window, |_| time(span?.0));
        run.computation_seconds = Fact::read(text(summary, "Computation Time Total"), duration);
        if !matches!(run.computation_seconds, Known(_))
            && let Some((start, end)) = span
            && let (Some(a), Some(b)) = (time(start), time(end))
            && b >= a
        {
            run.computation_seconds = Known((b.0 - a.0) as f64 / 1000.);
        }
        run.cores = count(summary, "Maximum number of cores");
        if run.cores == Known(0) {
            run.cores = Unknown;
        }
        run
    }
}
impl Origin {
    fn hec_version(&self, which: &str) -> Got<&str> {
        if self.file.program == Known(FAST)
            || self.record.as_ref().is_ok_and(|r| r.program == Known(FAST))
        {
            return Err(format!(
                "The {which} names the {FAST} as its writer. Only HEC-RAS results count as repeats."
            )
            .into());
        }
        if self.file.program == Known(HEC)
            && let Known(version) = &self.file.version
        {
            if let Ok(run) = &self.record
                && let Known(other) = &run.version
                && other != version
            {
                return Err(format!(
                    "The {which} says HEC-RAS {version} and its run record says HEC-RAS {other}."
                )
                .into());
            }
            if self
                .record
                .as_ref()
                .is_ok_and(|r| matches!(r.version, Unknown | Unreadable))
            {
                return Err(
                    format!("The version in the record of the {which} is not understood.").into(),
                );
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::read::made_up::{self, Values};

    #[test]
    fn a_change_after_opening_is_seen_before_inspection_returns() {
        let mut f = made_up::File::default();
        f.put(
            &format!("{}/Time", crate::validate::TIME),
            &[1],
            Values::F64(vec![0.]),
        );
        f.put("Geometry/Area", &[1], Values::I32(vec![1]));
        let path = std::env::temp_dir().join(format!("inspect-{}.hdf", std::process::id()));
        std::fs::write(&path, f.bytes()).unwrap();
        let go = AtomicBool::new(false);
        let files = File::both([&path, &path], &go).unwrap();
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"x")
            .unwrap();
        assert!(
            inspected(&files[0], &go)
                .unwrap_err()
                .reason
                .contains("changed")
        );
        drop(files);
        std::fs::remove_file(&path).unwrap();
    }
}

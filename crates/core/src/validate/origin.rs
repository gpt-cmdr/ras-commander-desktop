//! What the file says, kept separately from a record of the same bytes.
//! Keep free text private. Feature keys may pass through as identifiers.
use super::Moment;
use super::job::{Got, Not};
use super::read::{number, texts};
use crate::engine::Solver;
use ras_commander_fast_hdf::hdf::metadata::TypedAttribute;
use ras_commander_fast_hdf::hdf::time::parse_hec_stamp;
use serde_json::Value;
use std::path::Path;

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
    UnknownSchema,
    Hash(super::HashIssue),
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
    pub fn map<V>(self, to: impl FnOnce(T) -> V) -> Fact<V> {
        match self {
            Known(v) => Known(to(v)),
            Missing => Missing,
            Unknown => Unknown,
            Unreadable => Unreadable,
            NotApplicable => NotApplicable,
            NotListed => NotListed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Distance {
    pub value: f64,
    /// ft or m, as stated in the result.
    pub unit: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub program: Fact<&'static str>,
    pub version: Fact<String>,
    pub solver: Fact<&'static str>,
    pub requested_solver: Fact<&'static str>,
    pub follow_ras: Fact<bool>,
    pub mesh_kept: Option<bool>,
    pub rules: Fact<&'static str>,
    pub rules_allowed: Fact<bool>,
    pub permissions: Fact<Vec<String>>,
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
    /// First instability reported by the log, even if the simulation continued.
    pub log_instability: Fact<Moment>,
    pub cross_section_error: Fact<Distance>,
    pub cell_error: Fact<Distance>,
    pub storage_area_error: Fact<Distance>,
    pub steps_not_converged: Fact<u64>,
    pub steps_redone: Fact<u64>,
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

fn identifier(part: &str) -> bool {
    !part.is_empty()
        && part
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

// Choosing a solver grants its own keys. They are not permissions for features of the plan.
fn permissions<'a>(keys: impl Iterator<Item = &'a str>) -> Fact<Vec<String>> {
    let mut seen = std::collections::HashSet::new();
    let mut names = Vec::new();
    for key in
        keys.filter(|k| !matches!(*k, "solver.gpu_swe" | "solver.gpu_dw_vram") && seen.insert(*k))
    {
        let name = match key {
            "solver.faer_fv_stage" => {
                "Pure Rust with a downstream stage on a 1D finite-volume reach"
            }
            "solver.amg_swe_elm" => "Multigrid with SWE-ELM",
            "bc.2d_internal_line" => "Internal 2D boundary line",
            "bc.2d_normal_depth.swe_elm" => "2D normal depth with SWE-ELM",
            "bc.2d_precipitation_hydrograph" => "2D precipitation hydrograph",
            "dw.native_partial_structure_seeds" => "Diffusion wave structure starting values",
            "event.2d_rainfall" => "Rain on a 2D area",
            "event.2d_rainfall.straddling_step" => "Time step across a rainfall interval",
            "event.wind" => "Wind",
            "geometry.2d_bridges" => "2D bridges",
            "geometry.2d_ic_points" => "2D initial condition points",
            "geometry.2d_infiltration.courant" => "2D infiltration with Courant time steps",
            "geometry.2d_infiltration.swe_elm" => "2D infiltration with SWE-ELM",
            "geometry.2d_infiltration_deficit_constant" => "2D deficit and constant infiltration",
            "geometry.2d_infiltration_green_ampt" => "2D Green and Ampt infiltration",
            "geometry.2d_multiple_areas" => "Multiple 2D areas",
            "geometry.2d_percent_impervious.courant" => "2D impervious area with Courant steps",
            "geometry.calibration_region_output.2d_diffusion_wave" => {
                "2D diffusion wave calibration output"
            }
            "geometry.calibration_region_output.2d_swe_elm" => "2D SWE-ELM calibration output",
            "geometry.coupled_2d_multiple_areas" => "Multiple coupled 2D areas",
            "geometry.coupled_bridges" => "Bridges in a coupled model",
            "geometry.direct_1d_2d_interface" => "Direct 1D and 2D connection",
            "geometry.lateral_gate_and_culvert" => "Lateral gate and culvert",
            "geometry.modified_puls_experimental" => "Modified Puls routing",
            "geometry.pool_network" => "Pool network",
            "geometry.reach_pump" => "Reach pump",
            "geometry.same_mesh_crest_above_last_knot" => "Crest above the last connection point",
            "geometry.same_mesh_experimental" => "Connection within a 2D area",
            "ic.2d_startup_mode" => "2D startup mode",
            "ic.prior_ws" => "Water surface from an earlier run",
            "native_iteration_cap" => "HEC-RAS iteration limit",
            "physics.ras2025_explicit" => "RAS 2025 explicit",
            "physics.swe_hll_tsg" => "SWE-HLL-TSG",
            "physics.swe_sx" => "SWE-SX",
            "plan.2d_adaptive_time_step" => "Adaptive time step",
            "plan.2d_adaptive_time_step.short_step" => "Short adaptive time step",
            "plan.2d_advanced_convergence" => "Advanced 2D convergence",
            "plan.2d_equation_set" => "2D equation set",
            "plan.2d_with_fv1d" => "2D with finite volume 1D",
            "plan.breach" => "A structure that breaches",
            "plan.weir_submergence_decay_exponent" => "Weir submergence decay exponent",
            "restart.write_time_name" => "Restart file name with write time",
            "run.slab_checkpoint" => "Checkpoint between time blocks",
            "structure.bridge_curve_memory" => "Bridge curve memory",
            "structure.inline_gate_centerline" => "Inline gate centerline",
            "structure.inline_gate_regimes" => "Inline gate flow regimes",
            "structure.inline_ic_native" => "HEC-RAS initial conditions for inline structures",
            "structure.lateral_culvert_to_2d" => "Lateral culvert to a 2D area",
            "structure.lateral_gate_to_2d" => "Lateral gate to a 2D area",
            // Keep new feature identifiers distinct without exposing free text or paths.
            k if k.split('.').all(identifier) => k,
            _ => return Unknown,
        };
        names.push(name.to_owned());
    }
    Known(names)
}

fn grants(v: Option<&Value>) -> Fact<Vec<String>> {
    match v {
        None => Missing,
        Some(Value::Array(a)) => permissions(a.iter().map(|v| v.as_str().unwrap_or_default())),
        _ => Unknown,
    }
}

fn matrix_solver(plan: &[TypedAttribute]) -> Fact<&'static str> {
    let key = "2D Matrix Solver";
    Fact::read(text(plan, key), |s| {
        (s.eq_ignore_ascii_case("Pardiso")
            && texts(plan, key).iter().all(|v| v.eq_ignore_ascii_case(s)))
        .then_some("Pardiso")
    })
}

impl Run {
    /// For a report: the key of a permission that isn't known here can hold a name, so it is only counted.
    pub(super) fn counted(mut self) -> Self {
        if let Known(names) = &mut self.permissions {
            let all = names.len();
            names.retain(|n| !n.split('.').all(identifier));
            match all - names.len() {
                0 => (),
                1 => names.push("1 permission this version doesn't know".into()),
                n => names.push(format!("{n} permissions this version doesn't know")),
            }
        }
        self
    }

    fn hec() -> Self {
        Self {
            program: Known(HEC),
            rules: NotApplicable,
            rules_allowed: NotApplicable,
            follow_ras: NotApplicable,
            requested_solver: NotApplicable,
            permissions: NotApplicable,
            rain_scale: NotApplicable,
            steps_redone: NotApplicable,
            ..Self::default()
        }
    }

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
        let hec = matches!(name, Some("HEC-RAS" | "HEC-RAS - River Analysis System"))
            || name.is_none() && release.is_some_and(|s| s.starts_with("HEC-RAS "));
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
            ..if hec && !fast {
                Self::hec()
            } else {
                Self::default()
            }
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
                .or_else(|| release.filter(|s| s.starts_with(PRODUCER)));
            run.version = Fact::read(producer, |s| {
                release_number(s.strip_prefix(PRODUCER)?, false)
            });
            run.solver = Fact::read(text(results, "Fast Unsteady Solver"), solver);
            run.device = Fact::read(text(results, "Fast Unsteady Execution Target"), device);
            run.permissions = match provenance {
                Some(_) if !p.is_object() => Unreadable,
                Some(_) => grants(p.get("unqualified_features_used")),
                None => text(summary, "Fast Unsteady Unqualified Features Used")
                    .map_or(Missing, |s| {
                        permissions(s.split([',', ' ']).filter(|k| !k.is_empty()))
                    }),
            };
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
        if run.program == Known(HEC) {
            run.version = Fact::read(release.or_else(|| text(root, "File Version")), |s| {
                release_number(s.strip_prefix(HEC).unwrap_or(s), true)
            });
            run.device = Known("processor");
            run.solver = match plan {
                Err(_) => Unreadable,
                Ok(plan) => matrix_solver(&plan),
            };
        } else if name.is_some() || release.is_some() {
            run.program = Unknown;
            run.version = Unknown
        }
        let window = text(summary, "Run Time Window");
        run.started_local = Fact::read(window, |s| time(s.split_once(" to ")?.0));
        run.computation_seconds = Fact::read(text(summary, "Computation Time Total"), duration);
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
        let (Known(HEC), Known(version)) = (self.file.program, &self.file.version) else {
            return Err(format!("Which version of HEC-RAS wrote the {which} is unknown.").into());
        };
        match self.record.as_ref().map(|r| &r.version) {
            Ok(Known(other)) if other != version => Err(format!(
                "The {which} says HEC-RAS {version} and its run record says HEC-RAS {other}."
            )
            .into()),
            Ok(Unknown | Unreadable) => {
                Err(format!("The version in the record of the {which} is not understood.").into())
            }
            _ => Ok(version),
        }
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

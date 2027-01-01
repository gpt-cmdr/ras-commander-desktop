//! A HEC-RAS project as the GUI shows it.

use crate::engine::{Record, Version, written_ms};
use crate::native::NativeRun;
use crate::prepared;
use crate::sources::{Problem, Reader};
use ras_commander_fast_hdf::catalog::{
    Availability, CatalogError, CatalogErrorKind, DeclaredDateTime, FlowKind, Plan, ProjectCatalog,
    ProjectUnits, SourceDocument, SourceLink,
};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Where the plan HDF the engine would read comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    /// `<project>.p##.tmp.hdf`: what HEC-RAS hands its own solver.
    PreSolve,
    /// `<project>.p##.hdf`: a completed run. The engine ignores its results.
    Completed,
}

/// The files the engine reads beside the plan HDF.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Companions {
    /// `<project>.b##`, one for each plan.
    pub boundary: PathBuf,
    /// `<project>.x##`, one for each geometry.
    pub execution: PathBuf,
}

/// How what a run or HEC-RAS computed stands to the plan as it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Age {
    /// It is of the input the plan has, or had if that is gone.
    Present,
    /// The plan's files were made again since, from the same plan, geometry and flow file.
    MadeAgain,
    /// The plan, its geometry or its flow file was edited since its input was made.
    Edited,
}

/// Whether the engine has something to read for a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Ready {
        path: PathBuf,
        kind: InputKind,
        /// Text files edited after the HDF was written. The engine reads only the HDF, so it
        /// would not see those edits.
        newer_sources: Vec<String>,
        /// Why newer files of the plan are not used: they are not whole or do not belong together.
        passed_over: Option<String>,
        companions: Companions,
    },
    Missing {
        reason: String,
        /// The plan HDF, when only its companion files are missing. It can still be drawn.
        hdf: Option<PathBuf>,
    },
}

#[derive(Debug, Clone)]
pub struct PlanRow {
    /// `p04`
    pub number: String,
    pub path: PathBuf,
    pub title: String,
    pub short_id: String,
    pub current: bool,
    pub program_version: String,
    pub flow_kind: &'static str,
    pub geometry: String,
    /// Empty when the geometry file does not say.
    pub geometry_title: String,
    pub flow: String,
    pub window: String,
    pub intervals: Vec<(String, String)>,
    pub input: Input,
    /// The project's own result, even when a newer run is kept separately.
    pub project_result: Option<(PathBuf, Option<u64>)>,
    pub source_dates: Vec<(PathBuf, Option<u64>)>,
    /// The newest results file of HEC-RAS that is whole, when there is one.
    pub native_results: Option<PathBuf>,
    /// Why results of HEC-RAS that are newer than `native_results` do not count, such as a file that
    /// is cut off.
    pub results_not_read: Vec<String>,
    /// DSS, restart and other files HEC-RAS wrote with `native_results`, when it did so for this
    /// program.
    pub also_written: Vec<PathBuf>,
    /// What else it wrote with them that could not be kept, one in a line.
    pub not_kept: Option<String>,
    /// What HEC-RAS showed while it made them, one message in a line.
    pub messages: Option<String>,
    /// The same for the files it only prepared, which the engine reads.
    pub input_messages: Option<String>,
    /// The geometry HDF, when there is one.
    pub geometry_hdf: Option<PathBuf>,
    pub tables: Result<std::sync::Arc<[crate::native::GeometryFile]>, String>,
    pub prepared_by: Option<String>,
    pub input_mesh: Option<bool>,
    pub result_mesh: Option<bool>,
    /// Why the plan file could not be read.
    pub error: Option<String>,
    /// Whether the geometry has a 2D flow area. `None` when its text cannot be read.
    pub two_d: Option<bool>,
    /// The HEC-RAS version the plan was saved in, such as `6.4.1`. Empty when it does not say.
    pub authored_in: String,
    /// The version that wrote the input, or the plan when there is no input.
    pub written_by: String,
    /// The version that wrote `native_results`. Empty when they do not say.
    pub results_from: String,
    /// Why the plan cannot be run as HEC-RAS 6.6: the engine has only the 7.0 rules for it.
    pub not_as_66: Option<&'static str>,
    /// What the plan names and the project does not have.
    pub problems: Vec<Problem>,
    /// When these were last written, in milliseconds since 1970: the latest of the plan, geometry
    /// and flow files, the engine's input, and `native_results`.
    pub edited_ms: Option<u64>,
    /// Name of the latest source, for explaining a date comparison.
    pub latest_source: Option<String>,
    pub input_ms: Option<u64>,
    pub results_ms: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub path: PathBuf,
    pub title: String,
    pub units: &'static str,
    pub plans: Vec<PlanRow>,
    pub notes: Vec<String>,
    /// What HEC-RAS computed for this program, newest first.
    pub hec_ras_runs: Vec<NativeRun>,
}

impl Project {
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::open_with_notes(path, Path::new(""))
    }

    /// Use this computer's record of files that could not yet be kept.
    pub fn open_with_notes(path: &Path, notes: &Path) -> Result<Self, String> {
        let catalog = ProjectCatalog::open(path).map_err(|e| e.to_string())?;
        let current = catalog.current_plan.as_ref().map(|p| p.path.clone());
        let mut reader = Reader::default();
        let mut plans: Vec<_> = catalog
            .plans
            .iter()
            .map(|entry| {
                let is_current = current.as_ref() == Some(&entry.link.path);
                match &entry.plan {
                    Ok(plan) => row(&entry.link, plan, is_current, &mut reader),
                    Err(e) => match without_blank_dates(e) {
                        Some(plan) => row(&entry.link, &plan, is_current, &mut reader),
                        None => broken_row(&entry.link, is_current, unreadable(e)),
                    },
                }
            })
            .collect();
        let folder = catalog.source.path.parent().unwrap_or(Path::new("."));
        let mut hec_ras_runs = crate::native::runs(&runs_dir(folder), &catalog.source.path);
        if !notes.as_os_str().is_empty() {
            crate::native::look(&mut hec_ras_runs, notes);
        }
        // A completed run in this program also made the prepared input and geometry.
        let mut computed = Vec::new();
        for p in &mut plans {
            let Some(file) = &p.native_results else {
                continue;
            };
            let Some(r) = hec_ras_runs
                .iter()
                .find(|r| r.output.as_ref() == Some(file) && !r.hec_ras.is_empty())
            else {
                continue;
            };
            p.result_mesh = r.mesh_kept;
            let maker = format!("HEC-RAS {}", r.hec_ras);
            if matches!(&p.input, Input::Ready { path, .. } if path == file) {
                p.input_mesh = r.mesh_kept;
                p.prepared_by = Some(maker.clone());
            }
            let newer = written_ms(&folder.join(&p.geometry)) > p.results_ms;
            let note = if newer {
                format!("{} is newer (by date only).", p.geometry)
            } else {
                "Geometry compared by date only.".into()
            };
            computed.push((
                p.geometry.clone(),
                crate::native::GeometryFile {
                    mesh_kept: r.mesh_kept,
                    path: file.clone(),
                    modified_ms: p.results_ms,
                    started_ms: Some(r.started_ms),
                    version: Some(r.hec_ras.clone()),
                    changed: newer,
                    description: format!("Made by {maker}. {note}"),
                    ..Default::default()
                },
            ));
        }
        let mut files = crate::native::GeometryFiles::new(&runs_dir(folder), notes);
        for p in plans.iter_mut().filter(|p| p.error.is_none()) {
            p.tables = files.for_plan(&p.path).map(|mut tables| {
                let same = computed
                    .iter()
                    .filter(|(g, _)| g.eq_ignore_ascii_case(&p.geometry));
                tables.extend(same.map(|(_, f)| f.clone()));
                tables.into()
            });
        }
        Ok(Self {
            path: catalog.source.path.clone(),
            title: catalog.title.clone(),
            units: match catalog.units {
                ProjectUnits::English => "US customary",
                ProjectUnits::Si => "SI",
                _ => "not declared",
            },
            plans,
            notes: catalog
                .diagnostics
                .iter()
                .map(|d| format!("{d:?}"))
                .collect(),
            hec_ras_runs,
        })
    }

    /// The unit of depths and elevations.
    pub fn length_unit(&self) -> &'static str {
        match self.units {
            "US customary" => "ft",
            "SI" => "m",
            _ => "model units",
        }
    }

    pub fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }

    /// Folder that holds every run this program makes for the project.
    pub fn runs_dir(&self) -> PathBuf {
        runs_dir(self.dir())
    }
}

pub(crate) fn runs_dir(project: &Path) -> PathBuf {
    project.join("fast-unsteady-runs")
}

fn number(link: &SourceLink) -> String {
    link.path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| link.declared.clone())
}

/// A plan that could not be read, once more without the empty dates (`,,,`) HEC-RAS writes for a
/// steady plan.
fn without_blank_dates(e: &CatalogError) -> Option<Plan> {
    if e.kind != CatalogErrorKind::Malformed {
        return None;
    }
    let bytes = std::fs::read(&e.path).ok()?;
    let blank = |line: &&[u8]| {
        line.strip_prefix(b"Simulation Date=")
            .is_some_and(|v| v.iter().all(|c| b", \r\n".contains(c)))
    };
    let kept: Vec<u8> = bytes
        .split_inclusive(|c| *c == b'\n')
        .filter(|l| !blank(l))
        .flatten()
        .copied()
        .collect();
    if kept.len() == bytes.len() {
        return None;
    }
    Plan::from_document(SourceDocument::from_bytes(&e.path, kept).ok()?).ok()
}

/// Why a file could not be read. Published models can hold damaged files.
fn unreadable(e: &CatalogError) -> String {
    if e.kind == CatalogErrorKind::UnsupportedEncoding {
        return format!(
            "{} does not hold readable text. It is probably damaged, or encrypted. Get another \
             copy of it.",
            e.path.file_name().unwrap_or_default().display()
        );
    }
    e.to_string()
}

fn broken_row(link: &SourceLink, current: bool, error: String) -> PlanRow {
    PlanRow {
        number: number(link),
        path: link.path.clone(),
        title: "(unreadable plan)".into(),
        short_id: String::new(),
        current,
        program_version: String::new(),
        flow_kind: "unknown",
        geometry: String::new(),
        geometry_title: String::new(),
        flow: String::new(),
        window: String::new(),
        intervals: Vec::new(),
        input: Input::Missing {
            reason: "the plan file could not be read".into(),
            hdf: None,
        },
        project_result: None,
        source_dates: Vec::new(),
        native_results: None,
        results_not_read: Vec::new(),
        also_written: Vec::new(),
        not_kept: None,
        messages: None,
        input_messages: None,
        geometry_hdf: None,
        tables: Ok(Default::default()),
        prepared_by: None,
        input_mesh: None,
        result_mesh: None,
        error: Some(error),
        two_d: None,
        authored_in: String::new(),
        written_by: String::new(),
        results_from: String::new(),
        not_as_66: None,
        problems: Vec::new(),
        edited_ms: None,
        latest_source: None,
        input_ms: None,
        results_ms: None,
    }
}

fn row(link: &SourceLink, plan: &Plan, current: bool, reader: &mut Reader) -> PlanRow {
    let kind = plan.flow.as_ref().map(|f| f.kind);
    let geometry = plan.geometry.as_ref();
    let flow = plan.flow.as_ref().map(|f| &f.link);
    let mut problems: Vec<Problem> = [("Geometry file", geometry), ("Flow file", flow)]
        .into_iter()
        .filter_map(|(what, link)| {
            let (detail, missing) = match link {
                None => ("the plan names none".into(), false),
                Some(l) if l.availability == Availability::Present => return None,
                Some(l) => (l.declared.clone(), true),
            };
            Some(Problem {
                what: what.into(),
                detail,
                missing,
            })
        })
        .collect();
    let geometry = geometry.map(|g| g.path.as_path());
    if let (Some(FlowKind::Unsteady), Some(flow)) = (kind, flow) {
        problems.extend(reader.problems(&flow.path, geometry));
    }
    let shape = geometry.and_then(|g| reader.geometry(g));
    let two_d = shape.map(|g| g.two_d);
    let finite_volume = || {
        let text = std::fs::read(&plan.source.path).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        let mut lines = text.lines();
        lines.any(|l| l.trim_end() == "UNET 1D Methodology=Finite Volume")
    };
    let not_as_66 = if shape.is_some_and(|g| g.one_d && g.two_d) {
        Some("Plans with cross sections and 2D flow areas run as 7.0.2 only")
    } else if shape.is_some_and(|g| g.one_d) && finite_volume() {
        Some("Finite-volume 1D plans run as 7.0.2 only")
    } else {
        None
    };
    // HEC-RAS may also have worked on a copy of the project for this program.
    let folder = plan.source.path.parent().unwrap_or(Path::new("."));
    let made = crate::native::made(&runs_dir(folder), &plan.source.path);
    let (made_pre_solve, made_results): (Vec<PathBuf>, Vec<PathBuf>) = made
        .into_iter()
        .partition(|p| p.to_string_lossy().ends_with(".tmp.hdf"));
    let mut completed: Vec<PathBuf> = (plan.results_hdf.availability == Availability::Present)
        .then(|| plan.results_hdf.path.clone())
        .into_iter()
        .chain(made_results)
        .collect();
    // Of files with the same date the project's own comes first, and then the latest run.
    completed.sort_by_cached_key(|p| std::cmp::Reverse(modified(p)));
    let (mut native_results, mut results_not_read) = (None, Vec::new());
    for file in &completed {
        match prepared::whole(file) {
            Ok(()) => {
                native_results = Some(file.clone());
                break;
            }
            // Files of the same name lie in several folders.
            Err(why) if results_not_read.contains(&why) => (),
            Err(why) => results_not_read.push(why),
        }
    }
    let sources: Vec<&Path> = std::iter::once(plan.source.path.as_path())
        .chain(plan.geometry.as_ref().map(|g| g.path.as_path()))
        .chain(plan.flow.as_ref().map(|f| f.link.path.as_path()))
        .collect();
    let project_result = completed
        .iter()
        .find(|p| **p == plan.results_hdf.path)
        .filter(|p| native_results.as_ref() == Some(p) || prepared::whole(p).is_ok())
        .map(|p| (p.clone(), written_ms(p)));
    let input = if kind == Some(FlowKind::Unsteady) {
        find_input(
            &plan.source.path,
            geometry,
            made_pre_solve,
            completed,
            &sources,
        )
    } else {
        Input::Missing {
            reason: "the engine runs unsteady-flow plans only".into(),
            hdf: None,
        }
    };
    let latest = sources
        .iter()
        .filter_map(|s| Some((written_ms(s)?, s)))
        .max_by_key(|s| s.0);
    let edited_ms = latest.map(|s| s.0);
    let latest_source = latest
        .and_then(|(_, s)| s.file_name())
        .map(|n| n.to_string_lossy().into_owned());
    let input_ms = match &input {
        Input::Ready { path, .. } => written_ms(path),
        Input::Missing { .. } => None,
    };
    let program_version = plan.program_version.clone().unwrap_or_default();
    let written_by = match &input {
        Input::Ready { path, .. } => hdf_version(path),
        Input::Missing { .. } => None,
    };
    let results_from = native_results.as_deref().and_then(hdf_version);
    let runs = runs_dir(folder);
    let own_results = native_results.as_deref().filter(|p| p.starts_with(&runs));
    let own_input = match &input {
        Input::Ready { path, .. } => Some(path.as_path()),
        Input::Missing { .. } => None,
    };
    let own_input = own_input.filter(|p| p.starts_with(&runs) && own_results != Some(*p));
    let input_messages = own_input.and_then(crate::native::messages);
    let prepared_by = own_input.and_then(crate::native::prepared_by);
    let authored_in = text_version(&program_version);
    let written_by = written_by.unwrap_or_else(|| authored_in.clone());
    PlanRow {
        number: number(link),
        path: link.path.clone(),
        title: plan.title.clone(),
        short_id: plan.short_identifier.clone().unwrap_or_default(),
        current,
        program_version,
        flow_kind: match kind {
            Some(FlowKind::Steady) => "steady",
            Some(FlowKind::Unsteady) => "unsteady",
            Some(FlowKind::QuasiUnsteady) => "quasi-unsteady",
            _ => "unknown",
        },
        geometry: plan
            .geometry
            .as_ref()
            .map(describe_link)
            .unwrap_or_default(),
        geometry_title: plan
            .geometry
            .as_ref()
            .and_then(|g| title(&g.path))
            .unwrap_or_default(),
        flow: plan
            .flow
            .as_ref()
            .map(|f| describe_link(&f.link))
            .unwrap_or_default(),
        window: plan
            .simulation
            .as_ref()
            .map(|w| format!("{} to {}", when(&w.start), when(&w.end)))
            .unwrap_or_default(),
        intervals: plan
            .intervals
            .iter()
            .map(|(k, v)| (k.clone(), v.raw.clone()))
            .collect(),
        input,
        results_ms: native_results.as_deref().and_then(written_ms),
        also_written: own_results.map(crate::native::beside).unwrap_or_default(),
        not_kept: own_results.and_then(crate::native::not_kept),
        messages: own_results.and_then(crate::native::messages),
        input_messages,
        project_result,
        source_dates: sources
            .iter()
            .map(|s| (s.to_path_buf(), written_ms(s)))
            .collect(),
        native_results,
        results_not_read,
        edited_ms,
        latest_source,
        input_ms,
        tables: Ok(Default::default()),
        input_mesh: prepared_by.as_ref().and_then(|(_, kept)| *kept),
        result_mesh: None,
        prepared_by: prepared_by.map(|(name, _)| name),
        geometry_hdf: plan
            .geometry
            .as_ref()
            .map(|g| {
                let mut name = g.path.as_os_str().to_owned();
                name.push(".hdf");
                PathBuf::from(name)
            })
            .filter(|p| p.is_file()),
        error: None,
        two_d,
        authored_in,
        written_by,
        results_from: results_from.unwrap_or_default(),
        not_as_66,
        problems,
    }
}

impl PlanRow {
    pub fn kept_mesh(&self) -> bool {
        self.input_mesh == Some(true) || self.result_mesh == Some(true)
    }

    pub fn edits(&self) -> Option<String> {
        let Input::Ready { newer_sources, .. } = &self.input else {
            return None;
        };
        let files = newer_sources.join(", ");
        (!files.is_empty()).then(|| format!("Edited since Pre-compute: {files}"))
    }
    /// Files the plan names that are not there.
    pub fn missing_files(&self) -> Vec<&str> {
        let missing = self.problems.iter().filter(|p| p.missing);
        missing.map(|p| p.detail.as_str()).collect()
    }

    /// The version to run the plan as when none is chosen: its own, or the nearest the engine has.
    pub fn nearest(&self) -> Version {
        if self.written_by.starts_with("7.") || self.not_as_66.is_some() {
            Version::V70
        } else {
            Version::V66
        }
    }

    /// How a run stands to the plan. Runs did not always record when their input was written; it was
    /// before they started.
    pub fn age_of(&self, run: &Record) -> Age {
        let started = run.started_unix * 1000 + 999;
        let read = run.input_written_ms.unwrap_or(started);
        let present = match run.input_written_ms {
            // Zip files and some network drives keep times to one or two whole seconds.
            Some(_) => self.input_ms.is_some_and(|t| {
                let whole = t.is_multiple_of(1_000) || read.is_multiple_of(1_000);
                t == read || whole && t.abs_diff(read) < 2_000
            }),
            None => self.input_ms.is_some_and(|t| t <= started),
        };
        self.age(present, read)
    }

    /// How the results of HEC-RAS stand to the plan.
    pub fn age_of_results(&self) -> Age {
        self.results_ms
            .map_or(Age::Present, |t| self.age(self.input_ms == Some(t), t))
    }

    fn age(&self, present: bool, made: u64) -> Age {
        if present {
            Age::Present
        } else if self.edited_ms.is_some_and(|t| t > made) {
            Age::Edited
        } else if self.input_ms.is_some() {
            Age::MadeAgain
        } else {
            Age::Present
        }
    }
}

/// `6.4.1` from a plan HDF's `HEC-RAS 6.4.1 June 2023`.
pub(crate) fn hdf_version(path: &Path) -> Option<String> {
    let session = crate::results::open(path).ok()?;
    let attributes = session.typed_group_attributes("/").ok()?;
    let version = attributes.iter().find(|a| a.name == "File Version")?;
    let text = crate::results::text(&version.value);
    let number = text.strip_prefix("HEC-RAS ")?.split_whitespace().next()?;
    Some(number.to_owned())
}

/// `6.4.1` from a plan file's `6.41`.
fn text_version(number: &str) -> String {
    let number = number.trim();
    match number.split_once('.') {
        Some((major, minor)) if minor.len() == 2 && minor.bytes().all(|b| b.is_ascii_digit()) => {
            let (a, b) = minor.split_at(1);
            let patch = if b == "0" {
                String::new()
            } else {
                format!(".{b}")
            };
            format!("{major}.{a}{patch}")
        }
        _ => number.to_owned(),
    }
}

fn when(t: &DeclaredDateTime) -> String {
    format!("{} {}", t.raw_date, t.raw_time)
}

fn describe_link(link: &SourceLink) -> String {
    let name = link
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| link.declared.clone());
    if link.availability == Availability::Present {
        name
    } else {
        format!("{name} (missing)")
    }
}

/// A geometry file's title, which is in its first lines.
fn title(geometry: &Path) -> Option<String> {
    let mut start = Vec::new();
    let file = std::fs::File::open(geometry).ok()?;
    file.take(4096).read_to_end(&mut start).ok()?;
    let text = String::from_utf8_lossy(&start);
    let title = text.lines().find_map(|l| l.strip_prefix("Geom Title="))?;
    Some(title.trim().to_owned())
}

/// Zip files and some network drives keep times to two whole seconds.
const SAME_TIME: Duration = Duration::from_secs(2);

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// The engine also reads the plan's `.b##` file and the geometry's `.x##` file, which HEC-RAS writes
/// when it computes or preprocesses. Copies of a project often leave them out. Files that are not whole
/// or not of one preparation are as good as none.
fn complete(mut input: Input, plan: &Path, geometry: Option<&Path>) -> Input {
    let Input::Ready {
        path, companions, ..
    } = &mut input
    else {
        return input;
    };
    let digits = |p: &Path| Some(p.extension()?.to_str()?.get(1..)?.to_owned());
    let expected = [
        digits(plan).map(|n| plan.with_extension(format!("b{n}"))),
        geometry.and_then(|g| Some(g.with_extension(format!("x{}", digits(g)?)))),
    ];
    // Compared without case, as the engine does.
    let present: Vec<PathBuf> = path
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .collect();
    let find = |wanted: &PathBuf| {
        let name = wanted.file_name()?.to_ascii_lowercase();
        let mut files = present.iter();
        let same = |p: &&PathBuf| {
            p.file_name()
                .is_some_and(|n| n.to_ascii_lowercase() == name)
        };
        files.find(same).cloned()
    };
    let missing: Vec<String> = expected
        .iter()
        .flatten()
        .filter(|p| find(p).is_none())
        .filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
        .collect();
    if missing.is_empty() {
        let [boundary, execution] = expected.map(|p| p.as_ref().and_then(find));
        companions.boundary = boundary.unwrap_or_default();
        companions.execution = execution.unwrap_or_default();
        return match prepared::problem(path, companions) {
            None => input,
            Some(reason) => Input::Missing {
                reason,
                hdf: drawable(path),
            },
        };
    }
    let hdf = path.file_name().unwrap_or_default().to_string_lossy();
    Input::Missing {
        reason: format!(
            "{hdf} is here, but the engine also needs {}, which HEC-RAS writes beside it when it \
             computes",
            missing.join(" and "),
        ),
        hdf: drawable(path),
    }
}

/// An HDF that the engine cannot use can still be drawn, unless it is cut off itself.
fn drawable(hdf: &Path) -> Option<PathBuf> {
    prepared::whole(hdf).is_ok().then(|| hdf.to_owned())
}

/// Why an HDF and the text files beside it are of two preparations, as after one that was stopped. They
/// can still name the same plan and time window.
///
/// HEC-RAS writes the `.b##` first and goes on writing the HDF, for a computed plan until its end. The
/// `.x##` belongs to the geometry: HEC-RAS writes it again for each plan that has it.
fn mixed(hdf: &Path, companions: &Companions, geometry: Option<&Path>) -> Option<String> {
    let name = |p: &Path| {
        let name = p.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    let written = modified(hdf)? + SAME_TIME;
    let Companions {
        boundary,
        execution,
    } = companions;
    if modified(boundary).is_some_and(|t| t > written) {
        return Some(format!(
            "{} is newer than {}, so HEC-RAS began to prepare the plan again and did not finish",
            name(boundary),
            name(hdf)
        ));
    }
    let again = modified(execution)?;
    let edited = modified(geometry?)?;
    (again > written && edited > written && edited <= again + SAME_TIME).then(|| {
        format!(
            "{} is newer than {} and was made after the geometry was edited",
            name(execution),
            name(hdf)
        )
    })
}

/// The newest files of a plan that are whole and of one preparation, and the text files edited since.
/// When there are none, why the newest cannot be used.
fn find_input(
    plan: &Path,
    geometry: Option<&Path>,
    mut pre_solve: Vec<PathBuf>,
    completed: Vec<PathBuf>,
    sources: &[&Path],
) -> Input {
    let mut name = plan.as_os_str().to_owned();
    name.push(".tmp.hdf");
    pre_solve.push(PathBuf::from(name));
    let pre_solve = pre_solve.into_iter().map(|p| (p, InputKind::PreSolve));
    let completed = completed.into_iter().map(|p| (p, InputKind::Completed));
    let mut found: Vec<_> = pre_solve
        .chain(completed)
        .filter_map(|(p, kind)| Some((modified(&p)?, p, kind)))
        .collect();
    found.sort_by_key(|(written, ..)| std::cmp::Reverse(*written));
    // The newest file that can still be drawn is kept, should none be of use.
    let (mut why, mut drawable) = (Vec::new(), None);
    for (written, path, kind) in found {
        let hdf = path.clone();
        let input = Input::Ready {
            newer_sources: sources
                .iter()
                .filter(|s| modified(s).is_some_and(|t| t > written))
                .filter_map(|s| Some(s.file_name()?.to_string_lossy().into_owned()))
                .collect(),
            passed_over: (!why.is_empty()).then(|| why.join("; ")),
            companions: Companions::default(),
            path,
            kind,
        };
        // Each folder of this program holds one set.
        let beside = hdf.parent() == plan.parent();
        let (reason, whole) = match complete(input, plan, geometry) {
            Input::Missing { reason, hdf } => (reason, hdf),
            ready => {
                let Input::Ready { companions, .. } = &ready else {
                    unreachable!()
                };
                match mixed(&hdf, companions, geometry).filter(|_| beside) {
                    Some(reason) => (reason, Some(hdf)),
                    None => return ready,
                }
            }
        };
        if !why.contains(&reason) {
            why.push(reason);
        }
        drawable = drawable.or(whole);
    }
    let reason = if why.is_empty() {
        "there is no plan HDF, which holds the geometry tables and boundary conditions the engine reads"
            .into()
    } else {
        why.join("; ")
    };
    Input::Missing {
        reason,
        hdf: drawable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{made_up, refusals};

    #[test]
    fn a_steady_plan_with_blank_dates_is_read_and_a_damaged_one_says_so() {
        let dir = std::env::temp_dir().join(format!("ras-gui-dates-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, bytes: &[u8]| std::fs::write(dir.join(name), bytes).unwrap();
        write(
            "a.prj",
            b"Proj Title=A\nCurrent Plan=p01\nEnglish Units\nGeom File=g01\nFlow File=f01\n\
              Plan File=p01\nPlan File=p02\nPlan File=p03\n",
        );
        write("a.g01", b"Geom Title=G\n");
        write("a.f01", b"Flow Title=F\n");
        let plan = |date: &str| {
            format!("Plan Title=T\r\nSimulation Date={date}\r\nGeom File=g01\r\nFlow File=f01\r\n")
        };
        write("a.p01", plan(",,,").as_bytes());
        write("a.p02", plan("31ABC2007,2400,,").as_bytes());
        write("a.p03", b"\xa6_\x00\xfd");
        let plans = Project::open(&dir.join("a.prj")).unwrap().plans;
        assert_eq!((plans[0].flow_kind, &plans[0].error), ("steady", &None));
        assert_eq!(plans[0].two_d, Some(false));
        assert_eq!(plans[0].nearest(), Version::V66);
        ages(plans[0].clone());
        for (text, version) in [
            ("6.41", "6.4.1"),
            ("5.03", "5.0.3"),
            ("6.60", "6.6"),
            ("", ""),
        ] {
            assert_eq!(text_version(text), version);
        }
        assert!(plans[1].error.is_some(), "a wrong date is not a blank one");
        let damaged = plans[2].error.as_deref().unwrap();
        assert!(damaged.contains("damaged"), "{damaged}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn ages(mut plan: PlanRow) {
        let run = |read: Option<u64>, started: u64| -> Record {
            serde_json::from_value(serde_json::json!({
                "schema": "", "status": "written", "plan": "p01", "engine": "", "input": "",
                "input_written_ms": read, "arguments": [], "started_unix": started,
                "wall_seconds": 0.0, "report": null
            }))
            .unwrap()
        };
        (plan.edited_ms, plan.input_ms, plan.results_ms) = (Some(100), Some(5_000), Some(3_000));
        assert_eq!(plan.age_of(&run(Some(5_000), 9)), Age::Present);
        assert_eq!(plan.age_of(&run(Some(3_000), 4)), Age::MadeAgain);
        assert_eq!(plan.age_of_results(), Age::MadeAgain);
        plan.edited_ms = Some(4_000);
        assert_eq!(plan.age_of(&run(Some(3_000), 9)), Age::Edited);
        assert_eq!(plan.age_of_results(), Age::Edited);
        // An edit that nothing was made from yet is not in the plan's input either.
        plan.edited_ms = Some(6_000);
        assert_eq!(plan.age_of(&run(Some(5_000), 9)), Age::Present);
        // Times are rounded in a copy of a folder, and otherwise tell two inputs apart.
        assert_eq!(plan.age_of(&run(Some(4_321), 9)), Age::Present);
        plan.input_ms = Some(6_321);
        assert_eq!(plan.age_of(&run(Some(5_123), 9)), Age::Edited);
        plan.input_ms = Some(5_000);
        // A run from before that was recorded.
        assert_eq!(plan.age_of(&run(None, 9)), Age::Present);
        assert_eq!(plan.age_of(&run(None, 3)), Age::Edited);
        plan.input_ms = Some(3_000);
        assert_eq!(plan.age_of_results(), Age::Present);
        (plan.edited_ms, plan.input_ms) = (Some(100), None);
        assert_eq!(plan.age_of(&run(Some(5_000), 9)), Age::Present);
    }

    #[test]
    fn a_plan_edited_since_keeps_the_version_that_wrote_its_files() {
        let dir = std::env::temp_dir().join(format!("ras-gui-writer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, bytes: &[u8]| std::fs::write(dir.join(name), bytes).unwrap();
        write(
            "a.prj",
            b"Proj Title=A\nEnglish Units\nGeom File=g01\nUnsteady File=u01\nPlan File=p01\n",
        );
        write("a.g01", b"Geom Title=G\n");
        write("a.u01", b"Flow Title=F\n");
        let plan = "Plan Title=T\nProgram Version=6.41\nGeom File=g01\nFlow File=u01\n";
        write("a.p01", plan.as_bytes());
        let old = |text: String| text.replace("RAS 6.6", "RAS 6.1");
        write("a.b01", old(made_up::boundary("01")).as_bytes());
        write("a.x01", old(made_up::execution("01")).as_bytes());
        let mut hdf = made_up::hdf("01", "");
        let at = hdf.windows(7).position(|w| w == b"RAS 6.6").unwrap();
        hdf[at..at + 7].copy_from_slice(b"RAS 6.1");
        write("a.p01.tmp.hdf", &hdf);
        let plan = Project::open(&dir.join("a.prj")).unwrap().plans.remove(0);
        // The version alone does not keep the plan from the engine. It explains a refusal.
        assert!(matches!(plan.input, Input::Ready { .. }));
        assert_eq!((&*plan.authored_in, &*plan.written_by), ("6.4.1", "6.1"));
        assert!(refusals::too_old(&plan.written_by) && !refusals::too_old(&plan.authored_in));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A project of one plan. HEC-RAS computed it at second 100, and was then stopped at second 200
    /// while it prepared the plan again.
    fn stopped(name: &str) -> (PathBuf, impl Fn(&str, &[u8], u64) + use<>) {
        let dir = std::env::temp_dir().join(format!("ras-gui-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let start = SystemTime::now() - Duration::from_secs(1000);
        let at = dir.clone();
        let write = move |name: &str, bytes: &[u8], second: u64| {
            let path = at.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            let time = start + Duration::from_secs(second);
            file.set_modified(time).unwrap();
        };
        let project =
            b"Proj Title=A\nEnglish Units\nGeom File=g01\nUnsteady File=u01\nPlan File=p01\n";
        write("a.prj", project, 0);
        write("a.g01", b"Geom Title=G\n", 0);
        write("a.u01", b"Flow Title=F\n", 0);
        write("a.p01", b"Plan Title=T\nGeom File=g01\nFlow File=u01\n", 0);
        write("a.b01", made_up::boundary("01").as_bytes(), 98);
        write("a.x01", made_up::execution("01").as_bytes(), 98);
        write("a.p01.hdf", &made_up::hdf("01", ""), 100);
        write("a.p01.tmp.hdf", &made_up::hdf("01", "")[..1000], 200);
        (dir, write)
    }

    fn only_input(dir: &Path) -> Input {
        let mut plans = Project::open(&dir.join("a.prj")).unwrap().plans;
        plans.remove(0).input
    }

    #[test]
    fn a_whole_older_set_is_used_when_the_newest_is_cut_off() {
        let (dir, write) = stopped("older");
        let Input::Ready {
            path, passed_over, ..
        } = only_input(&dir)
        else {
            panic!("{:?}", only_input(&dir));
        };
        assert_eq!(path, dir.join("a.p01.hdf"));
        assert_eq!(
            passed_over.as_deref(),
            Some("a.p01.tmp.hdf is cut off or still being written")
        );
        // Nothing is passed over once the newest is whole.
        write("a.p01.tmp.hdf", &made_up::hdf("01", ""), 200);
        let Input::Ready {
            path, passed_over, ..
        } = only_input(&dir)
        else {
            panic!("{:?}", only_input(&dir));
        };
        assert_eq!((path, passed_over), (dir.join("a.p01.tmp.hdf"), None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn results_that_are_cut_off_are_no_results() {
        let (dir, write) = stopped("cut-results");
        let results = |dir: &Path| {
            let plan = Project::open(&dir.join("a.prj")).unwrap().plans.remove(0);
            (
                plan.native_results,
                plan.results_not_read.join("; "),
                plan.input,
            )
        };
        let whole = made_up::hdf("01", "");
        let native = dir.join("a.p01.hdf");
        let (found, why, _) = results(&dir);
        assert_eq!((found, &*why), (Some(native), ""));

        // The plan was prepared again after HEC-RAS was stopped while it computed.
        write("a.p01.hdf", &whole[..whole.len() / 2], 100);
        write("a.p01.tmp.hdf", &whole, 200);
        let cut = "a.p01.hdf is cut off or still being written";
        let (found, why, input) = results(&dir);
        assert_eq!((found, &*why), (None, cut));
        assert!(matches!(input, Input::Ready { path, .. } if path == dir.join("a.p01.tmp.hdf")));

        // Older results that are whole count, and newer ones hide what is wrong with older ones.
        let own = "fast-unsteady-runs/hec-ras/a.p01-9/a.p01.hdf";
        // The same is said once, however many files it is true of.
        let own_cut = "fast-unsteady-runs/hec-ras/a.p01-10/a.p01.hdf";
        write(own_cut, &whole[..1000], 90);
        for (second, said) in [(50, cut), (150, "")] {
            write(own, &whole, second);
            let (found, why, _) = results(&dir);
            assert_eq!((found, &*why), (Some(dir.join(own)), said));
        }
        // A run whose results are cut off is not offered as one with results.
        let runs = Project::open(&dir.join("a.prj")).unwrap().hec_ras_runs;
        let runs: Vec<_> = runs.iter().map(|r| (r.output.clone(), r.why())).collect();
        assert_eq!(runs, [(None, Some(cut)), (Some(dir.join(own)), None)]);

        // Of files with the same date the project's own counts, and then the latest run.
        write(own_cut, &whole, 150);
        assert_eq!(results(&dir).0, Some(dir.join(own_cut)));
        write("a.p01.hdf", &whole, 120);
        let plan = Project::open(&dir.join("a.prj")).unwrap().plans.remove(0);
        assert_eq!(plan.native_results, Some(dir.join(own_cut)));
        assert_eq!(
            plan.project_result.map(|r| r.0),
            Some(dir.join("a.p01.hdf"))
        );
        write("a.p01.hdf", &whole, 150);
        assert_eq!(results(&dir).0, Some(dir.join("a.p01.hdf")));
        write("a.p01.hdf", &whole[..whole.len() / 2], 100);

        // The engine has no use for a steady plan. Its results are looked at all the same.
        std::fs::remove_dir_all(dir.join("fast-unsteady-runs")).unwrap();
        let project = b"Proj Title=A\nEnglish Units\nGeom File=g01\nFlow File=f01\nPlan File=p01\n";
        write("a.prj", project, 0);
        write("a.f01", b"Flow Title=F\n", 0);
        write("a.p01", b"Plan Title=T\nGeom File=g01\nFlow File=f01\n", 0);
        let (found, why, input) = results(&dir);
        assert_eq!((found, &*why), (None, cut));
        assert!(
            matches!(input, Input::Missing { hdf: None, .. }),
            "{input:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The plan, version and time window can be the same in both, while a roughness is not.
    #[test]
    fn an_hdf_is_not_put_together_with_files_of_another_preparation() {
        // Also when no newer HDF tells of the other preparation.
        for newest in [true, false] {
            for name in ["a.b01", "a.x01"] {
                let (dir, write) = stopped(&format!("mixed-{newest}-{}", &name[2..]));
                if !newest {
                    std::fs::remove_file(dir.join("a.p01.tmp.hdf")).unwrap();
                }
                // The geometry was edited, and HEC-RAS began again.
                write("a.g01", b"Geom Title=G\n", 150);
                write(name, &std::fs::read(dir.join(name)).unwrap(), 199);
                let Input::Missing { reason, hdf } = only_input(&dir) else {
                    panic!("a.p01.hdf was put together with {name} of another preparation");
                };
                let mixed = format!("{name} is newer than a.p01.hdf");
                assert!(reason.contains(&mixed), "{reason}");
                let cut = "a.p01.tmp.hdf is cut off or still being written";
                assert_eq!(reason.contains(cut), newest, "{reason}");
                assert_eq!(
                    hdf,
                    Some(dir.join("a.p01.hdf")),
                    "drawn, not the one cut off"
                );
                // This program keeps each set in a folder of its own, so that one is never mixed.
                let own = |name: &str| format!("fast-unsteady-runs/hec-ras/a.p01-1/{name}");
                write(&own("a.p01.tmp.hdf"), &made_up::hdf("01", ""), 50);
                write(&own("a.b01"), made_up::boundary("01").as_bytes(), 60);
                write(&own("a.x01"), made_up::execution("01").as_bytes(), 60);
                let Input::Ready { path, .. } = only_input(&dir) else {
                    panic!("{:?}", only_input(&dir));
                };
                assert!(path.starts_with(dir.join("fast-unsteady-runs")), "{path:?}");
                std::fs::remove_dir_all(&dir).unwrap();
            }
        }
    }

    /// Plans share the file of their geometry, and HEC-RAS writes it again for each.
    #[test]
    fn a_plan_stays_prepared_when_another_of_the_same_geometry_is_computed() {
        let (dir, write) = stopped("shared");
        write("a.x01", made_up::execution("02").as_bytes(), 500);
        let Input::Ready { path, .. } = only_input(&dir) else {
            panic!("{:?}", only_input(&dir));
        };
        assert_eq!(path, dir.join("a.p01.hdf"));
        // A computed plan's HDF is finished long after the other two.
        write("a.p01.tmp.hdf", &made_up::hdf("01", ""), 90_000);
        let Input::Ready { path, .. } = only_input(&dir) else {
            panic!("{:?}", only_input(&dir));
        };
        assert_eq!(path, dir.join("a.p01.tmp.hdf"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_input_without_its_companion_files_is_not_offered() {
        let dir = std::env::temp_dir().join(format!("ras-gui-companions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ready = || Input::Ready {
            path: dir.join("a.p28.hdf"),
            kind: InputKind::Completed,
            newer_sources: Vec::new(),
            passed_over: None,
            companions: Companions::default(),
        };
        let whole = made_up::hdf("28", "");
        std::fs::write(dir.join("a.p28.hdf"), &whole).unwrap();
        let look = || complete(ready(), &dir.join("a.p28"), Some(&dir.join("a.g04")));
        let Input::Missing { reason, hdf } = look() else {
            panic!("offered without a.b28 and a.x04");
        };
        assert_eq!(hdf, Some(dir.join("a.p28.hdf")), "it can still be drawn");
        assert!(reason.contains("a.b28 and a.x04"), "{reason}");
        std::fs::write(dir.join("a.p28.hdf"), &whole[..whole.len() / 2]).unwrap();
        let Input::Missing { hdf, .. } = look() else {
            panic!("offered without a.b28 and a.x04");
        };
        assert_eq!(hdf, None, "one that is cut off can't be drawn");
        std::fs::write(dir.join("a.B28"), made_up::boundary("28")).unwrap();
        let Input::Missing { reason, .. } = look() else {
            panic!("offered without a.x04");
        };
        assert!(reason.contains("needs a.x04,"), "{reason}");
        std::fs::write(dir.join("a.x04"), made_up::execution("28")).unwrap();
        std::fs::write(dir.join("a.p28.hdf"), made_up::hdf("27", "")).unwrap();
        let Input::Missing { reason, .. } = look() else {
            panic!("offered with the files of another plan");
        };
        assert!(reason.contains("not from the same"), "{reason}");
        std::fs::write(dir.join("a.p28.hdf"), made_up::hdf("28", "")).unwrap();
        let Input::Ready { companions, .. } = look() else {
            panic!("not offered with both");
        };
        assert_eq!(companions.boundary, dir.join("a.B28"));
        assert_eq!(companions.execution, dir.join("a.x04"));
        let geometry = dir.join("a.g04");
        std::fs::write(
            &geometry,
            "Geom Title=After the project \r\nProgram Version=6.60\r\n",
        )
        .unwrap();
        assert_eq!(title(&geometry).as_deref(), Some("After the project"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

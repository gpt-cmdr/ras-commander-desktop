//! A HEC-RAS project as the GUI shows it.

use ras_commander_fast_hdf::catalog::{
    Availability, DeclaredDateTime, FlowKind, Plan, ProjectCatalog, ProjectUnits, SourceLink,
};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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

/// Whether the engine has something to read for a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Ready {
        path: PathBuf,
        kind: InputKind,
        /// Text files edited after the HDF was written. The engine reads only the HDF, so it
        /// would not see those edits.
        newer_sources: Vec<String>,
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
    /// The HEC-RAS results file, when there is one.
    pub native_results: Option<PathBuf>,
    /// The geometry HDF, when there is one.
    pub geometry_hdf: Option<PathBuf>,
    /// Why the plan file could not be read.
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub path: PathBuf,
    pub title: String,
    pub units: &'static str,
    pub plans: Vec<PlanRow>,
    pub notes: Vec<String>,
}

impl Project {
    pub fn open(path: &Path) -> Result<Self, String> {
        let catalog = ProjectCatalog::open(path).map_err(|e| e.to_string())?;
        let current = catalog.current_plan.as_ref().map(|p| p.path.clone());
        let plans = catalog
            .plans
            .iter()
            .map(|entry| {
                let is_current = current.as_ref() == Some(&entry.link.path);
                match &entry.plan {
                    Ok(plan) => row(&entry.link, plan, is_current),
                    Err(e) => broken_row(&entry.link, is_current, e.to_string()),
                }
            })
            .collect();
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
        self.dir().join("fast-unsteady-runs")
    }
}

fn number(link: &SourceLink) -> String {
    link.path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| link.declared.clone())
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
        native_results: None,
        geometry_hdf: None,
        error: Some(error),
    }
}

fn row(link: &SourceLink, plan: &Plan, current: bool) -> PlanRow {
    let kind = plan.flow.as_ref().map(|f| f.kind);
    let native_results = (plan.results_hdf.availability == Availability::Present)
        .then(|| plan.results_hdf.path.clone());
    let sources: Vec<&Path> = std::iter::once(plan.source.path.as_path())
        .chain(plan.geometry.as_ref().map(|g| g.path.as_path()))
        .chain(plan.flow.as_ref().map(|f| f.link.path.as_path()))
        .collect();
    PlanRow {
        number: number(link),
        path: link.path.clone(),
        title: plan.title.clone(),
        short_id: plan.short_identifier.clone().unwrap_or_default(),
        current,
        program_version: plan.program_version.clone().unwrap_or_default(),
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
        input: if kind == Some(FlowKind::Unsteady) {
            let geometry = plan.geometry.as_ref().map(|g| g.path.as_path());
            complete(
                find_input(&plan.source.path, native_results.as_deref(), &sources),
                &plan.source.path,
                geometry,
            )
        } else {
            Input::Missing {
                reason: "the engine runs unsteady-flow plans only".into(),
                hdf: None,
            }
        },
        native_results,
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

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// The engine also reads the plan's `.b##` file and the geometry's `.x##` file, which HEC-RAS writes
/// when it computes or preprocesses. Copies of a project often leave them out.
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
    let present: Vec<PathBuf> = plan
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
        return input;
    }
    let hdf = path.file_name().unwrap_or_default().to_string_lossy();
    Input::Missing {
        reason: format!(
            "{hdf} is here, but the engine also needs {}, which HEC-RAS writes when it computes. \
             Copy {} from the folder where the plan was computed, or compute the plan again in \
             HEC-RAS",
            missing.join(" and "),
            if missing.len() == 1 { "it" } else { "them" },
        ),
        hdf: Some(path.clone()),
    }
}

/// The newer of the pre-solve and completed HDFs, and the text files edited since it was written.
fn find_input(plan: &Path, completed: Option<&Path>, sources: &[&Path]) -> Input {
    let mut name = plan.as_os_str().to_owned();
    name.push(".tmp.hdf");
    let pre_solve = PathBuf::from(name);
    let newest = [
        modified(&pre_solve).map(|t| (t, pre_solve.as_path(), InputKind::PreSolve)),
        completed.and_then(|p| Some((modified(p)?, p, InputKind::Completed))),
    ]
    .into_iter()
    .flatten()
    .max_by_key(|(t, ..)| *t);
    let Some((written, path, kind)) = newest else {
        return Input::Missing {
            reason: "no plan HDF: compute or preprocess this plan once in HEC-RAS (or RAS \
                     Commander) so the engine has geometry tables and boundary conditions to read"
                .into(),
            hdf: None,
        };
    };
    Input::Ready {
        companions: Companions::default(),
        path: path.to_path_buf(),
        kind,
        newer_sources: sources
            .iter()
            .filter(|s| modified(s).is_some_and(|t| t > written))
            .filter_map(|s| Some(s.file_name()?.to_string_lossy().into_owned()))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_input_without_its_companion_files_is_not_offered() {
        let dir = std::env::temp_dir().join(format!("ras-gui-companions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ready = || Input::Ready {
            path: dir.join("a.p28.hdf"),
            kind: InputKind::Completed,
            newer_sources: Vec::new(),
            companions: Companions::default(),
        };
        let look = || complete(ready(), &dir.join("a.p28"), Some(&dir.join("a.g04")));
        let Input::Missing { reason, hdf } = look() else {
            panic!("offered without a.b28 and a.x04");
        };
        assert_eq!(hdf, Some(dir.join("a.p28.hdf")), "it can still be drawn");
        assert!(reason.contains("a.b28 and a.x04"), "{reason}");
        std::fs::write(dir.join("a.B28"), "").unwrap();
        let Input::Missing { reason, .. } = look() else {
            panic!("offered without a.x04");
        };
        assert!(reason.contains("needs a.x04,"), "{reason}");
        std::fs::write(dir.join("a.x04"), "").unwrap();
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

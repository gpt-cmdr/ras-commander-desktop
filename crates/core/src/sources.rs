//! What a plan names and does not have: files, and boundary conditions without data.
//!
//! Only what the text files state is checked, and only forms this program knows. Whether a DSS file
//! holds the record a boundary names is not checked.

use crate::prepared;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Something a plan needs that is not there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// What needs it, such as `DSS file for 12 boundary conditions`.
    pub what: String,
    /// The file as the project names it, or what is wrong.
    pub detail: String,
    /// Whether it is a file that is not there.
    pub missing: bool,
}

/// What a geometry's text says that plans need to know.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Geometry {
    pub two_d: bool,
    /// Whether it has cross sections.
    pub one_d: bool,
    /// Area and name of each 2D boundary condition line.
    lines: Vec<(String, String)>,
}

/// What an unsteady flow file says about its boundaries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Flow {
    /// The name of every boundary, for messages, with its area and line.
    places: HashSet<(String, String)>,
    without_data: Vec<String>,
    /// DSS files and how many boundaries read each.
    dss: BTreeMap<String, usize>,
    /// Boundaries set to read DSS that name no file or no record.
    unnamed_dss: Vec<String>,
    /// Other files: what for, and the name.
    files: Vec<(String, String)>,
    /// The lines, counted from 0, that name a file and are switched off.
    off: HashSet<usize>,
}

/// Reads each file once: many plans share a geometry.
#[derive(Default)]
pub struct Reader {
    geometries: HashMap<PathBuf, Option<Geometry>>,
    whole: HashMap<PathBuf, Result<(), String>>,
}

impl Reader {
    /// `None` when the text cannot be read.
    pub fn geometry(&mut self, path: &Path) -> Option<&Geometry> {
        self.geometries
            .entry(path.to_owned())
            .or_insert_with(|| Some(geometry(&text(path)?)))
            .as_ref()
    }

    /// Whether an HDF file is whole, looked at once: a plan and the list of runs must not say
    /// different things about one file, also when it is being written.
    pub fn whole(&mut self, hdf: &Path) -> Result<(), String> {
        let looked = self.whole.entry(hdf.to_owned());
        looked.or_insert_with(|| prepared::whole(hdf)).clone()
    }

    /// What an unsteady plan's flow file asks for and the project does not have.
    pub fn problems(&mut self, flow: &Path, geometry: Option<&Path>) -> Vec<Problem> {
        let Some(text) = text(flow) else {
            return Vec::new();
        };
        let lines = geometry
            .and_then(|g| self.geometry(g))
            .map(|g| g.lines.clone())
            .unwrap_or_default();
        let flow_file = parse(&text);
        let root = flow.parent().unwrap_or(Path::new("."));
        problems(&flow_file, &lines, |name| exists(root, name))
    }
}

/// The lines of an unsteady flow file, counted from 0, that name a file which the text says it does not
/// use. Another line can still read the same file.
pub(crate) fn switched_off(text: &str) -> HashSet<usize> {
    parse(text).off
}

fn problems(
    flow: &Flow,
    lines: &[(String, String)],
    exists: impl Fn(&str) -> bool,
) -> Vec<Problem> {
    let mut found = Vec::new();
    for (file, n) in &flow.dss {
        if !exists(file) {
            let s = if *n == 1 { "" } else { "s" };
            found.push(Problem {
                what: format!("DSS file for {n} boundary condition{s}"),
                detail: file.clone(),
                missing: true,
            });
        }
    }
    for (what, file) in &flow.files {
        if !exists(file) {
            found.push(Problem {
                what: what.clone(),
                detail: file.clone(),
                missing: true,
            });
        }
    }
    let mut listed = |what: &str, names: Vec<String>| {
        if !names.is_empty() {
            found.push(Problem {
                what: what.into(),
                detail: names.join("; "),
                missing: false,
            });
        }
    };
    listed("Boundary condition without data", flow.without_data.clone());
    listed(
        "Boundary condition that reads DSS but names no record",
        flow.unnamed_dss.clone(),
    );
    let missing = lines.iter().filter(|l| !flow.places.contains(l));
    listed(
        "2D boundary line without a boundary condition",
        missing
            .map(|(area, name)| format!("{area}, {name}"))
            .collect(),
    );
    found
}

fn text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Whether a file is there, named as HEC-RAS on Windows names it.
fn exists(root: &Path, name: &str) -> bool {
    let name = name.trim().replace('\\', std::path::MAIN_SEPARATOR_STR);
    root.join(name).exists()
}

fn geometry(text: &str) -> Geometry {
    let mut out = Geometry::default();
    let mut area = String::new();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("Storage Area Is2D=") {
            out.two_d |= v.trim() == "-1";
        } else if line.starts_with("Type RM Length") {
            out.one_d = true;
        } else if let Some(v) = line.strip_prefix("BC Line Name=") {
            area.clear();
            out.lines.push((String::new(), v.trim().into()));
        } else if let Some(v) = line.strip_prefix("BC Line Storage Area=")
            && let Some(last) = out.lines.last_mut()
        {
            area.push_str(v.trim());
            last.0.clone_from(&area);
        }
    }
    out
}

/// One `Boundary Location` with what follows it.
#[derive(Default)]
struct Boundary {
    name: String,
    /// `Flow Hydrograph= 0` and the like, with nothing else that gives data.
    empty: bool,
    /// Data of a kind that needs no hydrograph, or a hydrograph with values.
    data: bool,
    /// Unless it does not say.
    uses_dss: Option<bool>,
    /// Whether gates read the DSS file of the boundary.
    gates_use_dss: bool,
    file: String,
    record: String,
    /// The lines that name the file.
    lines: Vec<usize>,
    /// The file a gate names for itself, and its line.
    gate: Option<(String, usize)>,
}

impl Boundary {
    fn end(self, flow: &mut Flow) {
        if self.uses_dss == Some(false) && !self.gates_use_dss {
            flow.off.extend(self.lines);
        }
        if self.uses_dss == Some(true) {
            if self.file.is_empty() || self.record.is_empty() {
                flow.unnamed_dss.push(self.name);
            } else {
                *flow.dss.entry(self.file).or_default() += 1;
            }
        } else if self.gates_use_dss && !self.file.is_empty() {
            *flow.dss.entry(self.file).or_default() += 1;
        } else if self.empty && !self.data {
            flow.without_data.push(self.name);
        }
    }
}

fn parse(text: &str) -> Flow {
    let mut flow = Flow::default();
    let mut now: Option<Boundary> = None;
    let (mut restart, mut restart_file) = (None, None);
    // Weather: the variable, then its settings with their lines.
    let mut weather: BTreeMap<String, HashMap<String, (String, usize)>> = BTreeMap::new();
    let mut precipitation = None;
    for (n, line) in text.lines().enumerate() {
        // The values under a hydrograph hold no `=`.
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if key == "Boundary Location" {
            if let Some(b) = now.take() {
                b.end(&mut flow);
            }
            let parts: Vec<&str> = value.split(',').map(str::trim).collect();
            let part = |i: usize| (*parts.get(i).unwrap_or(&"")).to_owned();
            flow.places.insert((part(5), part(7)));
            let named: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
            now = Some(Boundary {
                name: named.join(", "),
                ..Boundary::default()
            });
            continue;
        }
        if let Some(b) = &mut now {
            match key {
                // It can say so more than once, also for what was observed there.
                "Use DSS" => {
                    let uses = value.eq_ignore_ascii_case("true");
                    b.uses_dss = Some(uses || b.uses_dss == Some(true));
                }
                "Gate Name" => b.gate = None,
                "Gate DSS File" if !value.is_empty() => b.gate = Some((value.into(), n)),
                "Gate Use DSS" => match (value.eq_ignore_ascii_case("true"), b.gate.take()) {
                    (true, Some((file, _))) => *flow.dss.entry(file).or_default() += 1,
                    (true, None) => b.gates_use_dss = true,
                    (false, gate) => flow.off.extend(gate.map(|(_, line)| line)),
                },
                "DSS File" => {
                    b.lines.push(n);
                    if b.uses_dss != Some(true) || b.file.is_empty() {
                        b.file = value.into();
                    }
                }
                "DSS Path" => b.record = value.into(),
                "Friction Slope" | "Rating Curve" => b.data = true,
                _ if key.ends_with("Hydrograph") => match value.parse::<usize>() {
                    Ok(0) => b.empty = true,
                    _ => b.data = true,
                },
                _ => {}
            }
        }
        match key {
            "Use Restart" => restart = Some(value.parse::<i32>().is_ok_and(|v| v != 0)),
            "Restart Filename" => restart_file = Some((value.to_owned(), n)),
            "Precipitation Mode" => precipitation = Some(value.eq_ignore_ascii_case("enable")),
            "Met BC" => {
                if let Some((variable, setting)) = value.split_once('|')
                    && let Some((name, v)) = setting.split_once('=')
                {
                    let settings = weather.entry(variable.into()).or_default();
                    settings.insert(name.trim().into(), (v.trim().into(), n));
                }
            }
            _ => {}
        }
    }
    if let Some(b) = now {
        b.end(&mut flow);
    }
    match (restart, restart_file) {
        (Some(true), file) => {
            let file = file.unwrap_or_default().0;
            flow.files.push(("Restart file".into(), file));
        }
        (Some(false), Some((_, line))) => drop(flow.off.insert(line)),
        _ => {}
    }
    for (variable, settings) in weather {
        let get = |name: &str| settings.get(name).map(|(value, _)| value.as_str());
        let disabled = variable == "Precipitation" && precipitation == Some(false);
        let on = variable != "Precipitation" || precipitation == Some(true);
        // `DSS` or `GDAL Raster File(s)`, which can also be a whole folder.
        let source = get("Gridded Source").map(|s| s.split(' ').next().unwrap_or_default());
        let gridded = get("Mode").map(|m| m.eq_ignore_ascii_case("gridded"));
        if on && gridded == Some(true) {
            let source = source.unwrap_or("DSS");
            let named = ["Filename", "Folder"].map(|n| get(&format!("Gridded {source} {n}")));
            if let Some(file) = named.into_iter().flatten().find(|f| !f.is_empty()) {
                let what = format!("Gridded {} file", variable.to_lowercase());
                flow.files.push((what, file.to_owned()));
            }
        }
        for (name, (_, line)) in &settings {
            if !name.ends_with(" Filename") && !name.ends_with(" Folder") {
                continue;
            }
            // Only the names of grids are known here. What another kind of weather reads stays on.
            let other = name.strip_prefix("Gridded ").is_some_and(|of| {
                let from = of.split(' ').next();
                gridded == Some(false) || gridded.is_some() && source.is_some() && source != from
            });
            if disabled || other {
                flow.off.insert(*line);
            }
        }
    }
    flow
}

#[cfg(test)]
mod tests {
    use super::*;

    const GEOMETRY: &str = "Geom Title=G\nStorage Area Is2D=0\nStorage Area Is2D=-1\n\
        BC Line Name=Inflow   \nBC Line Storage Area=Area 1  \nBC Line Name=Outflow\n\
        BC Line Storage Area=Area 1\n";

    const FLOW: &str = "Flow Title=F\nUse Restart=-1 \nRestart Filename=old.rst\n\
        Boundary Location=Big River,Upper,10,  ,  ,  ,  ,  \nFlow Hydrograph= 0 \n\
        DSS File=.\\in\\a.dss\nDSS Path=//A/FLOW//1HOUR/R/\nUse DSS=True\n\
        Boundary Location=Big River,Lower,1, , , , , \nFriction Slope=0.001\n\
        Boundary Location= , , , , ,Area 1 , ,Inflow \nFlow Hydrograph= 2 \n  1  2\nUse DSS=False\n\
        Boundary Location=Small Creek,All,5, , , , , \nLateral Inflow Hydrograph= 0 \nUse DSS=False\n\
        Boundary Location=Small Creek,All,4, , , , , \nFlow Hydrograph= 0 \nDSS File=.\\in\\a.dss\n\
        DSS Path=\nUse DSS=True\nPrecipitation Mode=Enable\n\
        Met BC=Precipitation|Mode=Gridded\nMet BC=Precipitation|Gridded Source=DSS\n\
        Met BC=Precipitation|Gridded DSS Filename=rain.dss\n\
        Met BC=Wind|Gridded DSS Filename=wind.dss\n";

    #[test]
    fn what_a_plan_names_and_does_not_have_is_found() {
        let g = geometry(GEOMETRY);
        assert!(g.two_d);
        let found = |have: &[&str]| -> Vec<(String, String)> {
            let all = problems(&parse(FLOW), &g.lines, |f| have.contains(&f));
            all.into_iter().map(|p| (p.what, p.detail)).collect()
        };
        let text = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        let always = [
            text("Boundary condition without data", "Small Creek, All, 5"),
            text(
                "Boundary condition that reads DSS but names no record",
                "Small Creek, All, 4",
            ),
            text(
                "2D boundary line without a boundary condition",
                "Area 1, Outflow",
            ),
        ];
        assert_eq!(found(&["old.rst", ".\\in\\a.dss", "rain.dss"]), always);
        let files = problems(&parse(FLOW), &g.lines, |_| false);
        assert_eq!(files.iter().filter(|p| p.missing).count(), 3);
        let missing = found(&[]);
        assert_eq!(
            missing[..3],
            [
                text("DSS file for 1 boundary condition", ".\\in\\a.dss"),
                text("Restart file", "old.rst"),
                text("Gridded precipitation file", "rain.dss"),
            ]
        );
        assert_eq!(missing[3..], always);
        assert!(!geometry("Storage Area Is2D=0\n").two_d);
    }

    #[test]
    fn a_dss_file_of_gates_and_rain_from_pictures_are_missed_too() {
        let flow = "Boundary Location=R,A,1, , , , , \nGate Name=1\nGate DSS Path=/B/\n\
            Gate Use DSS=True\nDSS File=gates.dss\nUse DSS=False\n\
            Boundary Location=R,A,2, , , , , \nFlow Hydrograph= 1 \n 5\nDSS File=off.dss\n\
            Use DSS=False\nUse Restart=0\nRestart Filename=old.rst\nPrecipitation Mode=Enable\n\
            Met BC=Precipitation|Mode=Gridded\nMet BC=Precipitation|Gridded DSS Filename=r.dss\n\
            Met BC=Precipitation|Gridded Source=GDAL Raster File(s)\n\
            Met BC=Precipitation|Gridded GDAL Filename=\n\
            Met BC=Precipitation|Gridded GDAL Folder=Rain\n";
        let missed: Vec<String> = problems(&parse(flow), &[], |_| false)
            .into_iter()
            .map(|p| p.detail)
            .collect();
        assert_eq!(missed, ["gates.dss", "Rain"]);
        let off = switched_off(flow);
        let off = flow.lines().enumerate().filter(|(n, _)| off.contains(n));
        let off: Vec<&str> = off.filter_map(|(_, l)| l.rsplit('=').next()).collect();
        assert_eq!(off, ["off.dss", "old.rst", "r.dss"]);
    }

    #[test]
    fn a_plan_with_everything_has_no_problems() {
        let flow = "Use Restart= 0 \nRestart Filename=gone.rst\n\
            Boundary Location=R,A,1, , , , , \nFlow Hydrograph= 1 \n 5\n\
            Precipitation Mode=Disable\nMet BC=Precipitation|Mode=Gridded\n\
            Met BC=Precipitation|Gridded DSS Filename=gone.dss\n";
        assert_eq!(problems(&parse(flow), &[], |_| false), []);
    }
}

//! Geometry tables as found. The recorded version need not be the program that
//! last computed them. Keep the catalog, never the open file.
use crate::{
    META_BYTES, prepared,
    results::{self, AREAS},
};
use ras_commander_fast_hdf::hdf::{
    NumericValues, ReadOnlyHdfSession as File, Slice,
    metadata::{CompoundTable, MetadataValue as Value, TypedAttribute},
};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

type Answer<T> = Result<T, String>;
const XS: &str = "Geometry/Cross Sections";
const SA: &str = "Geometry/Storage Areas";
const MAKE: &str = "HEC-RAS or fast-preprocess needs to make the tables";
const STALE: &str = "The file is out of date";

#[derive(Debug, PartialEq)]
pub enum Kind {
    Geometry,
    Prepared,
    Results,
}

#[derive(Debug)]
pub struct Catalog {
    pub path: PathBuf,
    stamp: Stamp,
    pub kind: Kind,
    /// File version as found. RAS Mapper may have made newer tables.
    pub version: Option<String>,
    pub computed: Option<String>,
    pub geometry_time: Option<String>,
    pub units: Option<String>,
    pub areas: Vec<Area>,
    pub sections: Vec<CrossSection>,
    pub storage: Vec<StorageArea>,
    /// Group containing the section tables, or why sections cannot use them.
    pub section_tables: Answer<String>,
    /// Each trailing table belongs to no cross section.
    pub unassigned: usize,
    /// List under `Not shown: not built yet`.
    pub not_shown: Vec<&'static str>,
}

#[derive(Debug)]
pub struct Area {
    pub name: String,
    pub computed: Option<String>,
    pub settings: Vec<(String, String)>,
    pub real_cells: Option<usize>,
    pub cells: Option<usize>,
    pub faces: Option<usize>,
}
#[derive(Debug)]
pub struct CrossSection {
    pub river: String,
    pub reach: String,
    pub station: String,
    pub friction: Option<String>,
    pub changes: Vec<(String, String)>,
}
#[derive(Debug)]
pub struct StorageArea {
    pub name: String,
    pub mode: Option<String>,
    pub has_curve: bool,
    simple: Vec<Single>,
}

/// Zero-based, like the map.
#[derive(Clone, Copy, Debug)]
pub enum Place<'a> {
    Cell(&'a str, usize),
    Face(&'a str, usize),
    Section(&'a str, &'a str, &'a str),
    Storage(&'a str),
}

#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub stored: String,
    pub unit: String,
    pub compare: bool,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Number {
    Float(f32),
    Index(i32),
}
#[derive(Debug, Clone)]
pub struct Single {
    pub column: Column,
    pub value: Number,
}
#[derive(Debug)]
pub struct Table {
    pub singles: Vec<Single>,
    /// Optional single values absent from this version of the file.
    pub not_recorded: Vec<&'static str>,
    pub note: Option<&'static str>,
    /// A simple storage area has two numbers even though it has no curve.
    pub curve: Answer<Curve>,
}
#[derive(Debug)]
pub struct Curve {
    pub columns: Vec<Column>,
    pub elevation: usize,
    /// Row-major, including repeated elevations.
    pub values: Vec<f32>,
}

impl Curve {
    pub fn copy(&self) -> String {
        let mut out = self
            .columns
            .iter()
            .map(|c| {
                if c.unit.is_empty() {
                    c.name.clone()
                } else {
                    format!("{} ({})", c.name, c.unit)
                }
            })
            .collect::<Vec<_>>()
            .join("\t");
        for row in self.values.chunks(self.columns.len()) {
            out.push('\n');
            out.push_str(
                &row.iter()
                    .map(f32::to_string)
                    .collect::<Vec<_>>()
                    .join("\t"),
            );
        }
        out
    }
}

#[derive(Debug, PartialEq)]
struct Stamp {
    length: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    inode: u64,
}
fn stamp(path: &Path) -> Answer<Stamp> {
    let m = path.metadata().map_err(|e| e.to_string())?;
    Ok(Stamp {
        length: m.len(),
        modified: m.modified().map_err(|e| e.to_string())?,
        created: m.created().ok(),
        #[cfg(unix)]
        inode: std::os::unix::fs::MetadataExt::ino(&m),
    })
}

fn clean(s: &str) -> String {
    s.trim_matches([' ', '\0']).to_owned()
}
fn attr(attrs: &[TypedAttribute], name: &str) -> Option<String> {
    attrs
        .iter()
        .find(|a| a.name == name)
        .map(|a| clean(&results::text(&a.value)))
}
fn field<'a>(t: &'a CompoundTable, name: &str) -> Option<&'a Value> {
    t.columns.iter().find(|c| c.name == name).map(|c| &c.value)
}
fn item(v: &Value, i: usize) -> Option<String> {
    match v {
        Value::Strings(x) => x.get(i).map(|s| clean(s)),
        Value::Signed(x) => x.get(i).map(ToString::to_string),
        Value::Unsigned(x) => x.get(i).map(ToString::to_string),
        Value::Float(x) => x.get(i).map(ToString::to_string),
        _ => None,
    }
}
fn names(t: &CompoundTable, name: &str) -> Answer<Vec<String>> {
    let v = crate::layers::strings(t, name).ok_or_else(|| format!("Cannot read {name}"))?;
    Ok(v.iter().map(|x| clean(x)).collect())
}
fn has(list: &[String], key: &str) -> bool {
    list.iter().any(|v| v == key)
}
fn groups(s: &File, path: &str) -> Answer<Vec<String>> {
    s.group_members(path)
        .map(|v| v.groups)
        .map_err(|e| e.to_string())
}
fn attrs(s: &File, path: &str) -> Answer<Vec<TypedAttribute>> {
    s.typed_group_attributes(path).map_err(|e| e.to_string())
}
fn records(s: &File, path: &str) -> Answer<CompoundTable> {
    s.simple_compound(&format!("{path}/Attributes"), META_BYTES)
        .map_err(|e| e.to_string())
}
fn shape(s: &File, path: &str) -> Answer<Vec<u64>> {
    s.numeric_capability(path)
        .map(|c| c.shape)
        .map_err(|_| format!("Cannot read {path}"))
}

/// Inspect names, attributes and dataset dimensions. No curve rows are read.
pub fn open(path: &Path) -> Answer<Catalog> {
    let before = stamp(path)?;
    prepared::whole(path)?;
    let s = results::open(path)?;
    let root = groups(&s, "/")?;
    let kind = if has(&root, "Results") {
        Kind::Results
    } else if has(&root, "Plan Data") || has(&root, "Event Conditions") {
        Kind::Prepared
    } else {
        Kind::Geometry
    };
    let header = attrs(&s, "/")?;
    let geom = attrs(&s, "Geometry")?;
    let units =
        attr(&header, "Units System").or_else(|| match attr(&geom, "SI Units").as_deref() {
            Some("True") => Some("SI".into()),
            Some("False") => Some("US Customary".into()),
            _ => None,
        });
    let feet = units.as_deref() == Some("US Customary");
    let mut f = Catalog {
        path: path.to_owned(),
        stamp: before,
        kind,
        version: attr(&header, "File Version"),
        computed: attr(&geom, "Property Tables Last Computed"),
        geometry_time: attr(&geom, "Geometry Time"),
        units,
        areas: vec![],
        sections: vec![],
        storage: vec![],
        section_tables: Err(MAKE.into()),
        unassigned: 0,
        not_shown: vec![],
    };
    let all = groups(&s, "Geometry")?;
    for (group, label) in [
        ("Pipes", "Pipes"),
        ("Pipe Networks", "Pipes"),
        ("Junctions", "Junctions"),
        ("River Centerlines", "1D reaches"),
        ("Infiltration", "Infiltration"),
        ("Land Cover", "Land cover"),
    ] {
        if all.iter().any(|n| n.starts_with(group)) && !f.not_shown.contains(&label) {
            f.not_shown.push(label);
        }
    }
    if has(&all, "2D Flow Areas") {
        let members = s.group_members(AREAS).map_err(|e| e.to_string())?;
        let rows = has(&members.datasets, "Attributes")
            .then(|| records(&s, AREAS))
            .transpose()?;
        let areas = if let Some(t) = &rows {
            names(t, "Name")?
        } else {
            members.groups.clone()
        };
        for (i, name) in areas.into_iter().enumerate() {
            let path = format!("{AREAS}/{name}");
            let mut a = Area {
                name,
                computed: None,
                settings: vec![],
                real_cells: None,
                cells: None,
                faces: None,
            };
            if let Some(count) = rows.as_ref().and_then(|t| field(t, "Cell Count")) {
                a.real_cells = Some(
                    item(count, i)
                        .and_then(|v| v.parse().ok())
                        .ok_or("Cannot read the cell count")?,
                );
            }
            if a.name.is_empty() || a.name.contains('/') {
                return Err("Missing or invalid 2D area name".into());
            }
            if has(&members.groups, &a.name) {
                let info = attrs(&s, &path)?;
                a.computed = attr(&info, "Property Tables Last Computed");
                for (key, short) in [
                    ("Composite LC", "Composite LC"),
                    ("Multiple Face Mann n", "Multiple Face Mann n"),
                    ("Cell Volume Tolerance", "Cell Vol Tol"),
                    ("Cell Minimum Area Fraction", "Cell Min Area Fraction"),
                    ("Face Profile Tolerance", "Face Profile Tol"),
                    ("Face Area Elevation Tolerance", "Face Area Tol"),
                    ("Face Area Conveyance Ratio", "Face Conv Ratio"),
                    ("Min Face Length Ratio", "Min Face Length Ratio"),
                    ("Laminar Depth", "Laminar Depth"),
                ] {
                    if let Some(v) =
                        attr(&info, key).or_else(|| item(field(rows.as_ref()?, short)?, i))
                    {
                        a.settings.push((key.into(), v));
                    }
                }
                let ds = s.group_members(&path).map_err(|e| e.to_string())?.datasets;
                let count = |stem: &str| -> Answer<Option<usize>> {
                    let key = format!("{stem} Info");
                    if !has(&ds, &key) || !has(&ds, &format!("{stem} Values")) {
                        return Ok(None);
                    }
                    Ok(shape(&s, &format!("{path}/{key}"))?
                        .first()
                        .map(|n| *n as usize))
                };
                a.cells = count("Cells Volume Elevation")?;
                a.faces = count("Faces Area Elevation")?;
                if ds
                    .iter()
                    .any(|n| n.starts_with("Faces Profile") || n == "Faces Perimeter Info")
                    && !f.not_shown.contains(&"Ground along faces")
                {
                    f.not_shown.push("Ground along faces");
                }
            }
            f.areas.push(a);
        }
        f.areas.sort_by(|a, b| a.name.cmp(&b.name));
    }
    if has(&all, "Cross Sections") {
        let m = s.group_members(XS).map_err(|e| e.to_string())?;
        if has(&m.groups, "Flow Distribution") || has(&m.datasets, "Flow Distribution") {
            f.not_shown.push("Flow distribution");
        }
        if has(&m.datasets, "Attributes") {
            let t = records(&s, XS)?;
            let reaches = names(&t, "Reach")?;
            let stations = names(&t, "RS")?;
            for (i, river) in names(&t, "River")?.into_iter().enumerate() {
                let get = |v: &[String]| v.get(i).cloned().ok_or("Missing cross section name");
                let changes = t
                    .columns
                    .iter()
                    .filter(|c| c.name.contains("Season") || c.name.contains("Flow"))
                    .filter_map(|c| Some((c.name.clone(), item(&c.value, i)?)))
                    .collect();
                f.sections.push(CrossSection {
                    river,
                    reach: get(&reaches)?,
                    station: get(&stations)?,
                    friction: field(&t, "Friction Mode").and_then(|v| item(v, i)),
                    changes,
                });
            }
        }
    }
    let mut inline = 0usize;
    if has(&all, "Structures") {
        if has(&groups(&s, "Geometry/Structures")?, "Property Tables") {
            f.not_shown.push("Structure rating curves");
        }
        if let Some(n) = attr(&attrs(&s, "Geometry/Structures")?, "Inline Structure Count") {
            inline = n
                .parse()
                .map_err(|_| "Cannot read the inline structure count")?;
        }
    }
    for parent in ["GeomPreprocess", "Cross Sections"] {
        if !has(&all, parent)
            || !has(
                &groups(&s, &format!("Geometry/{parent}"))?,
                "Property Tables",
            )
        {
            continue;
        }
        let p = format!("Geometry/{parent}/Property Tables");
        let ds = s.group_members(&p).map_err(|e| e.to_string())?.datasets;
        if !has(&ds, "XSEC Info") {
            continue;
        }
        let n = f.sections.len();
        let count = *shape(&s, &format!("{p}/XSEC Info"))?
            .first()
            .ok_or("Missing section table count")? as usize;
        if n > 0 && (count < n || count - n > inline) {
            f.section_tables = Err(format!(
                "{count} tables for {n} cross sections and {inline} inline structures"
            ));
        } else {
            f.unassigned = count - n;
            if has(&ds, "XSEC Value") {
                f.section_tables = Ok(p);
            }
        }
        break;
    }
    if has(&all, "Storage Areas") {
        let t = records(&s, SA)?;
        let ds = s.group_members(SA).map_err(|e| e.to_string())?.datasets;
        let curves = has(&ds, "Volume Elevation Info") && has(&ds, "Volume Elevation Values");
        for (i, name) in names(&t, "Name")?.into_iter().enumerate() {
            let mode = field(&t, "Mode").and_then(|v| item(v, i));
            let mut simple = vec![];
            if mode.as_deref() == Some("Simple Area") {
                for key in ["Avg Area", "Min Elev"] {
                    if let Some(Value::Float(v)) = field(&t, key)
                        && let Some(&value) = v.get(i)
                    {
                        simple.push(Single {
                            column: column(key, "", feet, "Simple Area"),
                            value: Number::Float(value as f32),
                        });
                    }
                }
            }
            let has_curve = curves
                && mode.as_deref() != Some("Simple Area")
                && field(&t, "Elev Vol Count")
                    .and_then(|v| item(v, i))
                    .as_deref()
                    != Some("0");
            f.storage.push(StorageArea {
                name,
                mode,
                has_curve,
                simple,
            });
        }
    }
    f.check()?;
    Ok(f)
}

fn column(key: &str, unit: &str, feet: bool, source: &str) -> Column {
    // The same word means different things in different tables.
    let (name, fallback) = match (source, key) {
        ("Cells Volume Elevation" | "Storage" | "XSEC", "Elevation")
        | ("Faces Area Elevation", "Z") => ("Water surface", "ft"),
        ("Storage", "Volume") => ("Volume", "acre-feet"),
        ("Cells Volume Elevation", "Volume") => ("Volume", "ft³"),
        ("Cells Center Manning's n", "Index") | ("Faces Area Elevation", "Manning's n") => {
            ("Roughness", "")
        }
        ("Cells Minimum Elevation" | "Faces Minimum Elevation", "Minimum Elevation") => {
            ("Lowest ground", "ft")
        }
        ("Cells Surface Area", "Surface Area")
        | ("Faces Area Elevation", "Area")
        | ("XSEC", "Storage Area") => (key, "ft²"),
        ("Faces Area Elevation", "Wetted Perimeter")
        | ("Faces NormalUnitVector and Length", "Face Length")
        | ("XSEC", "Top Width") => (key, "ft"),
        ("Simple Area", "Avg Area") => ("Area", "acres"),
        ("Simple Area", "Min Elev") => ("Lowest level", "ft"),
        ("Faces Cell Indexes", "Cell 0" | "Cell 1") | ("XSEC", "Alpha" | "Beta") => (key, ""),
        ("XSEC", _) => match key.rsplit_once(' ') {
            Some((stem, "LOB" | "Chan" | "ROB")) => match stem {
                "Area" | "Area Ineff" => (key, "ft²"),
                "Conv" => (key, "ft³/s"),
                "WP" | "Top Width" => (key, "ft"),
                "Mann N" => (key, ""),
                _ => (key, "?"),
            },
            _ => (key, "?"),
        },
        _ => (key, "?"),
    };
    let unit = match fallback {
        "?" => "unit not recorded",
        "" => "",
        _ if !unit.is_empty() => unit,
        _ if feet => fallback,
        _ => "unit not recorded",
    };
    let mut display = name.to_owned();
    if source == "XSEC" && fallback != "?" {
        for (short, long) in [
            ("Area Ineff", "Ineffective area"),
            ("Conv", "Conveyance"),
            ("WP", "Wetted perimeter"),
            ("Mann N", "Roughness"),
            (" LOB", " (left bank)"),
            (" ROB", " (right bank)"),
            (" Chan", " (channel)"),
        ] {
            display = display.replace(short, long);
        }
    }
    Column {
        name: display,
        stored: key.into(),
        unit: unit.into(),
        compare: unit != "unit not recorded" && !matches!(key, "Face Length" | "Cell 0" | "Cell 1"),
    }
}

struct Dataset<'a> {
    file: &'a File,
    path: String,
    rows: usize,
    columns: Vec<Column>,
    rank: usize,
}
impl<'a> Dataset<'a> {
    fn new(file: &'a File, path: String, feet: bool, source: &str) -> Answer<Self> {
        let dims = shape(file, &path)?;
        let (rows, width) = match dims.as_slice() {
            [n] => (*n as usize, 1),
            [n, w] if *w > 0 => (*n as usize, *w as usize),
            _ => return Err(format!("Unexpected table shape in {path}")),
        };
        let attrs = file
            .typed_dataset_attributes(&path, META_BYTES)
            .map_err(|e| e.to_string())?
            .into_value()
            .ok_or("Missing column names")?;
        let strings = |name: &str| -> Answer<Option<Vec<String>>> {
            let Some(a) = attrs.iter().find(|a| a.name == name) else {
                return Ok(None);
            };
            let Value::Strings(v) = &a.value else {
                return Err(format!("Cannot read {name} in {path}"));
            };
            if name == "Variables" && (a.shape.len() != 2 || a.shape[1] != 2) {
                return Err("Each variable needs a name and a unit".into());
            }
            Ok(Some(v.iter().map(|s| clean(s)).collect()))
        };
        let (names, units): (Vec<_>, Vec<_>) = if let Some(v) = strings("Variables")? {
            v.as_chunks::<2>()
                .0
                .iter()
                .map(|p| (p[0].clone(), p[1].clone()))
                .unzip()
        } else {
            let names = strings("Column")?
                .or(strings("Column=")?)
                .ok_or_else(|| format!("Missing column names in {path}"))?;
            let units = strings("Units")?.unwrap_or_else(|| vec![String::new(); names.len()]);
            (names, units)
        };
        if names.len() != width {
            return Err(format!(
                "{} names for {width} columns in {path}",
                names.len()
            ));
        }
        if units.len() != width {
            return Err(format!(
                "{} units for {width} columns in {path}",
                units.len()
            ));
        }
        let mut seen = std::collections::HashSet::new();
        if names.iter().any(|n| n.is_empty() || !seen.insert(n)) {
            return Err(format!("Missing or repeated column name in {path}"));
        }
        let columns = names
            .iter()
            .zip(units)
            .map(|(n, u)| column(n, &u, feet, source))
            .collect();
        Ok(Self {
            file,
            path,
            rows,
            columns,
            rank: dims.len(),
        })
    }
    fn read(&self, start: usize, count: usize) -> Answer<NumericValues> {
        if start > self.rows || count > self.rows - start {
            return Err(format!("The index points outside the {} rows", self.rows));
        }
        if count == 0 {
            return Err("The table is empty".into());
        }
        let slices = [
            Slice::new(start as u64, (start + count) as u64, 1),
            Slice::new(0, self.columns.len() as u64, 1),
        ];
        self.file
            .read_numeric_bounded(&self.path, Some(&slices[..self.rank]), META_BYTES)
            .map(|a| a.values)
            .map_err(|_| format!("Cannot read the selected rows in {}", self.path))
    }
    fn position(&self, key: &str) -> Answer<usize> {
        self.columns
            .iter()
            .position(|c| c.stored == key)
            .ok_or_else(|| format!("Missing {key} in {}", self.path))
    }
}

fn curve(
    s: &File,
    base: &str,
    stem: &str,
    i: usize,
    feet: bool,
    expected: Option<usize>,
) -> Answer<Curve> {
    let info = Dataset::new(s, format!("{base}/{stem} Info"), feet, "")?;
    if let Some(n) = expected
        && info.rows != n
    {
        return Err(format!("{n} names but the index has {} entries", info.rows));
    }
    let NumericValues::I32(index) = info.read(i, 1)? else {
        return Err("Cannot read the table index".into());
    };
    let offset = |key| {
        usize::try_from(index[info.position(key)?])
            .map_err(|_| format!("The table has a negative {key}"))
    };
    let (start, count) = (offset("Starting Index")?, offset("Count")?);
    let suffix = if stem == "XSEC" { "Value" } else { "Values" };
    let data = Dataset::new(
        s,
        format!("{base}/{stem} {suffix}"),
        feet,
        if base == SA { "Storage" } else { stem },
    )?;
    let elevation = data.position(if stem == "Faces Area Elevation" {
        "Z"
    } else {
        "Elevation"
    })?;
    let NumericValues::F32(values) = data.read(start, count)? else {
        return Err("Expected 32-bit table values".into());
    };
    let mut last = f32::NEG_INFINITY;
    for row in values.chunks_exact(data.columns.len()) {
        let z = row[elevation];
        if !z.is_finite() {
            return Err("An elevation is missing".into());
        }
        if z < last {
            return Err("An elevation is lower than the one before".into());
        }
        last = z;
    }
    Ok(Curve {
        columns: data.columns,
        elevation,
        values,
    })
}

fn unique(matches: impl Iterator<Item = usize>) -> Answer<usize> {
    let mut found = matches;
    let i = found.next().ok_or("The place is not in this file")?;
    if found.next().is_some() {
        return Err("More than one place has this name".into());
    }
    Ok(i)
}
impl Catalog {
    /// Zero-based table rows to list as `belongs to no cross section`.
    pub fn unassigned_rows(&self) -> std::ops::Range<usize> {
        self.sections.len()..self.sections.len() + self.unassigned
    }

    pub fn no_tables(&self) -> Option<&'static str> {
        (!self
            .areas
            .iter()
            .any(|a| a.cells.is_some() || a.faces.is_some())
            && !self.storage.iter().any(|a| a.has_curve)
            && matches!(self.section_tables.as_deref(),Err(why) if why==MAKE))
        .then_some(MAKE)
    }
    /// Cheap freshness check between clicks. A full comparison needs its own
    /// content hashes because a writer can restore a file's dates.
    pub fn check(&self) -> Answer<()> {
        if stamp(&self.path).as_ref() != Ok(&self.stamp) {
            return Err(STALE.into());
        }
        Ok(())
    }
    /// Open a fresh session for one place and discard it before returning.
    pub fn read(&self, place: Place<'_>) -> Answer<Table> {
        self.check()?;
        let result = results::open(&self.path).and_then(|s| self.table(&s, place));
        self.check()?;
        result
    }
    fn table(&self, s: &File, place: Place<'_>) -> Answer<Table> {
        use Place::*;
        let feet = self.units.as_deref() == Some("US Customary");
        let mut singles = vec![];
        let mut not_recorded = vec![];
        let mut note = None;
        let c = match place {
            Cell(name, i) | Face(name, i) => {
                let a = &self.areas[unique(
                    self.areas
                        .iter()
                        .enumerate()
                        .filter_map(|(j, a)| (a.name == name).then_some(j)),
                )?];
                let base = format!("{AREAS}/{name}");
                let cell = matches!(place, Cell(..));
                let n = if cell { a.cells } else { a.faces }.ok_or(MAKE)?;
                if i >= n {
                    return Err(format!("The number is outside the {n} rows"));
                }
                if cell
                    && let Some(real) = a.real_cells
                    && real > n
                {
                    return Err(format!("{real} real cells for {n} rows"));
                }
                if cell && a.real_cells.is_some_and(|r| i >= r) {
                    return Err("A ghost cell has no table".into());
                }
                let stem = if cell {
                    "Cells Volume Elevation"
                } else {
                    "Faces Area Elevation"
                };
                let c = curve(s, &base, stem, i, feet, None)?;
                let ds = s.group_members(&base).map_err(|e| e.to_string())?.datasets;
                let mut add = |dataset: &str, keys: &[&str]| -> Answer<()> {
                    if !has(&ds, dataset) {
                        not_recorded.push(match dataset {
                            "Cells Center Manning's n" => "Roughness",
                            "Cells Surface Area" => "Surface area",
                            "Faces NormalUnitVector and Length" => "Face length",
                            "Faces Cell Indexes" => "Adjacent cells",
                            _ => "Lowest ground",
                        });
                        return Ok(());
                    }
                    let d = Dataset::new(s, format!("{base}/{dataset}"), feet, dataset)?;
                    if d.rows != n {
                        return Err(format!("{n} places for {} rows in {dataset}", d.rows));
                    }
                    let row = d.read(i, 1)?;
                    for key in keys {
                        let j = d.position(key)?;
                        let value = match &row {
                            NumericValues::F32(v) => Number::Float(v[j]),
                            NumericValues::I32(v) => Number::Index(v[j]),
                            _ => return Err(format!("Cannot read {dataset}")),
                        };
                        singles.push(Single {
                            column: d.columns[j].clone(),
                            value,
                        });
                    }
                    Ok(())
                };
                if cell {
                    note = Some("Above the last row HEC-RAS uses the cell's surface area");
                    add("Cells Minimum Elevation", &["Minimum Elevation"])?;
                    add("Cells Surface Area", &["Surface Area"])?;
                    add("Cells Center Manning's n", &["Index"])?;
                } else {
                    add("Faces Minimum Elevation", &["Minimum Elevation"])?;
                    add("Faces NormalUnitVector and Length", &["Face Length"])?;
                    add("Faces Cell Indexes", &["Cell 0", "Cell 1"])?;
                }
                c
            }
            Section(r, b, x) => {
                let i = unique(self.sections.iter().enumerate().filter_map(|(i, v)| {
                    (v.river == r && v.reach == b && v.station == x).then_some(i)
                }))?;
                curve(
                    s,
                    self.section_tables.as_ref().map_err(Clone::clone)?,
                    "XSEC",
                    i,
                    feet,
                    None,
                )?
            }
            Storage(name) => {
                let i = unique(
                    self.storage
                        .iter()
                        .enumerate()
                        .filter_map(|(i, v)| (v.name == name).then_some(i)),
                )?;
                let a = &self.storage[i];
                if !a.has_curve {
                    return Ok(Table {
                        singles: a.simple.clone(),
                        not_recorded: vec![],
                        note: None,
                        curve: Err("This storage area has no curve".into()),
                    });
                }
                curve(s, SA, "Volume Elevation", i, feet, Some(self.storage.len()))?
            }
        };
        Ok(Table {
            singles,
            not_recorded,
            note,
            curve: Ok(c),
        })
    }
}

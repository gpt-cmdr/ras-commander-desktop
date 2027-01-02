//! Geometry tables as found. The recorded version need not be the program that
//! last computed them. Keep the catalog, never the open file.
use crate::{
    META_BYTES, prepared,
    results::{self, AREAS},
};
use ras_commander_fast_hdf::hdf::{
    AttributeType, NumericValues, ReadOnlyHdfSession as File, Slice,
    metadata::{CompoundColumn, CompoundTable, MetadataValue as Value, TypedAttribute},
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::SystemTime,
};

type Answer<T> = Result<T, String>;
const XS: &str = "Geometry/Cross Sections";
pub(crate) const SA: &str = "Geometry/Storage Areas";
pub(crate) const MAKE: &str = "HEC-RAS or fast-preprocess needs to make the tables";

/// Why there is no answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    /// The file can't be read now, which may pass: why, and the technical reason if there is one.
    File(&'static str, String),
    /// What was asked for has none.
    Place(String),
}
impl From<String> for Refusal {
    fn from(why: String) -> Self {
        Self::Place(why)
    }
}
impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(why, _) => f.write_str(why),
            Self::Place(why) => f.write_str(why),
        }
    }
}

pub(crate) fn unreadable(path: &Path, reason: String) -> Refusal {
    let why = match std::fs::File::open(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "The file isn't there any more",
        Err(_) => "Another program is using the file, or it can't be opened",
        Ok(_) => "The file isn't complete, or has no geometry that can be read",
    };
    Refusal::File(why, reason)
}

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
    /// What it has that this program doesn't show.
    pub not_shown: Vec<&'static str>,
}

#[derive(Debug)]
pub struct Area {
    pub(crate) group: String,
    pub name: String,
    pub computed: Option<String>,
    pub settings: Vec<(String, String)>,
    pub real_cells: Option<usize>,
    pub cells: Option<usize>,
    pub faces: Option<usize>,
}
impl Area {
    pub(crate) fn path(&self) -> String {
        format!("{AREAS}/{}", self.group)
    }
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
    /// Its volumes are entered row by row, whether or not their table is made.
    pub(crate) needs_curve: bool,
    pub(crate) simple: Vec<Single>,
    missing: Vec<&'static str>,
}

/// Zero-based, like the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place<T = String> {
    /// The name of its 2D area, and its number there.
    Cell(T, usize),
    Face(T, usize),
    /// River, reach and station.
    Section(T, T, T),
    Storage(T),
}
impl<T: std::fmt::Display> std::fmt::Display for Place<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cell(area, i) => write!(f, "Cell {i} in {area}"),
            Self::Face(area, i) => write!(f, "Face {i} in {area}"),
            Self::Section(river, reach, station) => {
                write!(f, "Cross section {river} / {reach} / {station}")
            }
            Self::Storage(name) => write!(f, "Storage area {name}"),
        }
    }
}

/// Points in the model's coordinates.
pub type Line = Vec<[f64; 2]>;

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub name: String,
    pub stored: String,
    pub unit: String,
    pub compare: bool,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Number {
    Float(f32),
    Index(i32),
    Double(f64),
    Signed(i64),
    Unsigned(u64),
}
impl std::fmt::Display for Number {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Float(x) => x.fmt(f),
            Self::Double(x) => x.fmt(f),
            Self::Index(x) => x.fmt(f),
            Self::Signed(x) => x.fmt(f),
            Self::Unsigned(x) => x.fmt(f),
        }
    }
}

impl Number {
    /// For drawing. A whole number can lose its last digits.
    pub fn value(&self) -> f64 {
        match self {
            Self::Float(x) => f64::from(*x),
            Self::Double(x) => *x,
            Self::Index(x) => f64::from(*x),
            Self::Signed(x) => *x as f64,
            Self::Unsigned(x) => *x as f64,
        }
    }

    /// For the screen. It says when digits are left out.
    pub fn short(&self) -> String {
        let exact = self.to_string();
        if !matches!(self, Self::Float(_) | Self::Double(_)) {
            return exact;
        }
        let value = self.value();
        if value.is_nan() {
            return "missing".into();
        }
        if exact.len() <= 9 {
            return exact;
        }
        let power = value.abs().log10().floor();
        let plain = (-5.0..9.0).contains(&power);
        let rounded = if plain {
            let digits = (5.0 - power) as usize;
            format!("{value:.digits$}")
        } else {
            format!("{value:.5e}")
        };
        let (same, brief) = match self {
            Self::Float(x) => (rounded.parse() == Ok(*x), format!("{x:e}")),
            _ => (rounded.parse() == Ok(value), format!("{value:e}")),
        };
        match (same, plain) {
            (true, true) => exact,
            (true, false) => brief,
            _ => format!("≈ {rounded}"),
        }
    }
}

/// Whether an elevation is below the one before. One column holds one kind of number.
fn lower(a: Number, b: Number) -> bool {
    use Number::*;
    match (a, b) {
        (Float(a), Float(b)) => a < b,
        (Double(a), Double(b)) => a < b,
        (Index(a), Index(b)) => a < b,
        (Signed(a), Signed(b)) => a < b,
        (Unsigned(a), Unsigned(b)) => a < b,
        _ => false,
    }
}

pub(crate) fn numbers(row: NumericValues) -> Answer<Vec<Number>> {
    use NumericValues::*;
    Ok(match row {
        F32(v) => v.into_iter().map(Number::Float).collect(),
        F64(v) => v.into_iter().map(Number::Double).collect(),
        I32(v) => v.into_iter().map(Number::Index).collect(),
        I64(v) => v.into_iter().map(Number::Signed).collect(),
        U64(v) => v.into_iter().map(Number::Unsigned).collect(),
        I8(v) => v.into_iter().map(|x| Number::Signed(x.into())).collect(),
        I16(v) => v.into_iter().map(|x| Number::Signed(x.into())).collect(),
        U8(v) => v.into_iter().map(|x| Number::Unsigned(x.into())).collect(),
        U16(v) => v.into_iter().map(|x| Number::Unsigned(x.into())).collect(),
        U32(v) => v.into_iter().map(|x| Number::Unsigned(x.into())).collect(),
        _ => return Err("Cannot read the type of these numbers".into()),
    })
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
    /// Why others can't be read, although they are there. Only beside another file.
    pub unreadable: Vec<String>,
    pub note: Option<&'static str>,
    /// A simple storage area has two numbers even though it has no curve.
    pub curve: Answer<Curve>,
}
#[derive(Debug)]
pub struct Curve {
    pub columns: Vec<Column>,
    pub elevation: usize,
    /// Row-major, including repeated elevations.
    pub values: Vec<Number>,
}

impl Column {
    pub fn heading(&self) -> String {
        if self.unit.is_empty() {
            self.name.clone()
        } else {
            format!("{} ({})", self.name, self.unit)
        }
    }
}
impl Table {
    /// Copy the single values above the curve, including for a simple storage area.
    pub fn copy(&self) -> String {
        let mut rows: Vec<_> = self
            .singles
            .iter()
            .map(|v| format!("{}\t{}", v.column.heading(), v.value))
            .collect();
        if let Ok(curve) = &self.curve {
            rows.push(curve.copy());
        }
        rows.join("\n")
    }
}
impl Curve {
    pub fn copy(&self) -> String {
        let mut out = self
            .columns
            .iter()
            .map(Column::heading)
            .collect::<Vec<_>>()
            .join("\t");
        for row in self.values.chunks(self.columns.len()) {
            out.push('\n');
            out.push_str(
                &row.iter()
                    .map(Number::to_string)
                    .collect::<Vec<_>>()
                    .join("\t"),
            );
        }
        out
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct Stamp {
    pub length: u64,
    pub modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    inode: u64,
}
pub(crate) fn stamp(path: &Path) -> Answer<Stamp> {
    let m = path.metadata().map_err(|e| e.to_string())?;
    Ok(Stamp {
        length: m.len(),
        modified: m.modified().map_err(|e| e.to_string())?,
        created: m.created().ok(),
        #[cfg(unix)]
        inode: std::os::unix::fs::MetadataExt::ino(&m),
    })
}

/// A name as the window shows it. HEC-RAS 5.0.7 has blanks after some.
pub(crate) fn clean(s: &str) -> String {
    s.trim_matches([' ', '\0']).to_owned()
}
fn number(v: &Value, ty: &AttributeType, i: usize) -> Option<Number> {
    Some(match v {
        Value::Float(x) if matches!(ty, AttributeType::Float { bytes: 4, .. }) => {
            Number::Float(*x.get(i)? as f32)
        }
        Value::Float(x) => Number::Double(*x.get(i)?),
        Value::Signed(x) => Number::Signed(*x.get(i)?),
        Value::Unsigned(x) => Number::Unsigned(*x.get(i)?),
        _ => return None,
    })
}
fn setting(name: &str, v: &Value, ty: &AttributeType, i: usize) -> Option<String> {
    let text = match v {
        Value::Strings(x) => clean(x.get(i)?),
        _ => match number(v, ty, i)? {
            // HEC-RAS writes some of its numbers with 32 bits as ones with 64.
            Number::Double(x) if f64::from(x as f32) == x => (x as f32).to_string(),
            number => number.to_string(),
        },
    };
    if text.is_empty() {
        return None;
    }
    if matches!(
        name,
        "Composite LC" | "Multiple Face Mann n" | "Flow Roughness" | "Seasonal Roughness"
    ) {
        match text.to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" => return Some("Yes".into()),
            "false" | "no" | "0" => return Some("No".into()),
            _ => (),
        }
    }
    Some(text)
}
fn attr(attrs: &[TypedAttribute], name: &str) -> Option<String> {
    let a = attrs.iter().find(|a| a.name == name)?;
    setting(name, &a.value, &a.attribute_type, 0)
}
fn field<'a>(t: &'a CompoundTable, name: &str) -> Option<&'a CompoundColumn> {
    t.columns.iter().find(|c| c.name == name)
}
fn item(c: &CompoundColumn, i: usize) -> Option<String> {
    setting(&c.name, &c.value, &c.attribute_type, i)
}
const CONFLICT: &str = "units differ in this file";
pub(crate) const NO_CURVE: &str = "This storage area has no curve";
pub(crate) const US: &str = "US Customary";
fn system(header: &[TypedAttribute], geom: &[TypedAttribute]) -> Option<String> {
    let root = attr(header, "Units System").map(|s| match s.to_ascii_lowercase().as_str() {
        "us customary" => US.into(),
        "si" | "si units" | "si metric" | "metric" => "SI".into(),
        _ => s,
    });
    let flag = attr(geom, "SI Units").and_then(|s| match s.to_ascii_lowercase().as_str() {
        "true" | "1" => Some("SI"),
        "false" | "0" => Some(US),
        _ => None,
    });
    match (root.as_deref(), flag) {
        (Some(a), Some(b)) if a != b => Some(CONFLICT.into()),
        (None, Some(s)) => Some(s.into()),
        _ => root,
    }
}
fn contradicts(system: Option<&str>, unit: &str) -> bool {
    match system {
        Some(CONFLICT) => true,
        Some("SI") => matches!(
            unit.to_ascii_lowercase().as_str(),
            "ft" | "ft²"
                | "ft³"
                | "ft^2"
                | "ft^3"
                | "ft2"
                | "ft3"
                | "ft^3/s"
                | "ft³/s"
                | "cfs"
                | "acres"
                | "acre-feet"
                | "feet"
        ),
        Some(US) => matches!(
            unit.to_ascii_lowercase().as_str(),
            "m" | "m²"
                | "m³"
                | "m^2"
                | "m^3"
                | "m2"
                | "m3"
                | "m^3/s"
                | "m³/s"
                | "cms"
                | "metres"
                | "meters"
        ),
        _ => false,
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
pub fn open(path: &Path) -> Result<Catalog, Refusal> {
    let catalog = catalog(path).map_err(|e| unreadable(path, e))?;
    catalog.check()?;
    Ok(catalog)
}

fn catalog(path: &Path) -> Answer<Catalog> {
    let before = stamp(path)?;
    prepared::whole(path)?;
    let s = results::open(path)?;
    let root = groups(&s, "/")?;
    if !has(&root, "Geometry") {
        return Err("This file has no HEC-RAS geometry".into());
    }
    let kind = if has(&root, "Results") {
        Kind::Results
    } else if has(&root, "Plan Data") || has(&root, "Event Conditions") {
        Kind::Prepared
    } else {
        Kind::Geometry
    };
    let header = attrs(&s, "/")?;
    let geom = attrs(&s, "Geometry")?;
    let units = system(&header, &geom);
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
        ("Infiltration", "Infiltration layers"),
        ("Percent Impervious", "Percent Impervious layers"),
        ("Land Cover", "Land cover layers"),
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
            members.groups.iter().map(|s| clean(s)).collect()
        };
        for (i, name) in areas.into_iter().enumerate() {
            let mut matches = members.groups.iter().filter(|g| clean(g) == name);
            let group = matches.next().cloned();
            if matches.next().is_some() || f.areas.iter().any(|a| a.name == name) {
                return Err("Two 2D areas have the same name".into());
            }
            let path = format!("{AREAS}/{}", group.as_deref().unwrap_or(&name));
            let mut a = Area {
                group: group.clone().unwrap_or_else(|| name.clone()),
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
            if group.is_some() {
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
                let inside = s.group_members(&path).map_err(|e| e.to_string())?;
                let ds = inside.datasets;
                // HEC-RAS keeps these two as groups.
                for (name, label) in [
                    ("Infiltration", "Infiltration layers"),
                    ("Percent Impervious", "Percent Impervious layers"),
                ] {
                    if (has(&inside.groups, name) || has(&ds, name))
                        && !f.not_shown.contains(&label)
                    {
                        f.not_shown.push(label);
                    }
                }
                let [cells, faces] = prepared::area_tables(&ds);
                let count = |key: Option<&str>| -> Answer<Option<usize>> {
                    let Some(key) = key else { return Ok(None) };
                    Ok(shape(&s, &format!("{path}/{key}"))?
                        .first()
                        .map(|n| *n as usize))
                };
                a.cells = count(cells)?;
                a.faces = count(faces)?;
                if ds
                    .iter()
                    .any(|n| n.starts_with("Faces Profile") || n == "Faces Perimeter Info")
                    && !f.not_shown.contains(&"Ground profiles along faces")
                {
                    f.not_shown.push("Ground profiles along faces");
                }
            }
            f.areas.push(a);
        }
        f.areas.sort_by(|a, b| a.name.cmp(&b.name));
    }
    if has(&all, "Cross Sections") {
        let m = s.group_members(XS).map_err(|e| e.to_string())?;
        if has(&m.groups, "Flow Distribution") || has(&m.datasets, "Flow Distribution") {
            f.not_shown.push("Flow distributions");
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
                    .filter(|c| matches!(c.name.as_str(), "Flow Roughness" | "Seasonal Roughness"))
                    .filter_map(|c| Some((c.name.clone(), item(c, i)?)))
                    .filter(|(_, v)| v == "Yes")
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
        if groups(&s, "Geometry/Structures")?
            .iter()
            .any(|g| PROPERTY.contains(&g.as_str()))
        {
            f.not_shown.push("Structure rating curves");
        }
        if let Some(n) = attr(&attrs(&s, "Geometry/Structures")?, "Inline Structure Count") {
            inline = n
                .parse()
                .map_err(|_| "Cannot read the inline structure count")?;
        }
    }
    f.section_tables = section_group(&s, &all, f.sections.len(), inline, &mut f.unassigned);
    if has(&all, "Storage Areas") {
        let ds = s.group_members(SA).map_err(|e| e.to_string())?.datasets;
        if !has(&ds, "Attributes") {
            return Ok(f);
        }
        let t = records(&s, SA)?;
        let curves = has(&ds, "Volume Elevation Info") && has(&ds, "Volume Elevation Values");
        for (i, name) in names(&t, "Name")?.into_iter().enumerate() {
            let mode = field(&t, "Mode").and_then(|v| item(v, i));
            let mut simple = vec![];
            let mut missing = vec![];
            if mode.as_deref() == Some("Simple Area") {
                for (key, label) in [("Avg Area", "Area"), ("Min Elev", "Lowest level")] {
                    if let Some(value) =
                        field(&t, key).and_then(|c| number(&c.value, &c.attribute_type, i))
                    {
                        simple.push(Single {
                            column: column(key, "", f.units.as_deref(), "Simple Area"),
                            value,
                        });
                    } else {
                        missing.push(label);
                    }
                }
            }
            let needs_curve = mode.as_deref() != Some("Simple Area")
                && field(&t, "Elev Vol Count")
                    .and_then(|v| item(v, i))
                    .as_deref()
                    != Some("0");
            f.storage.push(StorageArea {
                name,
                mode,
                has_curve: curves && needs_curve,
                needs_curve,
                simple,
                missing,
            });
        }
    }
    Ok(f)
}

const PROPERTY: [&str; 2] = ["Property Tables", "Hyd Property Tables"];

fn section_group(
    s: &File,
    all: &[String],
    n: usize,
    inline: usize,
    unassigned: &mut usize,
) -> Answer<String> {
    let mut found: Option<String> = None;
    for parent in ["GeomPreprocess", "Cross Sections"] {
        if !has(all, parent) {
            continue;
        }
        let children = groups(s, &format!("Geometry/{parent}"))?;
        for name in PROPERTY {
            if !has(&children, name) {
                continue;
            }
            let path = format!("Geometry/{parent}/{name}");
            let ds = s.group_members(&path).map_err(|e| e.to_string())?.datasets;
            if !has(&ds, "XSEC Info") || !has(&ds, "XSEC Value") {
                continue;
            }
            if let Some(first) = &found {
                // The two parents normally link to the same group. Only competing
                // spellings need a bounded check of the two versions.
                if first.rsplit('/').next() != Some(name) && !same_sections(s, first, &path)? {
                    return Err(format!("The section tables in {first} and {path} differ"));
                }
            } else {
                found = Some(path);
            }
        }
    }
    let path = found.ok_or(MAKE)?;
    let count = *shape(s, &format!("{path}/XSEC Info"))?
        .first()
        .ok_or("Missing section table count")? as usize;
    if n > 0 && (count < n || count - n > inline) {
        return Err(format!(
            "{count} tables for {n} cross sections and {inline} inline structures"
        ));
    }
    *unassigned = count - n;
    Ok(path)
}
fn same_sections(s: &File, left: &str, right: &str) -> Answer<bool> {
    for key in ["XSEC Info", "XSEC Value"] {
        let dataset = |path: &str| Dataset::new(s, format!("{path}/{key}"), None, "XSEC");
        let a = dataset(left)?;
        let b = dataset(right)?;
        // No model has so many, and nobody can stop this.
        if a.rows > 1 << 24 {
            let what = "The cross sections have two sets of tables";
            return Err(format!("{what}, too long to check that both are the same"));
        }
        if a.rows != b.rows || a.columns != b.columns || a.rank != b.rank {
            return Ok(false);
        }
        for i in (0..a.rows).step_by(4096) {
            let n = (a.rows - i).min(4096);
            let equal = match (a.read(i, n)?, b.read(i, n)?) {
                (NumericValues::F32(x), NumericValues::F32(y)) => {
                    x.iter().zip(y).all(|(x, y)| x.to_bits() == y.to_bits())
                }
                (NumericValues::F64(x), NumericValues::F64(y)) => {
                    x.iter().zip(y).all(|(x, y)| x.to_bits() == y.to_bits())
                }
                (x, y) => x == y,
            };
            if !equal {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub(crate) fn column(key: &str, unit: &str, system: Option<&str>, source: &str) -> Column {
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
        ("Faces Cell Indexes", "Cell 0") => ("Cell on one side", ""),
        ("Faces Cell Indexes", "Cell 1") => ("Cell on the other side", ""),
        ("XSEC", "Alpha" | "Beta") => (key, ""),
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
        "" => "",
        _ if contradicts(system, unit) => CONFLICT,
        _ if !unit.is_empty() => unit,
        _ if fallback != "?" && system == Some(US) => fallback,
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
        // As the program writes them everywhere else.
        unit: unit.replace("^2", "²").replace("^3", "³"),
        compare: fallback != "?"
            && unit != CONFLICT
            && unit != "unit not recorded"
            && !matches!(key, "Face Length" | "Cell 0" | "Cell 1"),
    }
}

#[derive(Clone)]
pub(crate) struct Dataset<'a> {
    file: &'a File,
    path: String,
    pub rows: usize,
    pub columns: Vec<Column>,
    rank: usize,
}
impl<'a> Dataset<'a> {
    pub fn new(file: &'a File, path: String, system: Option<&str>, source: &str) -> Answer<Self> {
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
            let units = strings("Units")?
                .filter(|u| u.iter().any(|v| !v.is_empty()))
                .unwrap_or_else(|| vec![String::new(); names.len()]);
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
                "The unit count is {} for {width} columns in {path}",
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
            .map(|(n, u)| column(n, &u, system, source))
            .collect();
        Ok(Self {
            file,
            path,
            rows,
            columns,
            rank: dims.len(),
        })
    }
    pub fn read(&self, start: usize, count: usize) -> Answer<NumericValues> {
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
    pub fn position(&self, key: &str) -> Answer<usize> {
        self.columns
            .iter()
            .position(|c| c.stored == key)
            .ok_or_else(|| format!("Missing {key} in {}", self.path))
    }
}

/// An error unless every row of a table has an elevation that isn't below the one before.
pub(crate) fn orderly(values: &[Number], columns: usize, elevation: usize) -> Answer<()> {
    let mut last = None;
    for row in values.chunks_exact(columns) {
        let z = row[elevation];
        if matches!(z,Number::Float(x) if !x.is_finite())
            || matches!(z,Number::Double(x) if !x.is_finite())
        {
            return Err("An elevation is missing".into());
        }
        if last.is_some_and(|v| lower(z, v)) {
            return Err("An elevation is lower than the one before".into());
        }
        last = Some(z);
    }
    Ok(())
}

/// The numbers of rows that a list can have, if the mesh of two files says them.
type Sizes = Option<[usize; 2]>;

fn curve(
    s: &File,
    base: &str,
    stem: &str,
    i: usize,
    system: Option<&str>,
    expected: Option<usize>,
) -> Answer<Curve> {
    let info = Dataset::new(s, format!("{base}/{stem} Info"), system, "")?;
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
        system,
        if base == SA { "Storage" } else { stem },
    )?;
    let elevation = data.position(if stem == "Faces Area Elevation" {
        "Z"
    } else {
        "Elevation"
    })?;
    let values = numbers(data.read(start, count)?)?;
    orderly(&values, data.columns.len(), elevation)?;
    Ok(Curve {
        columns: data.columns,
        elevation,
        values,
    })
}

/// Rows of a dataset whose first columns are the same in every version of HEC-RAS.
fn rows<const N: usize>(s: &File, path: &str, start: f64, count: f64) -> Answer<Vec<[f64; N]>> {
    if start < 0.0 || count < 0.0 {
        return Err(format!("A negative index in {path}"));
    }
    let slices = [
        Slice::new(start as u64, (start + count) as u64, 1),
        Slice::new(0, N as u64, 1),
    ];
    let read = s.read_numeric_bounded(path, Some(&slices), META_BYTES);
    let read = read.map_err(|_| format!("Cannot read the selected rows in {path}"))?;
    let values = match read.values {
        NumericValues::I32(v) => v.into_iter().map(f64::from).collect(),
        _ => results::floats(&read)?,
    };
    Ok(values.as_chunks().0.to_vec())
}

fn face(s: &File, base: &str, i: f64) -> Answer<Line> {
    let ends: Vec<[f64; 2]> = rows(s, &format!("{base}/Faces FacePoint Indexes"), i, 1.0)?;
    let end = |k: usize| rows(s, &format!("{base}/FacePoints Coordinate"), ends[0][k], 1.0);
    let mut line = end(0)?;
    let [start, count] = rows(s, &format!("{base}/Faces Perimeter Info"), i, 1.0)?[0];
    if count > 0.0 {
        let path = format!("{base}/Faces Perimeter Values");
        line.extend(rows::<2>(s, &path, start, count)?);
    }
    line.extend(end(1)?);
    Ok(line)
}

/// The numbers of a cell's faces.
fn around(s: &File, base: &str, cell: usize) -> Answer<Vec<[f64; 1]>> {
    let path = format!("{base}/Cells Face and Orientation");
    let [start, count] = rows(s, &format!("{path} Info"), cell as f64, 1.0)?[0];
    rows(s, &format!("{path} Values"), start, count)
}

fn faces(s: &File, base: &str, cell: usize) -> Answer<Vec<(usize, Line)>> {
    let own = around(s, base, cell)?.into_iter();
    own.map(|[i]| Ok((i as usize, face(s, base, i)?))).collect()
}

/// The parts of a cross section's or a storage area's line.
fn parts(s: &File, base: &str, i: usize) -> Answer<Vec<Line>> {
    let [start, _, part, count] = rows(s, &format!("{base} Info"), i as f64, 1.0)?[0];
    let parts: Vec<[f64; 2]> = rows(s, &format!("{base} Parts"), part, count)?;
    let points = format!("{base} Points");
    let line = |[from, n]: [f64; 2]| rows(s, &points, start + from, n);
    parts.into_iter().map(line).collect()
}

fn unique(matches: impl Iterator<Item = bool>) -> Answer<usize> {
    let mut found = matches
        .enumerate()
        .filter_map(|(i, same)| same.then_some(i));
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

    /// Saved output must be complete even though the viewer can show partial tables.
    pub(crate) fn incomplete(&self) -> Option<String> {
        if let Some(a) = self
            .areas
            .iter()
            .find(|a| a.cells.is_none() || a.faces.is_none())
        {
            return Some(format!("{} needs both cell and face tables", a.name));
        }
        if let Err(why) = &self.section_tables
            && (why != MAKE || !self.sections.is_empty())
        {
            return Some(why.clone());
        }
        self.no_tables().map(str::to_owned)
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
    pub fn check(&self) -> Result<(), Refusal> {
        match stamp(&self.path) {
            Ok(now) if now == self.stamp => Ok(()),
            Ok(_) => Err(Refusal::File(
                "Out of date: the file has changed",
                String::new(),
            )),
            Err(e) => Err(unreadable(&self.path, e)),
        }
    }
    /// Open a fresh session and discard it before returning.
    fn with<R>(&self, work: impl FnOnce(&File) -> Answer<R>) -> Result<R, Refusal> {
        self.check()?;
        let file = results::open(&self.path).map_err(|e| unreadable(&self.path, e));
        let result = file.map(|s| work(&s));
        self.check()?;
        Ok(result??)
    }
    pub fn read(&self, place: Place<impl AsRef<str>>) -> Result<Table, Refusal> {
        let table = self.with(|s| self.table(s, &place, None))?;
        let curve = table.curve.as_ref().err().filter(|why| *why != NO_CURVE);
        match curve.or(table.unreadable.first()) {
            Some(why) => Err(why.clone().into()),
            None => Ok(table),
        }
    }

    /// The same beside another file: what can't be read leaves the rest. A list of cells or faces has
    /// one of these numbers of rows.
    pub(crate) fn parts(&self, place: Place, sizes: [usize; 2]) -> Result<Table, Refusal> {
        self.with(|s| self.table(s, &place, Some(sizes)))
    }

    /// The places whose name has all these words, or words that begin with them. Those that have
    /// just these words come first.
    pub fn find(&self, text: &str) -> Vec<Place> {
        let words = |text: &str| -> Vec<String> {
            let text = text.to_lowercase();
            let words = text.split([' ', '/', ',']).filter(|w| !w.is_empty());
            words.map(Into::into).collect()
        };
        let typed = words(text);
        let numbers: BTreeSet<usize> = typed.iter().filter_map(|w| w.parse().ok()).collect();
        let mut all = vec![];
        for a in &self.areas {
            for &i in &numbers {
                all.extend((Some(i) < a.cells).then(|| Place::Cell(a.name.clone(), i)));
                all.extend((Some(i) < a.faces).then(|| Place::Face(a.name.clone(), i)));
            }
        }
        all.extend(
            self.sections
                .iter()
                .map(|x| Place::Section(x.river.clone(), x.reach.clone(), x.station.clone())),
        );
        let storage = self.storage.iter();
        all.extend(storage.map(|a| Place::Storage(a.name.clone())));
        let all = all.into_iter().filter_map(|place| {
            let name = words(&place.to_string());
            let begins = |w: &String| name.iter().any(|n| n.starts_with(w));
            let other = !typed.iter().all(|w| name.contains(w));
            typed.iter().all(begins).then_some((other, place))
        });
        let mut all: Vec<_> = all.collect();
        all.sort_by_key(|(other, _)| *other);
        all.into_iter().map(|(_, place)| place).collect()
    }

    /// The faces of cells, which are given by area and number: each with its number and its line.
    pub fn faces(&self, cells: &[(&str, usize)]) -> Result<Vec<Vec<(usize, Line)>>, Refusal> {
        self.with(|s| {
            let own = |(area, i): &(&str, usize)| faces(s, &self.area(area)?.path(), *i);
            cells.iter().map(own).collect()
        })
    }

    /// The cells on the two sides of a face. Each of them has to have the face too.
    pub fn beside(&self, area: &str, face: usize) -> Result<Vec<usize>, Refusal> {
        let (base, face) = (self.area(area)?.path(), face as f64);
        self.with(|s| {
            let cells: Vec<[f64; 2]> = rows(s, &format!("{base}/Faces Cell Indexes"), face, 1.0)?;
            let cells = cells.into_iter().flatten().filter(|i| *i >= 0.0);
            let cells: Vec<_> = cells.map(|i| i as usize).collect();
            let has = |cell: &usize| around(s, &base, *cell).is_ok_and(|own| own.contains(&[face]));
            // None, or the same one twice.
            if cells.first() == cells.get(1) || !cells.iter().all(has) {
                return Err("The file contradicts itself about the cells beside this face".into());
            }
            Ok(cells)
        })
    }

    /// The lines around a place: those of its faces for a cell.
    pub fn shape(&self, place: Place<impl AsRef<str>>) -> Result<Vec<Line>, Refusal> {
        use Place::*;
        let i = self.row(&place)?;
        self.with(|s| match &place {
            Cell(area, _) => {
                let faces = faces(s, &self.area(area.as_ref())?.path(), i)?;
                Ok(faces.into_iter().map(|(_, line)| line).collect())
            }
            Face(area, _) => Ok(vec![face(s, &self.area(area.as_ref())?.path(), i as f64)?]),
            Section(..) => parts(s, &format!("{XS}/Polyline"), i),
            Storage(_) => {
                let rings = parts(s, &format!("{SA}/Polygon"), i)?;
                // The map leaves out those with fewer points.
                let rings = rings.iter().filter(|r| r.len() > 2);
                Ok(rings.map(|r| crate::layers::close(r).collect()).collect())
            }
        })
    }

    pub fn area(&self, name: &str) -> Answer<&Area> {
        let name = clean(name);
        Ok(&self.areas[unique(self.areas.iter().map(|a| a.name == name))?])
    }

    /// The row of a place in the file's tables.
    pub(crate) fn row(&self, place: &Place<impl AsRef<str>>) -> Answer<usize> {
        use Place::*;
        match place {
            Cell(area, i) | Face(area, i) => {
                let a = self.area(area.as_ref())?;
                let cell = matches!(place, Cell(..));
                match if cell { a.cells } else { a.faces } {
                    Some(n) if *i >= n => Err(format!("The number is outside the {n} rows")),
                    _ => Ok(*i),
                }
            }
            Section(r, b, x) => {
                let [r, b, x] = [r, b, x].map(|s| clean(s.as_ref()));
                let sections = self.sections.iter();
                unique(sections.map(|v| v.river == r && v.reach == b && v.station == x))
            }
            Storage(name) => {
                let name = clean(name.as_ref());
                unique(self.storage.iter().map(|v| v.name == name))
            }
        }
    }

    fn table<T: AsRef<str>>(&self, s: &File, place: &Place<T>, sizes: Sizes) -> Answer<Table> {
        use Place::*;
        let system = self.units.as_deref();
        let mut singles = vec![];
        let mut not_recorded = vec![];
        let mut unreadable = vec![];
        let mut note = None;
        let i = match place {
            Cell(_, i) | Face(_, i) if sizes.is_some() => *i,
            _ => self.row(place)?,
        };
        let curve = match place {
            Cell(name, _) | Face(name, _) => {
                let a = self.area(name.as_ref())?;
                let base = a.path();
                let cell = matches!(place, Cell(..));
                let made = if cell { a.cells } else { a.faces }.ok_or(MAKE);
                let sizes = match sizes {
                    Some(sizes) => sizes,
                    // Some lists have no rows for the ghost cells.
                    None => [made?, a.real_cells.filter(|_| cell).unwrap_or(made?)],
                };
                let n = sizes[0];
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
                let c = made.map_err(String::from);
                let c = c.and_then(|_| curve(s, &base, stem, i, system, None));
                let ds = s.group_members(&base).map_err(|e| e.to_string())?.datasets;
                let mut read = |dataset: &str, keys: &[&str]| -> Answer<()> {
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
                    let d = Dataset::new(s, format!("{base}/{dataset}"), system, dataset)?;
                    if !sizes.contains(&d.rows) {
                        return Err(format!(
                            "The place count is {n} but {dataset} has {} rows",
                            d.rows
                        ));
                    }
                    let row = numbers(d.read(i, 1)?)?;
                    for key in keys {
                        let j = d.position(key)?;
                        let value = row[j];
                        singles.push(Single {
                            column: d.columns[j].clone(),
                            value,
                        });
                    }
                    Ok(())
                };
                let mut add = |name, keys: &[&str]| unreadable.extend(read(name, keys).err());
                if cell {
                    note = Some("Above the last row HEC-RAS uses the cell's surface area");
                    add("Cells Minimum Elevation", &["Minimum Elevation"]);
                    add("Cells Surface Area", &["Surface Area"]);
                    add("Cells Center Manning's n", &["Index"]);
                } else {
                    add("Faces Minimum Elevation", &["Minimum Elevation"]);
                    add("Faces NormalUnitVector and Length", &["Face Length"]);
                    add("Faces Cell Indexes", &["Cell 0", "Cell 1"]);
                }
                c
            }
            Section(..) => curve(
                s,
                self.section_tables.as_ref().map_err(Clone::clone)?,
                "XSEC",
                i,
                system,
                None,
            ),
            Storage(_) => {
                let a = &self.storage[i];
                singles.clone_from(&a.simple);
                not_recorded.clone_from(&a.missing);
                let all = Some(self.storage.len());
                match a.has_curve {
                    true => curve(s, SA, "Volume Elevation", i, system, all),
                    false if sizes.is_some() && a.needs_curve => Err(MAKE.into()),
                    false => Err(NO_CURVE.into()),
                }
            }
        };
        Ok(Table {
            singles,
            not_recorded,
            unreadable,
            note,
            curve,
        })
    }
}

//! A snapshot is an immutable account of one run. Only the renderer needs window libraries.
use crate::{engine::Status, mcp::Reply};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

mod files;
pub use files::Store;
pub(crate) const ERROR_FILE: &str = "snapshot-error.txt";
mod map;
pub use map::{Map, MapFacts};

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Request {
    pub kind: String,
    pub run: Option<String>,
    pub plan: Option<String>,
    pub number: Option<u64>,
    pub before: Option<u64>,
    pub quantity: Option<String>,
    pub place: Option<Place>,
    pub time: Option<Value>,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Place {
    Cell {
        area: Option<String>,
        cell: usize,
    },
    Face {
        area: Option<String>,
        face: usize,
    },
    Section {
        river: String,
        reach: String,
        station: String,
    },
    Position {
        position: [serde_json::Number; 2],
    },
}
impl Request {
    pub fn parse(args: Value) -> Result<Self, String> {
        let mut r: Self = serde_json::from_value(args)
            .map_err(|_| "Check the snapshot kind, place and arguments.")?;
        if r.time.is_some() {
            return Err("Maps at one time are not available yet.".into());
        }
        if r.kind.is_empty() {
            r.kind = "map".into();
        }
        let map = r.kind == "map";
        match r.kind.as_str() {
            "table" | "card" | "difference" => {
                return Err(format!("A {} snapshot is not available yet.", r.kind));
            }
            "map" | "run" | "get" | "list" => {}
            _ => return Err("Choose map, run, get or list.".into()),
        }
        if (r.kind == "get") != r.number.is_some()
            || r.number == Some(0)
            || (r.kind != "list" && r.before.is_some())
            || (!map && (r.quantity.is_some() || r.place.is_some()))
            || (!map && r.kind != "run" && (r.run.is_some() || r.plan.is_some()))
            || (r.plan.is_some() && r.run.is_some())
        {
            return Err(
                "These arguments do not go together. Use a number for get and before for list."
                    .into(),
            );
        }
        if !matches!(
            r.quantity.as_deref(),
            None | Some("depth" | "velocity" | "water_surface")
        ) {
            return Err("Choose depth, water_surface or velocity.".into());
        }
        Ok(r)
    }
    pub fn schema() -> Value {
        let index = json!({"type":"integer","minimum":0});
        let name = json!({"type":"string"});
        json!({
            "kind":{"type":"string","description":"Make a map (default) or run report, get a stored snapshot, or list recent ones.","enum":["map","run","get","list"]},
            "run":{"type":"string","description":"Run name from project_state."},
            "plan":{"type":"string","description":"Plan number instead of run. Defaults to the selected plan."},
            "quantity":{"type":"string","description":"Map only. Defaults to depth for cells and water surface for sections.","enum":["depth","water_surface","velocity"]},
            "number":{"type":"integer","minimum":1,"description":"Required for get only. The stored snapshot number."},
            "before":{"type":"integer","minimum":0,"description":"List only. Return snapshots older than this number."},
            "place":{"type":"object","additionalProperties":false,
                "description":"Cell or face with area, river/reach/station, or position [x,y] in model units. Numbers start at zero.",
                "properties":{"cell":index,"face":index,"area":name,"river":name,"reach":name,"station":name,
                    "position":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2}}}
        })
    }
}

/// Counts also cover jobs that do not get a picture of their own.
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Counts {
    #[serde(rename = "total", alias = "done")]
    pub done: usize,
    pub failed: usize,
    pub stopped: usize,
    pub unknown: usize,
    pub completed: usize,
    pub refused: usize,
    #[serde(rename = "message_boxes", alias = "boxes")]
    pub boxes: usize,
}
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct List {
    #[serde(flatten)]
    pub counts: Counts,
    reasons: BTreeSet<String>,
    seen: BTreeSet<String>,
}
impl List {
    pub fn finish(&mut self, status: Status, why: &str) -> bool {
        self.counts.done += 1;
        match status {
            Status::Written => self.counts.completed += 1,
            Status::Cancelled => self.counts.stopped += 1,
            Status::Failed | Status::Refused => {
                if status == Status::Refused {
                    self.counts.refused += 1;
                } else {
                    self.counts.failed += 1;
                }
                // Leave one of the five extra pictures for the first box.
                return self.reasons.len() < 5 && self.reasons.insert(digest(why.as_bytes()));
            }
            _ => self.counts.unknown += 1,
        }
        false
    }
    pub fn waiting(&mut self, id: &str) -> bool {
        if !self.seen.insert(digest(id.as_bytes())) {
            return false;
        }
        self.counts.boxes += 1;
        self.counts.boxes == 1
    }
    pub fn summary(&self) -> String {
        format!(
            "{} runs ended. {} completed, {} failed, {} refused, {} stopped, {} unknown. HEC-RAS showed {} message boxes.",
            self.counts.done,
            self.counts.completed,
            self.counts.failed,
            self.counts.refused,
            self.counts.stopped,
            self.counts.unknown,
            self.counts.boxes
        )
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn digest(data: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(data) {
        write!(&mut hex, "{byte:02x}").unwrap();
    }
    hex
}
fn fingerprint(path: &Path) -> io::Result<[u8; 32]> {
    crate::validate::hash(
        fs::File::open(path)?,
        &std::sync::atomic::AtomicBool::new(false),
    )
}

pub fn unchanged<T>(file: &Path, make: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let before = fingerprint(file).map_err(|_| "The results file cannot be read.")?;
    let result = make()?;
    if fingerprint(file).ok() != Some(before) {
        return Err("The results changed while the snapshot was being made.".into());
    }
    Ok(result)
}

pub fn clean(project: &Path, message: &str) -> String {
    message
        .lines()
        .map(|line| clean_line(project, line))
        .collect::<Vec<_>>()
        .join(" ")
}

// A relative path can also look like two words. Preserve known terms, units and dates.
fn path(word: &str) -> bool {
    let w = word.trim_matches(|c: char| !"./\\".contains(c) && !c.is_alphanumeric());
    let drive = word.as_bytes().windows(2).enumerate().any(|(i, p)| {
        p[0].is_ascii_alphabetic()
            && p[1] == b':'
            && (i == 0 || !word.as_bytes()[i - 1].is_ascii_alphanumeric())
    });
    if drive || w.contains('\\') {
        return true;
    }
    let term = w.trim_end_matches('.');
    if !term.contains('/') || matches!(term, "SA/2D" | "1D/2D" | "pow/powf" | "dss_output/dss_file")
    {
        return false;
    }
    if let Some(("ft" | "m" | "ft3" | "m3" | "in" | "mm" | "cm" | "km", "s" | "hr" | "h" | "day")) =
        term.split_once('/')
    {
        return false;
    }
    let date: Vec<_> = term.split('/').collect();
    !(date.len() == 3 && date.iter().all(|v| v.parse::<u16>().is_ok()))
}

fn without_name(s: &str, name: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::new();
    let n = name.chars().count();
    let lower = name.to_lowercase();
    let mut from = 0;
    for (i, _) in s.char_indices() {
        if i < from || s[..i].ends_with(word) {
            continue;
        }
        let end = s[i..].char_indices().nth(n).map_or(s.len(), |(j, _)| i + j);
        if !s[end..].starts_with(word) && s[i..end].to_lowercase() == lower {
            out.push_str(&s[from..i]);
            out.push('…');
            from = end;
        }
    }
    out + &s[from..]
}
fn clean_line(project: &Path, line: &str) -> String {
    let mut text = String::new();
    for word in line.split_whitespace() {
        if !text.is_empty() {
            text.push(' ');
        }
        if path(word) {
            let normal = |s: &str| s.replace('\\', "/").to_lowercase();
            let folder = normal(&project.to_string_lossy());
            text.push_str(
                if !folder.is_empty() && normal(line).contains(&(folder + "/")) {
                    "the project's folder"
                } else {
                    "[path omitted]"
                },
            );
            break;
        }
        text.push_str(word);
    }
    for var in ["USERNAME", "COMPUTERNAME", "USER", "HOSTNAME"] {
        if let Ok(name) = std::env::var(var)
            && !name.is_empty()
        {
            text = without_name(&text, &name);
        }
    }
    visible(&text)
}

pub fn visible(text: &str) -> String {
    let mut s = String::new();
    for c in text.chars().take(500) {
        if c.is_control()
            || matches!(c,'“'|'”'|'\u{200e}'|'\u{200f}'|'\u{061c}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        {
            s.extend(c.escape_unicode());
        } else {
            s.push(c);
        }
    }
    if text.chars().nth(500).is_some() {
        s.push_str("… [shortened]");
    }
    s
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Facts {
    pub project: String,
    pub plan: String,
    pub title: String,
    pub run: String,
    pub solver: String,
    pub version: String,
    pub started: String,
    pub outcome: String,
    pub reason: String,
    pub lines: Vec<String>,
    pub notes: Vec<String>,
    pub map: Option<MapFacts>,
    pub number: Option<u64>,
    pub counts: Option<Counts>,
    pub made: String,
}
impl Facts {
    pub fn stamp(&self) -> String {
        let tag = self
            .number
            .map_or_else(|| "not saved".into(), |n| n.to_string());
        format!("Snapshot {tag} · {}", self.made)
    }
    pub fn text(&self) -> String {
        let mut lines = vec![
            self.map
                .as_ref()
                .map_or_else(|| self.outcome.clone(), MapFacts::sentence),
            format!(
                "Project “{}” · Plan “{}” “{}”",
                self.project, self.plan, self.title
            ),
            format!(
                "Run “{}” · “{}” · version “{}”",
                self.run, self.solver, self.version
            ),
            format!("Started {} · {}", self.started, self.stamp()),
        ];
        if let Some(map) = &self.map {
            lines.extend(map.details());
        }
        if !self.reason.is_empty() {
            lines.push(format!("“{}”", self.reason));
        }
        lines.extend(self.lines.iter().map(|s| format!("“{s}”")));
        lines.extend(self.notes.iter().cloned());
        lines.join("\n")
    }
}
#[cfg(test)]
mod tests;

/// Plans started together, across solver slots and HEC-RAS versions.
#[derive(Default, Serialize, Deserialize)]
pub struct Jobs {
    groups: Vec<Group>,
}
#[derive(Serialize, Deserialize)]
struct Group {
    left: BTreeSet<String>,
    list: bool,
    totals: List,
    started: u64,
    #[serde(default)]
    episode: u64,
}
impl Jobs {
    pub fn begin(&mut self, keys: BTreeSet<String>) {
        if !keys.is_empty() {
            self.groups.push(Group {
                list: keys.len() > 1,
                left: keys,
                totals: List::default(),
                episode: 0,
                started: now(),
            });
        }
    }
    pub fn pending(&self) -> Vec<(String, u64)> {
        self.groups
            .iter()
            .flat_map(|g| g.left.iter().map(|k| (k.clone(), g.started)))
            .collect()
    }
    /// HEC-RAS started moving again. A later box with the same words is a new one.
    pub fn moving(&mut self, key: &str) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.left.contains(key)) {
            g.episode += 1;
        }
    }
    pub fn waiting(&mut self, key: &str, id: &str) -> bool {
        let Some(g) = self.groups.iter_mut().find(|g| g.left.contains(key)) else {
            return false;
        };
        let before = g.totals.counts.boxes;
        let first = g.totals.waiting(&format!("{key}/{}/{id}", g.episode));
        first || (!g.list && before != g.totals.counts.boxes)
    }
    pub fn finish(&mut self, key: &str, status: Status, reason: &str) -> (bool, Option<List>) {
        let Some(i) = self.groups.iter().position(|g| g.left.contains(key)) else {
            return (false, None);
        };
        let group = &mut self.groups[i];
        group.left.remove(key);
        let make = group.totals.finish(status, reason) || !group.list;
        let summary = if group.left.is_empty() {
            let group = self.groups.remove(i);
            group.list.then_some(group.totals)
        } else {
            None
        };
        (make, summary)
    }
}

pub fn started(unix: u64) -> String {
    if unix == 0 || unix > 253402300799 {
        return "not recorded".into();
    }
    let t = crate::engine::stamp(unix);
    format!(
        "{}-{}-{} {}:{}:{} UTC",
        &t[..4],
        &t[4..6],
        &t[6..8],
        &t[9..11],
        &t[11..13],
        &t[13..15]
    )
}

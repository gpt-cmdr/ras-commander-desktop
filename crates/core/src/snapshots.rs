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
            "kind":{"type":"string","enum":["map","run","get","list"]},
            "run":{"type":"string","description":"Run name from project_state."},
            "plan":{"type":"string","description":"Plan number instead of run. Defaults to the selected plan."},
            "quantity":{"type":"string","enum":["depth","water_surface","velocity"]},
            "number":{"type":"integer","minimum":1},
            "before":{"type":"integer","minimum":0},
            "place":{"type":"object","additionalProperties":false,
                "description":"Cell or face with area, river/reach/station, or position [x,y] in model units. Numbers start at zero.",
                "properties":{"cell":index,"face":index,"area":name,"river":name,"reach":name,"station":name,
                    "position":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2}}}
        })
    }
}

/// Counts also cover jobs that do not get a picture of their own.
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct List {
    pub done: usize,
    pub failed: usize,
    pub stopped: usize,
    pub unknown: usize,
    pub completed: usize,
    pub refused: usize,
    pub boxes: usize,
    reasons: BTreeSet<String>,
    seen: BTreeSet<String>,
}
impl List {
    pub fn finish(&mut self, status: Status, why: &str) -> bool {
        self.done += 1;
        match status {
            Status::Written => self.completed += 1,
            Status::Cancelled => self.stopped += 1,
            Status::Failed | Status::Refused => {
                if status == Status::Refused {
                    self.refused += 1;
                } else {
                    self.failed += 1;
                }
                // Leave one of the five extra pictures for the first box.
                return self.reasons.len() < 5 && self.reasons.insert(digest(why.as_bytes()));
            }
            _ => self.unknown += 1,
        }
        false
    }
    pub fn waiting(&mut self, id: &str) -> bool {
        if !self.seen.insert(digest(id.as_bytes())) {
            return false;
        }
        self.boxes += 1;
        self.boxes == 1
    }
    pub fn summary(&self) -> String {
        format!(
            "{} runs ended. {} completed, {} failed, {} refused, {} stopped, {} unknown. HEC-RAS showed {} message boxes.",
            self.done,
            self.completed,
            self.failed,
            self.refused,
            self.stopped,
            self.unknown,
            self.boxes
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
    format!("{:x}", Sha256::digest(data))
}
fn fingerprint(path: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

pub fn unchanged<T>(
    file: &Path,
    make: impl FnOnce(&str) -> Result<T, String>,
) -> Result<T, String> {
    let before = fingerprint(file).map_err(|_| "The results file cannot be read.")?;
    let result = make(&before)?;
    if fingerprint(file).ok() != Some(before) {
        return Err("The results changed while the snapshot was being made.".into());
    }
    Ok(result)
}

/// Keep the explanation before a path. The part after it can contain spaces and other paths.
pub fn clean(project: &Path, line: &str) -> String {
    let mut text = line.to_owned();
    for var in ["USERNAME", "COMPUTERNAME", "USER", "HOSTNAME"] {
        if let Ok(name) = std::env::var(var)
            && !name.is_empty()
        {
            while let Some(at) = text.to_ascii_lowercase().find(&name.to_ascii_lowercase()) {
                text.replace_range(at..at + name.len(), "…");
                if name == "…" {
                    break;
                }
            }
        }
    }
    let folder = project.to_string_lossy().replace('\\', "/").to_lowercase();
    let normal = line.replace('\\', "/").to_lowercase();
    let project_path = !folder.is_empty() && normal.contains(&folder);
    if let Some(at) = text.find(['\\', '/']) {
        let prefix = text[..at].trim_end_matches(':');
        let prefix = prefix
            .rsplit_once(char::is_whitespace)
            .map_or("", |(p, _)| p);
        let place = if project_path {
            "the project's folder"
        } else {
            "[file name omitted]"
        };
        text = format!("{prefix} {place}");
    }
    visible(&text)
}

pub fn visible(text: &str) -> String {
    let mut s = String::new();
    for c in text.chars().take(500) {
        if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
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
    pub number: u64,
    pub counts: Option<Value>,
    pub result_hash: Option<String>,
    pub made: String,
}
impl Facts {
    pub fn text(&self) -> String {
        let mut lines = vec![
            self.map
                .as_ref()
                .map_or_else(|| self.outcome.clone(), MapFacts::sentence),
            format!(
                "Project “{}” · Plan {} “{}”",
                self.project, self.plan, self.title
            ),
            format!(
                "Run {} · {} · version {}",
                self.run, self.solver, self.version
            ),
            format!(
                "Started {} · Snapshot {} made {}",
                self.started, self.number, self.made
            ),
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
    pub fn begin(&mut self, keys: BTreeSet<String>, list: bool) {
        // One action can feed both queues. The group is registered before either queue starts.
        if self.groups.iter().any(|g| keys.is_subset(&g.left)) {
            return;
        }
        if !keys.is_empty() {
            self.groups.push(Group {
                list: list || keys.len() > 1,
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
        let before = g.totals.boxes;
        let first = g.totals.waiting(&format!("{key}/{}/{id}", g.episode));
        first || (!g.list && before != g.totals.boxes)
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

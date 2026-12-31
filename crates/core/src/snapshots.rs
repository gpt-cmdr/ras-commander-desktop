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
    clean_lines(project, &[], message).join(" ")
}

/// Keep separate log lines so that a failure can lead with the last error.
pub fn clean_lines(project: &Path, folders: &[&Path], message: &str) -> Vec<String> {
    let mut roots = vec![(project.to_path_buf(), "the project's folder")];
    roots.extend(folders.iter().map(|p| (p.to_path_buf(), OMIT)));
    roots.push((std::env::temp_dir(), OMIT));
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        roots.push((home.into(), OMIT));
    }
    roots.sort_by_key(|(p, _)| std::cmp::Reverse(p.as_os_str().len()));
    let joined = message
        .replace("\\\r\n", "\\")
        .replace("\\\n", "\\")
        .replace("/\r\n", "/")
        .replace("/\n", "/");
    joined
        .lines()
        .filter(|s| !s.trim().is_empty())
        .map(|line| {
            let mut text = line.to_owned();
            for (root, label) in &roots {
                let folder = root.to_string_lossy();
                if !folder.is_empty() {
                    text = replace_matches(&text, &folder, label, true);
                }
            }
            // A closing quote limits a path containing spaces.
            let mut result = String::new();
            for fragment in text.split_inclusive(['"', '\'', '“', '”']) {
                let body = fragment.trim_end_matches(['"', '\'', '“', '”']);
                let mut rest = body;
                while !rest.is_empty() {
                    let word = rest.trim_start();
                    result.push_str(&rest[..rest.len() - word.len()]);
                    let end = word.find(char::is_whitespace).unwrap_or(word.len());
                    if path(&word[..end]) {
                        result.push_str(OMIT);
                        rest = after_path(word);
                    } else {
                        result.push_str(&word[..end]);
                        rest = &word[end..];
                    }
                }
                result.push_str(&fragment[body.len()..]);
            }
            for var in ["USERNAME", "COMPUTERNAME", "USER", "HOSTNAME"] {
                if let Ok(name) = std::env::var(var)
                    && !name.is_empty()
                {
                    result = without_name(&result, &name);
                }
            }
            visible(result.trim())
        })
        .collect()
}

const OMIT: &str = "[path omitted]";

fn after_path(word: &str) -> &str {
    let end = word.find(['"', '\'', '“', '”']).unwrap_or(word.len());
    let part = &word[..end];
    let first = part.find(char::is_whitespace).unwrap_or(end);
    let token = &part[..first];
    let has_extension = |s: &str| {
        s.rsplit(['/', '\\'])
            .next()
            .is_some_and(|file| file.contains('.'))
    };
    if has_extension(token) {
        return &word[first..];
    }
    // A space can be part of a folder. Resume at a file extension or the closing quote.
    for (at, _) in part.char_indices().filter(|(_, c)| c.is_whitespace()) {
        if has_extension(&part[..at]) {
            return &word[at..];
        }
    }
    &word[end..]
}

fn path(word: &str) -> bool {
    let lower = word
        .trim_matches(['(', ')', '[', ']', ',', ';', '.'])
        .to_lowercase();
    let w = lower.as_str();
    if w.contains('\\') || w.starts_with("file:") || w.contains("%5c") || w.contains("%2f") {
        return true;
    }
    if let Some((prefix, suffix)) = w.split_once(':')
        && prefix.ends_with(|c: char| c.is_ascii_alphabetic())
        && (prefix.len() == 1 || !prefix[..prefix.len() - 1].ends_with(char::is_alphanumeric))
        && (suffix.starts_with('/') || suffix.contains('.'))
    {
        return true;
    }
    let Some((head, tail)) = w.rsplit_once('/') else {
        return false;
    };
    if (w.starts_with('/') || w.starts_with("~/")) && !tail.is_empty() {
        return true;
    }
    if head.contains('/') && head.chars().any(char::is_alphabetic) {
        let unit = |s: &str| {
            matches!(
                s,
                "m" | "ft"
                    | "s"
                    | "hr"
                    | "in"
                    | "mm"
                    | "cm"
                    | "m3"
                    | "ft3"
                    | "m³"
                    | "ft³"
                    | "m²"
                    | "ft²"
                    | "kg"
                    | "lb"
            )
        };
        return !w.split('/').all(unit);
    }
    tail.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext,
            "txt"
                | "dss"
                | "hdf"
                | "h5"
                | "prj"
                | "rasmap"
                | "csv"
                | "log"
                | "json"
                | "xml"
                | "tif"
                | "shp"
                | "dll"
                | "exe"
                | "dat"
                | "zip"
                | "png"
                | "pdf"
        ) || (ext.len() == 3
            && ext.starts_with(['g', 'p', 'u', 'f'])
            && ext[1..].bytes().all(|b| b.is_ascii_digit()))
    })
}

fn without_name(s: &str, name: &str) -> String {
    replace_matches(s, name, "…", false)
}

fn replace_matches(s: &str, name: &str, replacement: &str, folder: bool) -> String {
    let fold = |s: &str| s.replace('\\', "/").to_uppercase();
    let needle = fold(name);
    let first = needle.chars().next();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::new();
    let mut from = 0;
    for (i, c) in s.char_indices() {
        if i < from
            || (!folder && s[..i].ends_with(word))
            || c.to_uppercase()
                .next()
                .map(|x| if x == '\\' { '/' } else { x })
                != first
        {
            continue;
        }
        let mut size = 0;
        for (j, next) in s[i..].char_indices() {
            size += next.to_uppercase().map(char::len_utf8).sum::<usize>();
            if size < needle.len() {
                continue;
            }
            let end = i + j + next.len_utf8();
            let rest = &s[end..];
            if fold(&s[i..end]) == needle
                && !rest.starts_with(word)
                && !(folder && rest.starts_with(['-', '.']))
            {
                out.push_str(&s[from..i]);
                out.push_str(replacement);
                from = if folder && rest.starts_with(['/', '\\']) {
                    s.len() - after_path(rest).len()
                } else {
                    end
                };
            }
            break;
        }
    }
    out + &s[from..]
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

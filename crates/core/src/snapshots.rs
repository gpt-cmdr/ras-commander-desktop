//! A snapshot is an immutable account of one run. Only the renderer needs window libraries.
use crate::{engine::Status, mcp::Reply, native::Outcome};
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
    /// Runs that HEC-RAS has finished, but whose files wait. Earlier versions counted them as unknown.
    #[serde(default)]
    pub not_kept_yet: usize,
    pub completed: usize,
    pub refused: usize,
    #[serde(rename = "message_boxes", alias = "boxes")]
    pub boxes: usize,
}
#[derive(Default)]
pub struct List {
    pub counts: Counts,
    reasons: BTreeSet<String>,
    seen: BTreeSet<String>,
}
impl List {
    pub fn finish(&mut self, outcome: impl Into<Outcome>, why: &str) -> bool {
        self.counts.done += 1;
        match outcome.into() {
            Outcome::NotKeptYet => self.counts.not_kept_yet += 1,
            Outcome::Ended(Status::Written) => self.counts.completed += 1,
            Outcome::Ended(Status::Cancelled) => self.counts.stopped += 1,
            outcome @ (Outcome::NotKept | Outcome::Ended(Status::Failed | Status::Refused)) => {
                if outcome == Status::Refused.into() {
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
        let (waiting, attention) = match self.counts.not_kept_yet {
            0 => (String::new(), ""),
            n => (
                format!(", {n} not kept yet"),
                " Files that are not kept yet need attention: see Runs.",
            ),
        };
        format!(
            "{} runs ended. {} completed, {} failed, {} refused, {} stopped, {} unknown{waiting}. HEC-RAS showed {} message boxes.{attention}",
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
        None,
        &|_| {},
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
    let lines = private_lines(project, folders, message);
    lines.iter().map(|s| visible(s)).collect()
}

/// The user and this computer. A program can be started without the variables that hold them, so the system is
/// asked too.
fn names() -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let held = ["USERNAME", "COMPUTERNAME", "USER", "HOSTNAME"].map(|v| std::env::var(v).ok());
        let all = held.into_iter().chain(crate::attempt::names()).flatten();
        let all = all.map(|name| name.trim().to_owned());
        all.filter(|name| !name.is_empty()).collect()
    })
}

/// The lines of a text without folders, the computer's name and the user's, as long as they are.
pub(crate) fn private_lines(project: &Path, folders: &[&Path], message: &str) -> Vec<String> {
    let mut roots = vec![(project.to_path_buf(), "the project's folder")];
    roots.extend(folders.iter().map(|p| (p.to_path_buf(), OMIT)));
    roots.push((std::env::temp_dir(), OMIT));
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        roots.push((home.into(), OMIT));
    }
    roots.sort_by_key(|(p, _)| std::cmp::Reverse(p.as_os_str().len()));
    let names = names();
    let joined = message
        .replace("\\\r\n", "\\")
        .replace("\\\n", "\\")
        .replace("/\r\n", "/")
        .replace("/\n", "/");
    joined
        .lines()
        .filter(|s| !s.trim().is_empty())
        .map(|line| {
            // A Windows path can contain spaces, but ": " starts the explanation.
            let mut result = String::new();
            for (n, part) in line.split(": ").enumerate() {
                if n != 0 {
                    result.push_str(": ");
                }
                let mut text = part.to_owned();
                for (root, label) in &roots {
                    let folder = root.to_string_lossy();
                    let folder = folder.trim_end_matches(['/', '\\']);
                    if !folder.is_empty() {
                        text = replace_matches(&text, folder, label, true);
                    }
                }
                // A space, dot or apostrophe can be part of the folder name.
                for word in text.split_inclusive(char::is_whitespace) {
                    if contains_path(word.trim_end()) {
                        result.push_str(OMIT);
                        break;
                    }
                    result.push_str(word);
                }
            }
            for name in names {
                result = without_name(&result, name);
            }
            result.trim().to_owned()
        })
        .collect()
}

/// A name that an engineer typed, up to the first folder in it. Everything else stays as it is, because a
/// changed name would be wrong: "C: channel 1/2", "Mill\Race" and a web address are no folders, and a river
/// can have somebody's name.
pub(crate) fn without_folder(name: &str) -> String {
    let (mut before, mut web) = (' ', false);
    for (at, c) in name.char_indices() {
        let rest = &name[at..];
        let start = |s: &str| (rest.get(..s.len())).is_some_and(|r| r.eq_ignore_ascii_case(s));
        web = !c.is_whitespace() && (web || WEB.into_iter().any(start));
        if !before.is_alphanumeric() && begins_path(rest, before, web) {
            return format!("{}{OMIT}", &name[..at]);
        }
        before = c;
    }
    name.to_owned()
}

const WEB: [&str; 2] = ["http://", "https://"];

/// In small letters, and with the signs of a path that an address writes as numbers.
fn first_word(text: &str) -> String {
    let word = text.split(char::is_whitespace).next().unwrap_or_default();
    let word = word.to_ascii_lowercase().replace("%2f", "/");
    word.replace("%5c", "\\").replace("%3a", ":")
}

/// Whether a text begins with a variable that a path follows, such as %USERPROFILE%/ or $HOME/.
fn begins_variable(text: &str) -> bool {
    if !text.starts_with(['$', '%']) {
        return false;
    }
    let end = text.find(['/', '\\']);
    let name = end.map_or("", |end| &text[..end]);
    // "$5/ft" and "50%/50%" are none.
    name.chars().filter(|c| c.is_alphabetic()).count() > 1
        && (name.starts_with('$') || name.matches('%').count() > 1)
}

/// `web` is whether this is within the address of a page, where only what can be nothing else is a folder.
fn begins_path(rest: &str, before: char, web: bool) -> bool {
    let word = first_word(rest);
    let end = WEB.into_iter().filter_map(|start| word.find(start)).min();
    let word = &word[..end.unwrap_or(word.len())];
    let slash = ['/', '\\'];
    let mut letters = word.chars();
    let first = letters.next().unwrap_or_default();
    let tail = letters.as_str();
    let more = |start: &str| word.len() > start.len() && word.starts_with(start);
    // A drive, a server, or an address of a file.
    if first.is_alphabetic()
        && (tail.strip_prefix(':')).is_some_and(|t| t.starts_with('/') || t.contains('\\'))
        || more(r"\\")
        || more("//") && before != ':'
        || more("file:")
        || word.contains("://")
    {
        return true;
    }
    if web || !before.is_whitespace() && !"\"'“”‘’([{=,;:|>".contains(before) {
        return false;
    }
    // From the root, from here, from home or from a variable.
    if tail.starts_with(char::is_alphanumeric) && first != '%' && slash.contains(&first) {
        return tail.contains(slash);
    }
    if [r".\", "./", r"..\", "../", r"~\", "~/"]
        .into_iter()
        .any(more)
        || "%$".contains(first) && tail.contains('\\')
        || begins_variable(word)
    {
        return true;
    }
    // A file of a model in a folder.
    let Some((_, file)) = word
        .rsplit_once(slash)
        .filter(|_| !word.starts_with("www."))
    else {
        return false;
    };
    let end = file.trim_end_matches(|c: char| !c.is_alphanumeric());
    let end = end.rsplit_once('.').map_or("", |(_, end)| end).as_bytes();
    matches!(end, b"prj" | b"hdf" | b"dss" | b"rasmap")
        || matches!(end, [a, b, c] if a.is_ascii_alphabetic() && b.is_ascii_digit() && c.is_ascii_digit())
}

const OMIT: &str = "[path omitted]";

fn contains_path(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    let signs = ["\\", "//", "%5c", "%2f", "%3a"];
    if signs.into_iter().any(|sign| lower.contains(sign)) {
        return true;
    }
    let filename = |name: &str| {
        name.rsplit_once('.').is_some_and(|(stem, ext)| {
            stem.contains(char::is_alphabetic) && ext.starts_with(char::is_alphabetic)
        })
    };
    if word
        .rsplit_once('/')
        .is_some_and(|(_, last)| filename(last))
    {
        return true;
    }
    let mut chars = lower.chars();
    let mut previous = None;
    loop {
        let here = chars.as_str();
        let Some(c) = chars.next() else { return false };
        let followed = |prefix: &str| here.strip_prefix(prefix).is_some_and(|s| !s.is_empty());
        if begins_variable(here)
            || !previous.is_some_and(|p: char| p.is_alphanumeric() || p == '_') && followed("file:")
        {
            return true;
        }
        if previous.is_none_or(|p| "=:([{<|,;\"'“”‘’~".contains(p)) {
            if ["/", "./", "../"].into_iter().any(followed) {
                return true;
            }
            if c.is_alphabetic() && chars.as_str().strip_prefix(':').is_some_and(filename) {
                return true;
            }
        }
        previous = Some(c);
    }
}

fn without_name(s: &str, name: &str) -> String {
    replace_matches(s, name, "…", false)
}

fn replace_matches(s: &str, name: &str, replacement: &str, folder: bool) -> String {
    let fold = |s: &str| s.replace('\\', "/").to_uppercase();
    let needle = fold(name);
    let first = needle.chars().next();
    // A program joins the names of the user and the computer to others with a line.
    let word = |c: char| c.is_alphanumeric() || folder && c == '_';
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
            let boundary = if folder {
                rest.is_empty()
                    || rest.starts_with(['/', '\\', '"', '“', '”'])
                    || (s[..i].ends_with('\'')
                        && rest
                            .strip_prefix('\'')
                            .is_some_and(|after| !after.starts_with(word)))
            } else {
                !rest.starts_with(word)
            };
            if boundary && fold(&s[i..end]) == needle {
                out.push_str(&s[from..i]);
                out.push_str(replacement);
                if folder && rest.starts_with(['/', '\\']) {
                    return out;
                }
                from = end;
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
#[derive(Default)]
pub struct Jobs {
    groups: Vec<Group>,
}
struct Group {
    left: BTreeSet<String>,
    list: bool,
    totals: List,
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
            });
        }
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
    pub fn finish(
        &mut self,
        key: &str,
        outcome: impl Into<Outcome>,
        reason: &str,
    ) -> (bool, Option<List>) {
        let Some(group) = self.groups.iter_mut().find(|g| g.left.contains(key)) else {
            return (false, None);
        };
        let make = group.totals.finish(outcome, reason) || !group.list;
        (make, self.leave(key))
    }
    /// Takes out a plan that is over, or that was not begun and so is not counted. Returns the list if
    /// that was the last one of it.
    pub fn leave(&mut self, key: &str) -> Option<List> {
        let i = self.groups.iter().position(|g| g.left.contains(key))?;
        let group = &mut self.groups[i];
        group.left.remove(key);
        if !group.left.is_empty() {
            return None;
        }
        let group = self.groups.remove(i);
        (group.list && group.totals.counts.done > 0).then_some(group.totals)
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

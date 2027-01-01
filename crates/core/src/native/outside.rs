//! HEC-RAS can write a catalogue even beside a DSS file it only reads.

use super::{CHANGED, Order, STOPPED, is_plan_result, plan_number};
use crate::sources;
use ras_commander_fast_hdf::catalog::SourceDocument;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Error, ErrorKind};
use std::ops::Range;
use std::path::{Component, Path, PathBuf, Prefix};

pub(super) fn loops_back(path: &Path, from: &Path, to: &Path) -> std::io::Result<bool> {
    let about = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    let link = {
        use std::os::windows::fs::MetadataExt as _;
        // Junctions are reparse points too.
        about.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let link = about.is_symlink();
    if link {
        let target = path.canonicalize()?;
        if to.canonicalize()?.starts_with(&target) {
            return Ok(true);
        }
        for parent in path.ancestors().skip(1) {
            if parent.canonicalize()?.starts_with(&target) {
                return Ok(true);
            }
            if parent == from {
                break;
            }
        }
    }
    Ok(false)
}

type File = (PathBuf, PathBuf, fs::Metadata);

/// What the copy is made of.
pub(super) struct Contents {
    /// The texts as the copy has them.
    pub texts: HashMap<PathBuf, Vec<u8>>,
    pub hashes: HashMap<PathBuf, [u8; 32]>,
    /// The files the plans write beside their results: where in the copy, and their names.
    pub written: HashMap<PathBuf, String>,
}

/// Read each chosen text once, before counting the bytes to copy.
pub(super) fn include(
    order: &Order,
    from: &Path,
    to: &Path,
    files: &mut Vec<File>,
    stopped: &dyn Fn() -> bool,
) -> Result<Contents, String> {
    let mut outside = Outside {
        geometry: order.task == super::Task::Geometry,
        root: from.canonicalize().map_err(|e| unreadable(from, &e))?,
        to,
        names: HashMap::new(),
        written: HashMap::new(),
    };
    let stem = order.project.file_stem().unwrap_or_default();
    let mut available = HashMap::new();
    for (path, _, _) in files.iter() {
        if path.parent() == Some(from)
            && path
                .file_stem()
                .is_some_and(|s| s.eq_ignore_ascii_case(stem))
        {
            available.insert(plan_number(path), path);
        }
    }
    let mut wanted: Vec<_> = order.plans.iter().map(|p| plan_number(p)).collect();
    wanted.push("prj".into());
    let mut hashes = HashMap::new();
    let mut texts = HashMap::new();
    // What `DSS File=dss` means, or a plan that names no other.
    let own = order.project.with_extension("dss");
    let own = own.file_name().unwrap_or_default();
    let mut mentioned = String::new();
    while let Some(ext) = wanted.pop() {
        let path = available.get(&ext);
        // Several plans can name it.
        if path.is_some_and(|path| texts.contains_key(*path)) {
            continue;
        }
        if stopped() {
            return Err(STOPPED.into());
        }
        let read = path.map(fs::read);
        // The copy gets this very text, so it has to be the one that a person was asked about.
        let raw = read.as_ref().and_then(|read| read.as_deref().ok());
        if order.texts.another(&ext, raw) {
            return Err(CHANGED.into());
        }
        let (Some(path), Some(read)) = (path, read) else {
            continue;
        };
        let mut bytes = read.map_err(|e| unreadable(path, &e))?;
        if order.task == super::Task::Geometry && (ext == "prj" || ext.starts_with('g')) {
            hashes.insert(path.to_path_buf(), super::geometry::text_hash(&ext, &bytes));
        }
        if bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"\xfe\xff") {
            return Err(format!(
                "{} is saved as UTF-16, and this program can't follow which files it names, so \
                 HEC-RAS was not started. Save it as UTF-8 and try again.",
                shown(path)
            ));
        }
        if !is_xml(&bytes) {
            bytes = whole_lines(bytes);
        }
        let plan = ext.starts_with('p') && ext != "prj";
        let mut named = Vec::new();
        if plan {
            named = checked_names(order, path, bytes.clone())?;
        }
        for name in named {
            match name.as_bytes()[0] {
                // Flow, geometry, sediment and water quality.
                b'u' | b'f' | b'q' | b'g' | b's' | b'w' => wanted.push(name),
                // A plan whose results this one starts from.
                b'p' => {
                    let stem = stem.to_string_lossy().to_ascii_lowercase();
                    mentioned.push_str(&format!("{stem}.{name}.hdf\n"));
                }
                _ => {}
            }
        }
        let mut names_dss = false;
        for line in bytes.split(|&b| b == b'\n') {
            if !plan && !line.contains(&b'H') && !line.contains(&b'h') {
                continue;
            }
            let text = String::from_utf8_lossy(line).to_ascii_lowercase();
            names_dss |=
                plan && text.trim_start().starts_with("dss file") && in_line(line, true).is_some();
            if text.contains(".hdf") {
                mentioned.push_str(&text);
                mentioned.push('\n');
            }
        }
        if plan && !names_dss {
            outside.writes(to.join(own), &own.to_string_lossy());
        }
        outside.rewrite(&mut bytes, &ext, stopped)?;
        texts.insert(path.to_path_buf(), bytes);
    }
    files.retain(|(path, _, _)| {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        !is_plan_result(&name) || mentioned.contains(&name)
    });
    for mut name in outside.names.into_values().filter(|n| n.read) {
        if stopped() {
            return Err(STOPPED.into());
        }
        // HEC-DSS adds the ending itself.
        if name.source.extension().is_none() && !name.source.exists() {
            name.source.set_extension("dss");
            name.local.set_extension("dss");
        }
        match fs::metadata(&name.source) {
            Ok(about) if about.is_file() => files.push((name.source, to.join(name.local), about)),
            Ok(_) => {
                let folder = shown(&name.source);
                return Err(format!(
                    "{folder} is a folder, but the plan names it as a file"
                ));
            }
            Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                return Err(unreadable(&name.source, &e));
            }
            // It isn't there, which the window says before. HEC-RAS finds nothing in the copy either.
            Err(_) => {}
        }
    }
    Ok(Contents {
        texts,
        hashes,
        written: outside.written,
    })
}

/// A plan's keys as the list of plans reads them, so without those in its description.
pub(super) fn keys(plan: &Path, text: Vec<u8>) -> Result<SourceDocument, String> {
    SourceDocument::from_bytes(plan, whole_lines(text))
        .map_err(|e| unreadable(plan, &Error::other(e.message)))
}

/// Both programs must refuse a plan that points to inputs nobody checked.
pub(super) fn checked_names(
    order: &Order,
    path: &Path,
    bytes: Vec<u8>,
) -> Result<Vec<String>, String> {
    let from = path.parent().unwrap_or(path);
    let keys = keys(path, bytes)?;
    let named = beside(&keys);
    // The list of plans finds a file of another name too, which nobody compares.
    let mut files = ["Geom File", "Flow File"]
        .iter()
        .flat_map(|k| keys.values(k));
    let unseen = |v: &str| {
        let compared = named.contains(&v.to_ascii_lowercase());
        !compared && from.join(v.replace('\\', "/")).is_file()
    };
    if !order.texts.is_empty() && files.any(unseen) {
        return Err(CHANGED.into());
    }
    Ok(named)
}

/// The files beside it that a plan names, such as `g04` for `Geom File=g04`.
pub(super) fn beside(plan: &SourceDocument) -> Vec<String> {
    let named = plan.records.iter().filter_map(|r| {
        let name = r.value.as_ref()?.to_ascii_lowercase();
        let number = name.strip_prefix(|c: char| c.is_ascii_lowercase())?;
        let numbered = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
        (numbered && r.key.to_ascii_lowercase().ends_with(" file")).then_some(name)
    });
    named.collect()
}

/// A path as people write it. Windows itself puts `\\?\` in front of some.
pub(super) fn shown(path: &Path) -> String {
    let path = path.display().to_string();
    match path.strip_prefix(r"\\?\") {
        Some(p) => match p.strip_prefix(r"UNC\") {
            Some(p) => format!(r"\\{p}"),
            None => p.to_owned(),
        },
        None => path,
    }
}

pub(super) fn unreadable(path: &Path, e: &Error) -> String {
    format!(
        "HEC-RAS was not started because a file can't be read. If another program has the file open, \
         close that program and try again. ({e})\n{}",
        shown(path)
    )
}

/// What a text wants of a file it names.
#[derive(Clone, Copy, PartialEq)]
enum Use {
    Reads,
    Writes,
    /// It names the file, but has it switched off.
    Off,
    /// It reads the file where it is: other files can belong to it.
    InPlace,
}

struct Name {
    source: PathBuf,
    /// Its place in the copy.
    local: PathBuf,
    read: bool,
}

struct Outside<'a> {
    geometry: bool,
    root: PathBuf,
    to: &'a Path,
    // A plan can name an output before a flow names the same file as an input.
    names: HashMap<PathBuf, Name>,
    written: HashMap<PathBuf, String>,
}

impl Outside<'_> {
    fn rewrite(
        &mut self,
        bytes: &mut Vec<u8>,
        ext: &str,
        stopped: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let xml = is_xml(bytes);
        let mut changes = Vec::new();
        for (range, kind) in names(bytes, xml, ext) {
            if stopped() {
                return Err(STOPPED.into());
            }
            let named = Self::named(&self.root, &bytes[range.clone()], xml);
            let path = &named.path;
            if kind == Use::InPlace {
                let tried = match fs::metadata(path) {
                    Ok(about) if about.is_dir() => fs::read_dir(path).map(drop),
                    Ok(_) => fs::File::open(path).map(drop),
                    Err(e) if e.kind() == ErrorKind::PermissionDenied => Err(e),
                    Err(_) => Ok(()),
                };
                tried.map_err(|e| unreadable(path, &e))?;
                continue;
            }
            let Some(local) = self.local(&named, kind)? else {
                continue;
            };
            let mut name = format!(".\\{}", local.to_string_lossy().replace('/', "\\"));
            if xml {
                name = name.replace('&', "&amp;");
            }
            let name = if named.utf8 {
                name.into_bytes()
            } else {
                name.chars()
                    .map(|c| {
                        (0..=255)
                            .find(|&b| windows_1252(b) == c)
                            .ok_or_else(|| format!("HEC-RAS has no letters for the name {name}"))
                    })
                    .collect::<Result<_, _>>()?
            };
            changes.push((range, name));
        }
        for (range, name) in changes.into_iter().rev() {
            bytes.splice(range, name);
        }
        Ok(())
    }

    /// The file a text means. HEC-RAS writes Windows-1252, other programs don't always, and some
    /// names are good text in both. Then the file that is there counts.
    fn named(root: &Path, value: &[u8], xml: bool) -> Named {
        let named = |name: String, utf8| {
            let mut name = name.replace('\\', std::path::MAIN_SEPARATOR_STR);
            if xml {
                for (code, letter) in [("&apos;", "'"), ("&amp;", "&")] {
                    name = name.replace(code, letter);
                }
            }
            let path = PathBuf::from(name);
            let within = path
                .components()
                .all(|c| matches!(c, Component::CurDir | Component::Normal(_)));
            let path = match drive(&path) {
                // `C:name` is meant from the folder HEC-RAS works in. On another drive that is its root.
                Some(letter) if !path.has_root() => {
                    let rest: PathBuf = path.components().skip(1).collect();
                    if drive(root) == Some(letter) {
                        root.join(rest)
                    } else {
                        PathBuf::from(format!("{}:\\", char::from(letter))).join(rest)
                    }
                }
                _ => root.join(path),
            };
            Named { path, utf8, within }
        };
        let ansi = named(value.iter().copied().map(windows_1252).collect(), false);
        if let Ok(name) = std::str::from_utf8(value)
            && !name.is_ascii()
        {
            let utf8 = named(name.to_owned(), true);
            if utf8.path.exists() && !ansi.path.exists() {
                return utf8;
            }
        }
        ansi
    }

    /// Where the copy has a file, if its text has to say something else than before.
    fn local(&mut self, named: &Named, kind: Use) -> Result<Option<PathBuf>, String> {
        let source = real(&named.path);
        let file = source.file_name().unwrap_or_default().to_string_lossy();
        if let Ok(local) = source.strip_prefix(&self.root)
            && !local.components().any(|c| c == Component::ParentDir)
        {
            if kind == Use::Writes {
                self.writes(self.to.join(local), &file);
            }
            return Ok((!named.within).then(|| local.to_owned()));
        }
        // The same file, also with letters of another size where there is nothing to ask yet.
        let key = one_case(&source);
        let local = match self.names.get_mut(&key) {
            Some(known) => {
                known.read |= kind == Use::Reads;
                known.local.clone()
            }
            None => {
                let local = self.new_folder()?.join(plain(&file));
                let name = Name {
                    source: source.clone(),
                    local: local.clone(),
                    read: kind == Use::Reads,
                };
                self.names.insert(key, name);
                local
            }
        };
        if kind == Use::Writes {
            self.writes(self.to.join(&local), &file);
        }
        Ok(Some(local))
    }

    /// Takes note of a file that a plan writes.
    fn writes(&mut self, path: PathBuf, name: &str) {
        // Windows can't store every name that a text can hold.
        let bad = |c: char| c.is_control() || "\"<>|?*:".contains(c);
        let name = if name.contains(bad) {
            plain(name)
        } else {
            name.to_owned()
        };
        // HEC-DSS adds the ending itself.
        if path.extension().is_none() {
            self.written
                .insert(path.with_extension("dss"), format!("{name}.dss"));
        }
        self.written.insert(path, name);
    }

    /// A folder of the copy that the project doesn't have.
    fn new_folder(&self) -> Result<PathBuf, String> {
        for n in self.names.len() + 1.. {
            let folder = PathBuf::from(format!("outside-{n}"));
            if self.root.join(&folder).exists() {
                continue;
            }
            if self.geometry {
                crate::attempt::inside(self.to).map_err(crate::attempt::reason)?;
            }
            match fs::create_dir(self.to.join(&folder)) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("could not write beside the project: {e}")),
                Ok(()) => return Ok(folder),
            }
        }
        unreachable!()
    }
}

/// Whether a text is XML, which the programs that read it take with any ends of lines.
fn is_xml(bytes: &[u8]) -> bool {
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    text.trim_ascii_start().starts_with(b"<")
}

/// Ends lines the way HEC-RAS reads them. In a text of `\n` it finds nothing and waits, and `\r\r\n`
/// are two lines for it, so that it misses values (tried with version 6.6).
pub(super) fn whole_lines(text: Vec<u8>) -> Vec<u8> {
    if text.contains(&0) {
        return text;
    }
    let mut whole = Vec::with_capacity(text.len() + text.len() / 16);
    let mut n = 0;
    while n < text.len() {
        let returns = text[n..].iter().take_while(|&&c| c == b'\r').count();
        n += returns;
        if text.get(n) == Some(&b'\n') {
            whole.extend(b"\r\n");
            n += 1;
        } else if returns > 0 {
            whole.extend(b"\r\n".repeat(returns));
        } else {
            whole.push(text[n]);
            n += 1;
        }
    }
    whole
}

/// A file a text names.
struct Named {
    path: PathBuf,
    /// Whether the text names it in UTF-8.
    utf8: bool,
    /// Whether the name leads nowhere else than into the project's folder, also in the copy.
    within: bool,
}

/// The same for every way to write a path in large and small letters, where they don't differ.
pub(super) fn one_case(path: &Path) -> PathBuf {
    if cfg!(windows) {
        path.to_string_lossy().to_lowercase().into()
    } else {
        path.to_owned()
    }
}

fn drive(path: &Path) -> Option<u8> {
    match path.components().next()? {
        Component::Prefix(p) => match p.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => Some(d.to_ascii_uppercase()),
            _ => None,
        },
        _ => None,
    }
}

/// Where a path leads, also when the file or its folder isn't there.
fn real(path: &Path) -> PathBuf {
    let whole = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let known = whole.ancestors().find_map(|folder| {
        let real = folder.canonicalize().ok()?;
        let rest = whole.strip_prefix(folder).ok()?;
        // Joining nothing would add a separator.
        Some(if rest.as_os_str().is_empty() {
            real
        } else {
            real.join(rest)
        })
    });
    known.unwrap_or(whole)
}

/// A name for the copy that is the same in every code page and that Windows can store.
fn plain(name: &str) -> String {
    let good = |c: char| c.is_ascii_graphic() && !"\"<>|?*:&".contains(c) || c == ' ';
    if !name.is_empty() && name.chars().all(good) {
        return name.to_owned();
    }
    match name.rsplit_once('.') {
        Some((_, e)) if e.chars().all(|c| c.is_ascii_alphanumeric()) => format!("file.{e}"),
        _ => "file".into(),
    }
}

fn windows_1252(b: u8) -> char {
    if (0x80..0xa0).contains(&b) {
        "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ"
            .chars()
            .nth((b - 0x80) as usize)
            .unwrap()
    } else {
        char::from(b)
    }
}

/// The names of files in a text, and what it wants of each.
fn names(text: &[u8], xml: bool, ext: &str) -> Vec<(Range<usize>, Use)> {
    if xml {
        return in_xml(text);
    }
    let writes = ext == "prj" || ext.starts_with('p');
    let off = if ext.starts_with('u') {
        sources::switched_off(&String::from_utf8_lossy(text))
    } else {
        HashSet::new()
    };
    let mut found = Vec::new();
    let mut offset = 0;
    for (n, line) in text.split_inclusive(|&b| b == b'\n').enumerate() {
        if let Some((value, mut kind)) = in_line(line, writes) {
            if off.contains(&n) {
                kind = Use::Off;
            }
            found.push((offset + value.start..offset + value.end, kind));
        }
        offset += line.len();
    }
    found
}

/// Sediment and quasi-steady flow files: `<DSS File="rain.dss" Path="/A/B/"/>`.
fn in_xml(text: &[u8]) -> Vec<(Range<usize>, Use)> {
    let find = |from: usize, what: &[u8]| {
        let at = text[from..].windows(what.len()).position(|w| w == what);
        at.map(|n| from + n)
    };
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(tag) = find(at, b"<DSS ") {
        at = find(tag, b">").unwrap_or(text.len());
        if let Some(name) = find(tag, b" File=\"").filter(|&n| n < at) {
            let start = name + b" File=\"".len();
            if let Some(end) = find(start, b"\"").filter(|&end| end > start) {
                found.push((start..end, Use::Reads));
            }
        }
    }
    found
}

fn in_line(line: &[u8], writes: bool) -> Option<(Range<usize>, Use)> {
    let mut start = 0;
    let mut equal = line.iter().position(|&b| b == b'=')?;
    if line[..equal].to_ascii_lowercase().ends_with(b"met bc") {
        start = line.iter().position(|&b| b == b'|')? + 1;
        equal = start + line[start..].iter().position(|&b| b == b'=')?;
    }
    let key = line[start..equal].to_ascii_lowercase();
    let key = key.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&key);
    let mut value = line[equal + 1..].trim_ascii();
    if let [b'"', inner @ .., b'"'] = value {
        value = inner;
    }
    let is = |ends: &[&str]| {
        ends.iter()
            .any(|e| key.trim_ascii_end().ends_with(e.as_bytes()))
    };
    let kind = if value.is_empty() || is(&["dss file"]) && value.eq_ignore_ascii_case(b"dss") {
        return None;
    } else if writes && (key == b"dss file" || is(&["dss export filename", "gradation file name"]))
    {
        Use::Writes
    } else if is(&["gdal filename", "gdal folder"]) {
        Use::InPlace
    } else if is(&[
        "dss file",
        "dss filename",
        "restart filename",
        "prior ws filename",
        "hotstart file",
        "specific gage file",
    ]) {
        Use::Reads
    } else {
        return None;
    };
    let start = value.as_ptr() as usize - line.as_ptr() as usize;
    Some((start..start + value.len(), kind))
}

/// Use the same names and switched-off boundaries as the copy for HEC-RAS.
pub(super) fn inputs(file: &Path) -> Result<Vec<PathBuf>, String> {
    let root = file.parent().unwrap_or(Path::new("."));
    let bytes = fs::read(file).map_err(|e| unreadable(file, &e))?;
    let xml = is_xml(&bytes);
    let mut files = Vec::new();
    for (range, kind) in names(&bytes, xml, &plan_number(file)) {
        if matches!(kind, Use::Reads | Use::InPlace) {
            let mut path = Outside::named(root, &bytes[range], xml).path;
            if path.extension().is_none() && !path.exists() {
                path.set_extension("dss");
            }
            files.push(path);
        }
    }
    Ok(files)
}

//! HEC-RAS can write a catalogue even beside a DSS file it only reads.

use super::{Order, STOPPED, is_plan_result, plan_number};
use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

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

/// Read each chosen text once, before counting the bytes to copy.
pub(super) fn include(
    order: &Order,
    from: &Path,
    to: &Path,
    files: &mut Vec<File>,
    cancel: &AtomicBool,
) -> Result<HashMap<PathBuf, Vec<u8>>, String> {
    let root = from
        .canonicalize()
        .map_err(|e| format!("{}: {e}", from.display()))?;
    let mut outside = Outside {
        root,
        to,
        names: HashMap::new(),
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
    let mut texts = HashMap::new();
    let mut mentioned = String::new();
    while let Some(ext) = wanted.pop() {
        let Some(path) = available.remove(&ext) else {
            continue;
        };
        let mut bytes =
            fs::read(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
        let project = ext == "prj";
        let plan = !project && ext.starts_with('p');
        for line in bytes.split(|&b| b == b'\n') {
            if cancel.load(Ordering::Relaxed) {
                return Err(STOPPED.into());
            }
            if !plan && !line.contains(&b'H') && !line.contains(&b'h') {
                continue;
            }
            let text = String::from_utf8_lossy(line).to_ascii_lowercase();
            if plan
                && let Some((key, value)) = text.trim_start_matches('\u{feff}').split_once('=')
                && matches!(key.trim(), "flow file" | "geom file")
                && matches!(
                    value.trim().as_bytes(),
                    [b'u' | b'f' | b'q' | b'g', b'0'..=b'9', b'0'..=b'9']
                )
            {
                wanted.push(value.trim().to_owned());
            }
            if text.contains(".hdf") {
                mentioned.push_str(&text);
                mentioned.push('\n');
            }
        }
        outside.rewrite(&mut bytes, project || plan, cancel)?;
        texts.insert(path.clone(), bytes);
    }
    files.retain(|(path, _, _)| {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        !is_plan_result(&name) || mentioned.contains(&name)
    });
    for (source, (local, read)) in outside.names {
        if read {
            let about = fs::metadata(&source)
                .map_err(|e| format!("could not read {}: {e}", source.display()))?;
            files.push((source, to.join(local), about));
        }
    }
    Ok(texts)
}

struct Outside<'a> {
    root: PathBuf,
    to: &'a Path,
    // A plan can name an output before a flow names the same file as an input.
    names: HashMap<PathBuf, (PathBuf, bool)>,
}

impl Outside<'_> {
    fn rewrite(
        &mut self,
        bytes: &mut Vec<u8>,
        writes_dss: bool,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let mut changes = Vec::new();
        let mut offset = 0;
        for line in bytes.split_inclusive(|&b| b == b'\n') {
            if cancel.load(Ordering::Relaxed) {
                return Err(STOPPED.into());
            }
            let end = offset + line.trim_ascii_end().len();
            offset += line.len();
            let Some((value, output)) = filename(line, writes_dss) else {
                continue;
            };
            let utf8 = std::str::from_utf8(value);
            let name = match utf8 {
                Ok(name) => name.to_owned(),
                Err(_) => value.iter().copied().map(windows_1252).collect(),
            };
            if let Some(local) = self.local(&name, output)? {
                let name = format!(".\\{}", local.to_string_lossy().replace('/', "\\"));
                let replacement = if utf8.is_ok() {
                    name.into_bytes()
                } else {
                    name.chars()
                        .map(|c| {
                            (0..=255)
                                .find(|&b| windows_1252(b) == c)
                                .ok_or_else(|| format!("cannot write the file name {name}"))
                        })
                        .collect::<Result<_, _>>()?
                };
                changes.push((end - value.len()..end, replacement));
            }
        }
        for (range, name) in changes.into_iter().rev() {
            bytes.splice(range, name);
        }
        Ok(())
    }

    fn local(&mut self, name: &str, output: bool) -> Result<Option<PathBuf>, String> {
        let path = PathBuf::from(name.replace('\\', std::path::MAIN_SEPARATOR_STR));
        let source = self.root.join(&path);
        let resolved = match source.canonicalize() {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound && !output => return Ok(None),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                // An output can be new. Resolve its folder instead.
                match (source.parent(), source.file_name()) {
                    (Some(parent), Some(file)) => parent
                        .canonicalize()
                        .unwrap_or_else(|_| parent.to_owned())
                        .join(file),
                    _ => return Err(format!("expected a file name in {name}")),
                }
            }
            Err(e) => return Err(format!("could not read {}: {e}", source.display())),
        };
        if let Ok(local) = resolved.strip_prefix(&self.root)
            && !local.components().any(|c| c == Component::ParentDir)
        {
            if path
                .components()
                .all(|c| matches!(c, Component::CurDir | Component::Normal(_)))
            {
                return Ok(None);
            }
            return Ok(Some(local.to_owned()));
        }
        if let Some((local, read)) = self.names.get_mut(&resolved) {
            *read |= !output;
            return Ok(Some(local.clone()));
        }
        let file = resolved
            .file_name()
            .ok_or_else(|| format!("expected a file name in {name}"))?;
        let mut n = self.names.len();
        let local = loop {
            n += 1;
            let folder = format!("outside-{n}");
            if self.root.join(&folder).exists() {
                continue;
            }
            match fs::create_dir(self.to.join(&folder)) {
                Ok(()) => break Path::new(&folder).join(file),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("could not make a folder for {name}: {e}")),
            }
        };
        self.names.insert(resolved, (local.clone(), !output));
        Ok(Some(local))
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

fn filename(line: &[u8], writes_dss: bool) -> Option<(&[u8], bool)> {
    let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
    let mut equal = line.iter().position(|&b| b == b'=')?;
    if line[..equal]
        .trim_ascii()
        .to_ascii_lowercase()
        .ends_with(b"met bc")
    {
        let pipe = line.iter().position(|&b| b == b'|')?;
        equal = pipe + line[pipe..].iter().position(|&b| b == b'=')?;
    }
    let key = line[..equal].trim_ascii().to_ascii_lowercase();
    let value = line[equal + 1..].trim_ascii();
    if value.is_empty() || key.ends_with(b"dss file") && value.eq_ignore_ascii_case(b"dss") {
        return None;
    }
    let export = key.ends_with(b"dss export filename");
    if export
        || key.ends_with(b"dss file")
        || key.ends_with(b"dss filename")
        || key.ends_with(b"restart filename")
        || key.ends_with(b"prior ws filename")
    {
        Some((value, export || writes_dss && key == b"dss file"))
    } else {
        None
    }
}

//! Gives a plan the set of files the engine reads.
//!
//! HEC-RAS keeps one `.x##` file for each geometry and writes into it the short identifier of the
//! plan it computed last. The engine compares that identifier with the plan's own and refuses the
//! others, so plans that share a geometry could not all run. The rest of the file describes the
//! geometry. Such a plan is read from a folder of its own, with a copy of the file that names it.
//! The project's own files stay as they are.

use crate::project::Companions;
use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) const PLAN_NAMES: &str = "Project Title, Plan Title and Plan ShortID";
const FIRST_SECTION: &str = "Section - Arrays Sizes";

/// How the folder for a look at a plan begins. It is beside the one for runs, which others can begin to
/// use at any moment, so only what belongs to the look is removed after it.
pub const LOOK: &str = ".ras-commander-look-";

/// Where the engine reads a plan from. A folder made for it is removed when this is dropped.
#[derive(Debug)]
pub struct Stage {
    input: PathBuf,
    made: Option<(PathBuf, String)>,
}

fn failed(what: &Path, e: std::io::Error) -> String {
    format!("could not prepare {} for this plan: {e}", what.display())
}

impl Stage {
    /// A look can find folders left by an earlier program with the same process number.
    pub fn for_look(input: &Path, companions: &Companions, runs: &Path) -> Result<Self, String> {
        Self::prepare(input, companions, || {
            // Windows may still be removing a folder when the next look gets its turn.
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            loop {
                let n = NEXT.fetch_add(1, Ordering::Relaxed);
                let dir = runs.with_file_name(format!("{LOOK}{}-{n}", std::process::id()));
                match std::fs::create_dir(&dir) {
                    Ok(()) => return Ok(dir),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(failed(&dir, e)),
                }
            }
        })
    }

    /// `dir` is made only when the plan needs files of its own. It must not exist yet.
    pub fn new(input: &Path, companions: &Companions, dir: &Path) -> Result<Self, String> {
        Self::prepare(input, companions, || {
            let parent = dir.parent().unwrap_or(Path::new("."));
            std::fs::create_dir_all(parent).map_err(|e| failed(parent, e))?;
            std::fs::create_dir(dir).map_err(|e| failed(dir, e))?;
            Ok(dir.to_owned())
        })
    }

    fn prepare(
        input: &Path,
        companions: &Companions,
        make_dir: impl FnOnce() -> Result<PathBuf, String>,
    ) -> Result<Self, String> {
        let as_it_is = || Self {
            input: input.to_owned(),
            made: None,
        };
        // Whatever else is wrong with these files is for the engine to say.
        let read = |p: &Path| std::fs::read(p).ok();
        let (Some(boundary), Some(execution)) =
            (read(&companions.boundary), read(&companions.execution))
        else {
            return Ok(as_it_is());
        };
        let Some(own) = line_after(&boundary, PLAN_NAMES, 3) else {
            return Ok(as_it_is());
        };
        let Some(stated) = line_after(&execution, FIRST_SECTION, 1) else {
            return Ok(as_it_is());
        };
        let own = boundary[own].trim_ascii();
        if own.is_empty() || own == execution[stated.clone()].trim_ascii() {
            return Ok(as_it_is());
        }
        let mut named = own.to_vec();
        named.resize(own.len().max(stated.len()), b' ');
        let mut copy = execution;
        copy.splice(stated, named);

        let dir = make_dir()?;
        let name = |p: &Path| dir.join(p.file_name().unwrap_or_default());
        let staged = Self {
            input: name(input),
            made: Some((
                dir.to_owned(),
                format!(
                    "HEC-RAS last wrote {} for another plan with the same geometry. This plan read a \
                     copy that carries its own short identifier.",
                    companions
                        .execution
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                ),
            )),
        };
        // A second name for the same file takes no space. Not every disk can do that.
        std::fs::hard_link(input, &staged.input)
            .or_else(|_| std::fs::copy(input, &staged.input).map(|_| ()))
            .map_err(|e| failed(input, e))?;
        std::fs::write(name(&companions.boundary), &boundary)
            .map_err(|e| failed(&companions.boundary, e))?;
        std::fs::write(name(&companions.execution), copy)
            .map_err(|e| failed(&companions.execution, e))?;
        Ok(staged)
    }

    /// The plan HDF to give the engine.
    pub fn input(&self) -> &Path {
        &self.input
    }

    /// What was changed for this plan, if anything.
    pub fn note(&self) -> Option<String> {
        self.made.as_ref().map(|(_, note)| note.clone())
    }
}

/// Tells what the files of a plan hold from anything else they could hold, as long as this program
/// runs. It reads them whole, as the engine does.
pub fn contents(input: &Path, companions: &Companions) -> u64 {
    static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    let mut all = KEY.build_hasher();
    let mut part = vec![0; 1 << 20];
    for path in [input, &companions.boundary, &companions.execution] {
        let mut length = 0;
        let mut read = || -> std::io::Result<()> {
            let mut file = std::fs::File::open(path)?;
            loop {
                match file.read(&mut part) {
                    Ok(0) => return Ok(()),
                    Ok(n) => {
                        all.write(&part[..n]);
                        length += n as u64;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
        };
        // One that cannot be read is not the same as an empty one.
        let whole = read().is_ok();
        all.write_u64(length);
        all.write_u8(u8::from(whole));
    }
    all.finish()
}

impl Drop for Stage {
    fn drop(&mut self) {
        if let Some((dir, _)) = &self.made {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// The place of the line `n` lines after the only line that says `title`, without its line ending.
pub(crate) fn line_after(file: &[u8], title: &str, n: usize) -> Option<std::ops::Range<usize>> {
    let mut start = 0;
    let mut lines = Vec::new();
    for line in file.split_inclusive(|b| *b == b'\n') {
        let end = start + line.len();
        let text = line.strip_suffix(b"\n").unwrap_or(line);
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        lines.push(start..start + text.len());
        start = end;
    }
    let mut at = lines
        .iter()
        .enumerate()
        .filter(|(_, r)| file[(*r).clone()].trim_ascii() == title.as_bytes());
    let (i, _) = at.next()?;
    if at.next().is_some() {
        return None;
    }
    lines.get(i + n).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_found_only_after_a_title_that_occurs_once() {
        let file = b"T\r\na\r\n b \r\n";
        let r = line_after(file, "T", 2).unwrap();
        assert_eq!(&file[r], b" b ");
        assert_eq!(line_after(file, "T", 3), None);
        assert_eq!(line_after(b"T\na\nT\nb\n", "T", 1), None);
    }

    #[test]
    fn a_plan_whose_files_name_it_is_read_where_it_is() {
        let dir = std::env::temp_dir().join(format!("ras-gui-stage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = Companions {
            boundary: dir.join("a.b01"),
            execution: dir.join("a.x01"),
        };
        let input = dir.join("a.p01.hdf");
        std::fs::write(&input, "hdf").unwrap();
        std::fs::write(&files.boundary, format!("{PLAN_NAMES}\nP\nT\nMine\n")).unwrap();
        let write = |id: &str| {
            std::fs::write(&files.execution, format!("{FIRST_SECTION}\n{id}\n1\n")).unwrap();
        };
        let own = dir.join("own");
        write("Mine     ");
        let stage = Stage::new(&input, &files, &own).unwrap();
        assert!(stage.input() == input && stage.note().is_none() && !own.exists());
        write("Yours");
        let stage = Stage::new(&input, &files, &own).unwrap();
        let read = |name: &str| std::fs::read_to_string(own.join(name)).unwrap();
        assert_eq!(read("a.x01"), format!("{FIRST_SECTION}\nMine \n1\n"));
        assert_eq!(read("a.p01.hdf"), "hdf");
        drop(stage);
        assert!(!own.exists() && input.exists());

        // Even after the first folder is gone its name must not be used again.
        let look = || Stage::for_look(&input, &files, &dir.join("runs")).unwrap();
        let first = look().input().to_owned();
        assert!(!first.parent().unwrap().exists());
        assert_ne!(look().input(), first);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

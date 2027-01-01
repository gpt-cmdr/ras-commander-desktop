//! Identity of the entire result, including parts for which there is no row.
use super::job::{Got, Not, stopped};
use super::read::File;
use super::{ROOM, Refused};
use ras_commander_fast_hdf::hdf::DecodeBudget;
use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, PartialEq)]
pub struct ResultFile {
    pub path: PathBuf,
    pub length: u64,
    pub modified: SystemTime,
    pub sha256: [u8; 32],
    pub origin: super::Origin,
}

pub enum Check<'a> {
    SizeAndDate,
    Contents {
        cancel: &'a AtomicBool,
        say: &'a dyn Fn(f64),
    },
}

impl ResultFile {
    pub fn matches(&self, path: &Path, check: Check) -> io::Result<bool> {
        let file = match std::fs::File::open(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            f => f?,
        };
        let about = file.metadata()?;
        if about.len() != self.length {
            return Ok(false);
        }
        match check {
            Check::SizeAndDate => Ok(about.modified()? == self.modified),
            Check::Contents { cancel, say } => {
                let tick = progress(self.length, say);
                Ok(hash(file, cancel, None, &tick)? == self.sha256)
            }
        }
    }
}

/// Read just the provenance in the file, without hashing the result or trusting a sidecar.
pub fn writer(path: &Path) -> Result<super::Run, Refused> {
    let budget = DecodeBudget::new(ROOM as u64 / 2, Duration::from_secs(10))
        .map_err(|e| Not::from(e.to_string()))?;
    Ok(File::open(path, 0, budget.into(), 0, &AtomicBool::new(false), &|_| {})?.run)
}

/// Inspect one result without starting a comparison. None if cancelled.
pub fn inspect(path: &Path, cancel: &AtomicBool) -> Result<Option<ResultFile>, Refused> {
    let read = || -> Got<ResultFile> {
        stopped(cancel)?;
        let budget = DecodeBudget::new(ROOM as u64 / 2, Duration::from_secs(10))
            .map_err(|e| e.to_string())?;
        let file = File::open(path, 0, budget.into(), ROOM / 16, cancel, &|_| {})?;
        inspected(&file, cancel)
    };
    let result = read();
    if stopped(cancel).is_err() {
        Ok(None)
    } else {
        result.map(Some).map_err(Into::into)
    }
}

fn inspected(file: &File, cancel: &AtomicBool) -> Got<ResultFile> {
    let found = hashes(&[file], cancel, true, &|_| {}).remove(0)?;
    file.unchanged()?;
    Ok(found)
}

/// A missing hash leaves a usable result, but no proof of which run wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HashIssue {
    ReadFailed,
    Stopped,
}

#[cfg(test)]
thread_local! {
    static STOP_ON_HASH: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

/// Make the hash take longer than everything leading up to it, then press Stop.
#[cfg(test)]
pub(crate) fn stop_on_hash(run: impl FnOnce(&AtomicBool) -> Option<f64>) {
    let cancel = AtomicBool::new(false);
    let start = std::time::Instant::now();
    STOP_ON_HASH.set(Some(start));
    let seconds = run(&cancel).unwrap();
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(seconds <= (STOP_ON_HASH.take().unwrap() - start).as_secs_f64());
}

pub(crate) fn result_hash(path: &Path, cancel: &AtomicBool) -> Result<[u8; 32], HashIssue> {
    #[cfg(test)]
    if let Some(start) = STOP_ON_HASH.get() {
        STOP_ON_HASH.set(Some(std::time::Instant::now()));
        std::thread::sleep(start.elapsed() + Duration::from_millis(1));
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    std::fs::File::open(path)
        .and_then(|file| hash(file, cancel, None, &|_| {}))
        .map_err(|_| {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                HashIssue::Stopped
            } else {
                HashIssue::ReadFailed
            }
        })
}

pub(super) fn progress(length: u64, say: &dyn Fn(f64)) -> impl Fn(usize) + '_ {
    let done = std::cell::Cell::new(0_u64);
    move |n| {
        done.set(done.get().saturating_add(n as u64));
        say((done.get() as f64 / length.max(1) as f64).min(1.));
    }
}

/// Hash while reading. Small files keep the exact same bytes for the HDF reader.
pub(crate) fn hash(
    mut file: impl Read,
    cancel: &AtomicBool,
    mut snapshot: Option<&mut Vec<u8>>,
    tick: &dyn Fn(usize),
) -> io::Result<[u8; 32]> {
    let mut digest = Sha256::new();
    let mut block = vec![0; 256 << 10];
    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = file.read(&mut block)?;
        if n == 0 {
            return Ok(digest.finalize().into());
        }
        digest.update(&block[..n]);
        tick(n);
        if let Some(data) = &mut snapshot {
            data.extend_from_slice(&block[..n]);
        }
    }
}

// The session returns decoded numbers and exposes neither the stored bytes nor a read hook.
// Stream the raw bytes once per distinct path at each check, with bounded memory.
pub(super) fn hashes(
    files: &[&File],
    cancel: &AtomicBool,
    initial: bool,
    tick: &dyn Fn(usize),
) -> Vec<Got<ResultFile>> {
    let mut found: Vec<Got<ResultFile>> = Vec::new();
    for file in files {
        let path = file.s.path();
        let read = || {
            stopped(cancel)?;
            if let Some(old) = found.iter().flatten().find(|r| r.path == path) {
                return Ok(old.clone());
            }
            let digest = match file.snapshot {
                Some(digest) if initial => Ok(digest),
                _ => std::fs::File::open(path).and_then(|f| hash(f, cancel, None, tick)),
            };
            let sha256 = digest.map_err(|e| Not {
                detail: Some(e.to_string()),
                ..Not::from(format!("{} can't be read.", path.display()))
            })?;
            Ok(ResultFile {
                path: path.to_owned(),
                length: file.before.length,
                modified: file.before.modified,
                sha256,
                origin: super::Origin {
                    file: file.run.clone(),
                    record: if initial {
                        super::origin::record(path, sha256)?
                    } else {
                        Err(super::RecordIssue::Absent)
                    },
                },
            })
        };
        found.push(read());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::read::made_up::{self, Values};
    #[test]
    fn a_failed_hash_is_not_an_earlier_run_without_a_hash() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert_eq!(
            result_hash(&path, &AtomicBool::new(true)),
            Err(HashIssue::Stopped)
        );
        assert_eq!(
            result_hash(&path.join("missing"), &AtomicBool::new(false)),
            Err(HashIssue::ReadFailed)
        );
    }

    #[test]
    fn stop_before_reading_another_block() {
        let go = AtomicBool::new(true);
        let mut bytes = &b"abc"[..];
        assert!(hash(&mut bytes, &go, None, &|_| {}).is_err());
        assert_eq!(bytes, b"abc");
    }

    #[test]
    fn a_change_after_opening_is_seen_before_inspection_returns() {
        let mut f = made_up::File::default();
        f.put(
            &format!("{}/Time", crate::validate::TIME),
            &[1],
            Values::F64(vec![0.]),
        );
        f.put("Geometry/Area", &[1], Values::I32(vec![1]));
        let path = std::env::temp_dir().join(format!("inspect-{}.hdf", std::process::id()));
        std::fs::write(&path, f.bytes()).unwrap();
        let go = AtomicBool::new(false);
        let files = File::both([&path, &path], &go, &|_| {}).unwrap();
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"x")
            .unwrap();
        assert!(
            inspected(&files[0], &go)
                .unwrap_err()
                .reason
                .contains("changed")
        );
        drop(files);
        std::fs::remove_file(&path).unwrap();
    }
}

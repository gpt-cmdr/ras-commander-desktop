//! Identity of the entire result, including parts for which there is no row.
use super::job::{Got, Not, stopped};
use super::read::File;
use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq)]
pub struct ResultFile {
    pub path: PathBuf,
    pub length: u64,
    pub modified: SystemTime,
    pub sha256: [u8; 32],
    pub origin: super::Origin,
}

pub enum Check {
    SizeAndDate,
    Contents,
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
            Check::Contents => Ok(hash(file, &AtomicBool::new(false))? == self.sha256),
        }
    }
}

/// A missing hash leaves a usable result, but no proof of which run wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HashIssue {
    ReadFailed,
    Stopped,
}

pub(crate) fn result_hash(path: &Path, cancel: &AtomicBool) -> Result<[u8; 32], HashIssue> {
    std::fs::File::open(path)
        .and_then(|file| hash(file, cancel))
        .map_err(|_| {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                HashIssue::Stopped
            } else {
                HashIssue::ReadFailed
            }
        })
}

fn hash(mut file: impl Read, cancel: &AtomicBool) -> io::Result<[u8; 32]> {
    let mut digest = Sha256::new();
    let mut block = vec![0; 1 << 20];
    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = file.read(&mut block)?;
        if n == 0 {
            return Ok(digest.finalize().into());
        }
        digest.update(&block[..n]);
    }
}

// The session returns decoded numbers and exposes neither the stored bytes nor a read hook.
// Stream the raw bytes once per distinct path at each check, with bounded memory.
pub(super) fn hashes(files: &[&File], cancel: &AtomicBool, initial: bool) -> Vec<Got<ResultFile>> {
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
                _ => std::fs::File::open(path).and_then(|f| hash(f, cancel)),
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
        assert!(hash(&mut bytes, &go).is_err());
        assert_eq!(bytes, b"abc");
    }
}

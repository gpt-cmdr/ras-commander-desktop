//! HEC-RAS runs on Windows only, and a solver is found again only there.

use super::{Control, EndState, Identity};
use std::path::Path;

pub(crate) fn host() -> Option<String> {
    Some(std::env::var("HOSTNAME").unwrap_or_default())
}

pub(crate) fn identify(_: u32) -> Option<Identity> {
    None
}

pub(crate) fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::hard_link(from, to)?;
    std::fs::remove_file(from)
}

pub(crate) enum Candidate {}

pub(crate) fn scan(_: &str) -> Option<Vec<Candidate>> {
    None
}

pub(crate) fn find(
    _: &[Candidate],
    _: &[String],
    _: Option<&Path>,
) -> Result<Option<Identity>, ()> {
    Err(())
}

pub(crate) fn watch(_: &Identity, _: Option<&Control>) -> Result<EndState, ()> {
    Err(())
}

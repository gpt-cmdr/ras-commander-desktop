//! Project inspection, engine runs and results for `ras-commander-desktop`, without a UI.
//!
//! - [`project`]: a HEC-RAS project's plans, and which of them the engine has an input file for.
//! - [`engine`]: runs the `fast-unsteady` executable as a child process and records each run.
//! - [`progress`]: what a run is doing and how far it is, in words.
//! - [`turns`]: how many looks at plans it takes at the same time.
//! - [`prepared`]: whether the files prepared for a plan are whole and belong together.
//! - [`refusals`]: what the engine has against a plan, in plain words.
//! - [`results`]: summaries of a plan HDF, and a quick comparison of two of them.
//! - [`validate`]: two results of the same plan side by side, quantity by quantity.
//! - [`table_compare`]: the geometry tables of two files side by side.
//! - [`layers`]: map layers read from a plan HDF.
//! - [`mapper`]: RAS Mapper's list of a project's layers, and its terrains and classifications.
//! - [`commands`]: what an agent can ask of the open window, defined once.
//! - [`consents`]: what a person allowed for the next starts too, on this computer.
//! - [`mcp`]: serves those commands to an MCP client on this computer.
//!
//! Nothing here writes to a HEC-RAS file. Runs go into new folders under `fast-unsteady-runs`.

mod attempt;
pub mod commands;
pub mod consents;
pub mod copy;
pub mod engine;
pub mod find;
pub mod layers;
pub mod mapper;
pub mod mcp;
pub mod native;
pub mod prepared;
pub mod progress;
pub mod project;
pub mod refusals;
pub mod results;
pub mod solvers;
pub mod sources;
pub mod stage;
pub mod table_compare;
pub mod tables;
pub mod turns;
pub mod validate;

/// Does the work of a thread and tells what came of it, or nothing after a panic. Whoever is woken then
/// finds one or the other at once.
pub fn tell<T>(end: std::sync::mpsc::Sender<T>, work: impl FnOnce() -> T, wake: impl FnOnce()) {
    if let Ok(v) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        let _ = end.send(v);
    }
    drop(end);
    wake();
}

#[cfg(test)]
#[path = "../tests/data/prepared.rs"]
mod made_up;

/// Read budget for one metadata table.
pub(crate) const META_BYTES: usize = 64 << 20;
/// Read budget for one array of values.
pub(crate) const VALUE_BYTES: usize = 512 << 20;

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{TryRecvError, channel};

    #[test]
    fn whoever_is_woken_finds_the_answer_or_that_there_is_none() {
        let (end, answer) = channel();
        super::tell(end, || 7, || assert_eq!(answer.try_recv(), Ok(7)));
        let (end, answer) = channel::<u8>();
        let gone = || assert_eq!(answer.try_recv(), Err(TryRecvError::Disconnected));
        super::tell(end, || panic!("on purpose"), gone);
    }
}
pub mod snapshots;

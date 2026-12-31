//! Only the fixed parts of the compute log are evidence. Locations can contain private names.
use super::*;
use crate::validate::{HIGHEST, TIME, read::there};
use ras_commander_fast_hdf::hdf::ReadOnlyHdfSession;

const LOG: &str = "Results/Summary/Compute Messages (text)";

fn distance(value: Option<f64>, unit: Option<&'static str>) -> Fact<Distance> {
    match value {
        Some(value) if value.is_finite() && value >= 0. => Known(Distance { value, unit }),
        _ => Unknown,
    }
}

// Version 5 can write two dummy maxima with no actual cross sections.
fn computed(s: &ReadOnlyHdfSession) -> Result<bool, String> {
    let Some(sections) = there(s.cross_sections(crate::META_BYTES))? else {
        return Ok(false);
    };
    if sections.sections.is_empty() {
        return Ok(false);
    }
    for table in [
        format!("{TIME}/Cross Sections/Water Surface"),
        format!("{HIGHEST}/Cross Sections/Maximum Water Surface"),
    ] {
        if let Some(t) = there(s.numeric_capability(&table))?
            && matches!(t.shape[..],[n,m] if n>0 && m==sections.sections.len() as u64)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Run {
    pub(in crate::validate) fn errors(
        &mut self,
        s: &ReadOnlyHdfSession,
        summary: &[TypedAttribute],
    ) {
        let unit = crate::results::length_unit(s).ok();
        let key = "Maximum WSEL Error";
        if text(summary, key).is_some() {
            self.cross_section_error = match computed(s) {
                Ok(true) => distance(number(summary, key), unit),
                Ok(false) => NotApplicable,
                Err(_) => Unreadable,
            };
        }
        self.log(s, unit);
        if crate::results::areas(s).is_ok_and(|areas| areas.is_empty()) {
            self.cell_error = NotApplicable;
        }
        let ponds =
            there(s.simple_compound("Geometry/Storage Areas/Attributes", crate::META_BYTES));
        if ponds.is_ok_and(|t| t.is_none_or(|t| t.shape == [0])) {
            self.storage_area_error = NotApplicable;
        }
    }

    fn log(&mut self, s: &ReadOnlyHdfSession, unit: Option<&'static str>) {
        if let Ok(log) = s.raw_fixed_strings(LOG, crate::META_BYTES) {
            if log.is_unavailable() {
                return;
            }
            if let Some(data) = log.value()
                && data.shape == [1]
            {
                // A name elsewhere in the log need not be UTF-8.
                let body = String::from_utf8_lossy(&data.raw_bytes);
                self.messages(body.trim_end_matches('\0'), unit);
                return;
            }
        }
        self.cell_error = Unreadable;
        self.storage_area_error = Unreadable;
        self.steps_not_converged = Unreadable;
        self.log_instability = Unreadable;
    }

    fn messages(&mut self, body: &str, unit: Option<&'static str>) {
        let lines = || body.lines().map(str::trim);
        let largest = |what: &str| {
            let mut found = lines().filter(|l| l.to_ascii_lowercase().contains(what));
            let prefix = format!("The maximum {what} was ");
            let value = |l: &str| l.strip_prefix(&prefix)?.trim().parse().ok();
            match (found.next(), found.next()) {
                (None, _) => NotListed,
                (Some(l), None) => distance(value(l), unit),
                _ => Unknown,
            }
        };
        self.cell_error = largest("cell wsel error");
        self.storage_area_error = largest("storage area wsel error");
        self.steps_not_converged = NotListed;
        if self.program == Known(FAST) {
            let mut counts = lines().filter(|l| l.contains("non-converged steps"));
            self.steps_not_converged = match (counts.next(), counts.next()) {
                (None, _) => NotListed,
                (Some(l), None) => Fact::read(Some(l), |l| {
                    let (steps, rest) = l
                        .strip_prefix("Computation steps: ")?
                        .split_once("; linear solves: ")?;
                    let (solves, n) = rest.split_once("; non-converged steps: ")?;
                    steps.parse::<u64>().ok()?;
                    solves.parse::<u64>().ok()?;
                    n.parse().ok()
                }),
                _ => Unknown,
            };
        } else if self.program == Known(HEC) {
            // Local start and end times cannot measure a run across a clock change.
            if !matches!(self.computation_seconds, Known(_))
                && let Some(n) = lines()
                    .find_map(|l| duration(l.strip_prefix("Unsteady Flow Computations")?.trim()))
            {
                self.computation_seconds = Known(n);
            }
            let unstable = lines().find_map(|l| {
                l.strip_prefix("Solution solver went unstable, iteration ")?
                    .split_once(" at ")
            });
            self.log_instability = match unstable {
                Some((_, s)) => time(s).map_or(Unknown, Known),
                None if lines().any(|l| l.to_ascii_lowercase().contains("unstable")) => Unknown,
                None => NotListed,
            };
            let mut table = lines();
            let Some(head) = table.find(|l| l.starts_with("Maximum iteration location")) else {
                return;
            };
            if !body.contains("Finished Unsteady Flow Simulation") {
                self.cell_error = Unknown;
                self.storage_area_error = Unknown;
                self.steps_not_converged = Unknown;
                return;
            }
            let heading = head.split_whitespace().collect::<Vec<_>>().join(" ");
            // Other messages may interrupt the rows without another heading.
            let mut rows = table
                .filter(|l| l.get(..18).and_then(time).is_some() && !l.contains(" timestep = "));
            let count = rows.try_fold(0, |n, l| {
                let mut fields = l.rsplit('\t');
                fields.next()?.trim().parse::<u32>().ok()?;
                // HEC-RAS 7 omits the cell label.
                let columns = fields.count();
                (columns == 5 || (columns == 4 && heading.contains(" Cell "))).then_some(n + 1)
            });
            self.steps_not_converged = match heading.as_str() {
                _ if lines().any(|l| l.starts_with("Optimization trial #")) => Unknown,
                "Maximum iteration location Cell WSEL ERROR ITERATIONS"
                | "Maximum iteration location RS WSEL ERROR ITERATIONS" => {
                    count.filter(|&n| n > 0).map_or(Unknown, Known)
                }
                _ => Unknown,
            };
        }
    }
}

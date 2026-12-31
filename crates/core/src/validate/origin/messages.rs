//! Only the fixed parts of the compute log are evidence. Locations can contain private names.
use super::*;
use crate::validate::read::there;
use ras_commander_fast_hdf::hdf::ReadOnlyHdfSession;

const LOG: &str = "Results/Summary/Compute Messages (text)";

fn distance(value: Option<f64>, unit: Option<&'static str>) -> Fact<Distance> {
    match (value, unit) {
        (Some(value), Some(unit)) if value.is_finite() && value >= 0. => {
            Known(Distance { value, unit })
        }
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
        format!("{}/Cross Sections/Water Surface", crate::validate::TIME),
        format!(
            "{}/Cross Sections/Maximum Water Surface",
            crate::validate::HIGHEST
        ),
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
    }

    fn messages(&mut self, body: &str, unit: Option<&'static str>) {
        self.cell_error = NotListed;
        self.storage_area_error = NotListed;
        self.steps_not_converged = NotListed;
        let mut table = false;
        for line in body.lines().map(str::trim).filter(|s| !s.is_empty()) {
            // HEC-RAS inserts a blank line every four rows, even within one table.
            if table && line.get(..18).and_then(time).is_some() {
                let mut fields = line.rsplit('\t');
                let row = fields
                    .next()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .is_some()
                    && fields.count() == 5;
                self.steps_not_converged = match (self.steps_not_converged, row) {
                    (NotListed, true) => Known(1),
                    (Known(n), true) => Known(n + 1),
                    _ => Unknown,
                };
                continue;
            }
            table = false;
            let lower = line.to_ascii_lowercase();
            for (kind, prefix, out) in [
                (
                    "cell wsel error",
                    "The maximum cell wsel error was ",
                    &mut self.cell_error,
                ),
                (
                    "storage area wsel error",
                    "The maximum storage area wsel error was ",
                    &mut self.storage_area_error,
                ),
            ] {
                if lower.contains(kind) {
                    let value = line
                        .strip_prefix(prefix)
                        .and_then(|v| v.trim().parse().ok());
                    *out = if *out == NotListed {
                        distance(value, unit)
                    } else {
                        Unknown
                    };
                }
            }
            if self.program == Known(FAST) && lower.contains("non-converged steps") {
                let value = line
                    .strip_prefix("Computation steps: ")
                    .and_then(|s| s.split_once("; linear solves: "))
                    .and_then(|(steps, rest)| {
                        steps.parse::<u64>().ok()?;
                        let (solves, kept) = rest.split_once("; non-converged steps: ")?;
                        solves.parse::<u64>().ok()?;
                        kept.parse().ok()
                    });
                self.steps_not_converged = if self.steps_not_converged == NotListed {
                    value.map_or(Unknown, Known)
                } else {
                    Unknown
                };
            }
            if self.program == Known(HEC) && line.starts_with("Maximum iteration location") {
                let head = line.split_whitespace().collect::<Vec<_>>().join(" ");
                table = matches!(
                    head.as_str(),
                    "Maximum iteration location Cell WSEL ERROR ITERATIONS"
                        | "Maximum iteration location RS WSEL ERROR ITERATIONS"
                );
                if !table {
                    self.steps_not_converged = Unknown;
                }
            }
        }
    }
}

//! Tab-separated clipboard data. Keep numbers numeric, including negative differences.
use super::*;

fn text(value: impl ToString) -> String {
    let mut value = value.to_string();
    if value
        .trim_start_matches(|c: char| c.is_whitespace() || c == '"')
        .starts_with(['=', '+', '-', '@'])
    {
        value.insert(0, '\'');
    }
    if value.contains(['\t', '\n', '\r', '"']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

fn cell<T: ToString>(value: Option<T>) -> String {
    value.map(text).unwrap_or_default()
}
fn num(value: Option<f64>) -> String {
    value.map(decimal).unwrap_or_default()
}

impl Page {
    pub(crate) fn copy(&self) -> String {
        let c = self.table.as_ref().unwrap();
        let mut out = String::new();
        let mut note = |label: &str, value: String| {
            out += &format!("{}\t{}\n", text(label), text(value));
        };
        note("Project", self.project.clone());
        note("Plan", format!("{}  {}", self.number, self.title));
        for (i, f) in c.files.iter().enumerate() {
            let label = side(i);
            note(&label, summary(c, i));
            note("File date (local)", date_text(millis(f.modified), false));
            let mut hash = String::new();
            use std::fmt::Write as _;
            for byte in f.sha256 {
                write!(&mut hash, "{byte:02x}").unwrap();
            }
            note("SHA-256", hash);
            if let Some(Some(w)) = c.windows.get(i) {
                note("Model time", format!("{} to {}", w.start, w.end));
            }
        }
        let u = c.unit;
        let s = c.settings;
        note("Difference", "Second minus first".into());
        note(
            if s == Limits::of(u) {
                "Usual tolerances"
            } else {
                "Tolerances changed"
            },
            format!(
                "Water surface {} {u} · Velocity {} {u}/s · Flow {}% (minimum {} {u}³/s) · Wet above {} {u} · Peak time {}",
                decimal(s.water_surface),
                decimal(s.velocity),
                size(s.flow_share * 100.),
                decimal(s.flow_least),
                decimal(s.wet_depth),
                s.highest_flow_time.map_or_else(
                    || "one mapping interval".into(),
                    |x| format!("{} s", decimal(x))
                )
            ),
        );
        if let Some(warning) = self.warning() {
            note("Status", warning.into());
        }
        if let Some(e) = &self.error {
            note("Notice", self.why(e));
        }
        for e in &c.excluded {
            note("Repeat left out", self.why(e));
        }
        if !c.not_in_model.is_empty() {
            note("Not in this model", c.not_in_model.join(", "));
        }
        if !c.not_built.is_empty() {
            note("Not compared yet", c.not_built.join(", "));
        }
        for (i, times) in c.times_left_out.iter().enumerate() {
            for t in times {
                note(&format!("Time in {} only", side(i)), t.to_string());
            }
        }
        let headings = [
            "Where",
            "Quantity",
            "Result",
            "Largest difference",
            "Unit",
            "Place",
            "Time first",
            "Time second",
            "First",
            "Second",
            "First unit",
            "Second unit",
            "First %",
            "Second %",
            "Inside",
            "Outside",
            "Tolerance",
            "Tolerance unit",
            "Flow %",
            "Tolerance here",
            "Wet depth",
            "Depth unit",
            "Values",
            "Places",
            "Equal",
            "Mean",
            "99%",
            "Reversed",
            "Wet in both",
            "Area both",
            "First only",
            "Area first only",
            "Second only",
            "Area second only",
            "Neither",
            "Area unit",
            "HEC-RAS runs apart",
            "Repeat unit",
            "Repeat place",
            "Low run time",
            "High run time",
            "Low run",
            "High run",
            "Left out",
            "Reason",
            "Places only in first",
            "Places only in second",
        ];
        out += &headings.join("\t");
        out.push('\n');
        for r in &c.rows {
            let mut cells = vec![String::new(); headings.len()];
            cells[0] = text(&r.kind);
            cells[1] = text(r.quantity);
            cells[2] = text(word(r));
            match &r.numbers {
                Some(Numbers::Differences(d)) => {
                    cells[4] = text(r.unit);
                    if let Some(l) = &d.largest {
                        cells[3] = decimal(l.difference);
                        cells[5] = text(place(r, &l.place));
                        cells[6..8].clone_from_slice(&l.times.map(cell));
                        cells[8..10].clone_from_slice(&l.values.map(decimal));
                        cells[10..12].fill(text(r.unit));
                        cells[19] = decimal(l.tolerance);
                    }
                    cells[14] = d.inside.to_string();
                    cells[15] = d.outside.to_string();
                    cells[22..28].clone_from_slice(&[
                        d.values.to_string(),
                        d.places.to_string(),
                        d.equal.to_string(),
                        num(d.mean),
                        num(d.size_99),
                        d.other_way.to_string(),
                    ]);
                }
                Some(Numbers::Volume(pair)) => {
                    for (i, v) in pair.iter().enumerate() {
                        cells[8 + i] = num(v.error);
                        cells[10 + i] = text(if v.unit.trim().is_empty() {
                            "unit not recorded"
                        } else {
                            &v.unit
                        });
                        cells[12 + i] = num(v.percent);
                    }
                }
                Some(Numbers::Flooded(f)) => {
                    cells[14] = f.within.to_string();
                    cells[15] = (f.in_one[0].number + f.in_one[1].number - f.within).to_string();
                    for (i, n) in [f.in_both, f.in_one[0], f.in_one[1]].iter().enumerate() {
                        cells[28 + i * 2] = n.number.to_string();
                        cells[29 + i * 2] = decimal(n.area);
                    }
                    cells[34] = f.in_neither.to_string();
                    cells[35] = text(r.unit);
                }
                None => (),
            }
            if let Some(t) = r.tolerance {
                cells[17] = text(if r.quantity == v::Quantity::FloodedCells {
                    u
                } else {
                    r.unit
                });
                cells[16] = match t {
                    v::Tolerance::Fixed(x) => decimal(x),
                    v::Tolerance::OfLargest { share, least } => {
                        cells[18] = size(share * 100.);
                        decimal(least)
                    }
                };
            }
            if let Some(n) = r.wet_depth {
                cells[20] = decimal(n);
                cells[21] = text(u);
            }
            if let Some(s) = &r.repeats {
                cells[36] = decimal(s.distance);
                cells[37] = text(&s.unit);
                cells[38] = cell(s.place.as_ref().map(|p| place(r, p)));
                cells[39..41].clone_from_slice(&s.times.map(cell));
                cells[41..43].clone_from_slice(&s.runs.map(|i| {
                    text(if i == 0 {
                        "First".into()
                    } else {
                        format!("Repeat {i}")
                    })
                }));
            }
            cells[43] = text(missing(r));
            cells[44] = text(reason(r));
            for (i, places) in r.left_out.places.iter().enumerate() {
                cells[45 + i] = text(
                    places
                        .iter()
                        .map(|p| place(r, p))
                        .collect::<Vec<_>>()
                        .join(" · "),
                );
            }
            out += &cells.join("\t");
            out.push('\n');
        }
        out
    }
}

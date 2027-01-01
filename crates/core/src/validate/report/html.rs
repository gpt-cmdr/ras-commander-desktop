//! The page of a report. It is complete in itself and may load nothing.
use super::super::words::*;
use super::super::{
    Comparison, Fact, Kind, Moment, Numbers, Quantity, RecordIssue, Row, Tolerance, Word,
};
use super::{About, Picture, no_map, shown};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};

/// The colours and sizes of the program's window are in `look.rs` there.
const STYLE: &str = include_str!("report.css");
/// As many as the page in the window lists.
const MOST: usize = 100;

/// Text for a page. What orders letters from right to left is written as a number, so that nobody has to
/// guess that it is there.
fn esc(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => safe += "&amp;",
            '<' => safe += "&lt;",
            '>' => safe += "&gt;",
            '"' => safe += "&quot;",
            '\'' => safe += "&#39;",
            '\n' | '\t' => safe.push(c),
            c if c.is_control() => safe.push('\u{fffd}'),
            c if turns(c) => safe += &format!("&#x{:x};", u32::from(c)),
            c => safe.push(c),
        }
    }
    safe
}

/// JSON that no text of a model can end, and that shows what orders its letters. It can't hold these
/// characters outside of a text.
fn inert(json: &str) -> String {
    let mut safe = String::with_capacity(json.len());
    for c in json.chars() {
        match "<>&".contains(c) || turns(c) {
            true => safe += &format!("\\u{:04x}", u32::from(c)),
            false => safe.push(c),
        }
    }
    safe
}

fn turns(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Text where no element can stand around it, for a title or for who listens to the page.
fn plain(text: &str) -> String {
    esc(&text.replace(turns, ""))
}

/// A name or a sentence with one in it. It can't change the order of what stands beside it.
fn name(text: &str) -> String {
    format!("<bdi>{}</bdi>", esc(text))
}

fn capital(text: &str) -> String {
    let mut all = text.chars();
    all.next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(all).collect())
}

fn picture(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", STANDARD.encode(bytes))
}

pub(super) fn page(
    c: &Comparison,
    about: &About,
    map: Result<&Picture, &str>,
    marks: [&[u8]; 2],
    json: &str,
) -> String {
    // A browser takes the two characters that Windows ends a line with for one.
    let style = STYLE.replace('\r', "");
    let hash = STANDARD.encode(Sha256::digest(style.as_bytes()));
    let mut h = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data:; \
         style-src 'sha256-{hash}'; base-uri 'none'; form-action 'none'\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta name=\"color-scheme\" content=\"light dark\">\n\
         <title>{} {} · Comparison of two results</title>\n<style>{style}</style>\n</head>\n<body>\n\
         <div class=\"page\">\n",
        plain(&about.project),
        plain(&about.plan),
    );
    h += &format!(
        "<header><div class=\"maker\"><img src=\"{}\" alt=\"\"><div><strong>RAS Commander Desktop</strong>\
         <span>by CLB Engineering</span></div></div>\
         <div class=\"firm\"><img src=\"{}\" alt=\"CLB Engineering Corporation\"></div></header>\n<main>\n",
        picture(marks[0]),
        picture(marks[1]),
    );
    h += "<h1>Comparison of two results</h1>\n<dl class=\"about\">";
    let plan = format!("{}  {}", about.plan, about.title);
    let file = about.file.file_name().unwrap_or_default().to_string_lossy();
    let mut facts = vec![
        ("Project", about.project.as_str()),
        ("Plan", plan.trim()),
        ("Project file", &file),
    ];
    let folder = about.file.parent().map(|f| f.display().to_string());
    if let (true, Some(folder)) = (about.folders, &folder) {
        facts.push(("Project folder", folder));
    }
    let saved = format!("{}, by version {}", about.saved, about.version);
    facts.push(("Saved", &saved));
    let briefs = [0, 1].map(|i| brief(c, i));
    let sides: [_; 2] = [0, 1].map(side);
    for i in [0, 1] {
        facts.push((&sides[i], &briefs[i]));
    }
    let weak = 2..facts.len() - 2;
    for (i, (what, text)) in facts.into_iter().enumerate() {
        let main = if weak.contains(&i) {
            ""
        } else {
            " class=\"main\""
        };
        h += &format!("<dt>{what}</dt><dd{main}>{}</dd>", name(text));
    }
    h += "</dl>\n";
    if !about.status.is_empty() {
        let all = esc(&about.status.join(" · "));
        h += &format!("<p class=\"old\" role=\"note\"><strong>▲ {all}</strong></p>\n");
    }
    h += &overview(c);

    h += "<h2>Map</h2>\n";
    h += &match map {
        Ok(map) => figure(c, map),
        Err(why) => format!("<p>{}</p>\n", name(&no_map(why))),
    };

    h += "<h2>The comparison in full</h2>\n";
    for rows in c.rows.chunk_by(|a, b| a.quantity == b.quantity) {
        h += &format!("<h3>{}</h3>\n", rows[0].quantity);
        h += &match rows[0].quantity {
            Quantity::FloodedCells => flooded(c, rows),
            Quantity::VolumeError => volumes(c, rows),
            _ => differences(c, rows),
        };
    }
    for (i, times) in c.times_left_out.iter().enumerate() {
        if !times.is_empty() {
            h += &format!("<p>{}</p>\n", only(i, "times", times));
        }
    }
    h += &limit_table(c);

    h += "<h2>The two results in full</h2>\n";
    h += &results(c, about, &[0, 1]);
    for note in &about.notes {
        h += &format!("<p>{}</p>\n", name(note));
    }
    if c.files.len() > 2 || !c.excluded.is_empty() {
        h += "<h2>HEC-RAS's own repeats</h2>\n";
        let repeats: Vec<_> = (2..c.files.len()).collect();
        for pair in repeats.chunks(2) {
            h += &results(c, about, pair);
        }
        for left in &c.excluded {
            h += &format!("<p>Repeat left out: {}</p>\n", name(&left.reason));
            h += &left.detail.as_deref().map(detail).unwrap_or_default();
        }
    }
    if !c.not_in_model.is_empty() || !c.not_built.is_empty() {
        h += "<h2>Not compared</h2>\n";
        for (what, all) in [
            ("Not in this model", c.not_in_model.join(", ")),
            ("Not built yet", c.not_built.join(", ")),
        ] {
            if !all.is_empty() {
                h += &format!("<p>{what}: {}</p>\n", esc(&all));
            }
        }
    }
    h += &terms(c);
    // A browser takes this for data and runs nothing of it.
    let json = inert(json);
    h + &format!(
        "</main>\n</div>\n<script type=\"application/json\" id=\"comparison\">\n{json}\n</script>\n</body>\n</html>\n"
    )
}

/// Where the details of a row stand.
fn spot(c: &Comparison, r: &Row) -> usize {
    1 + c.rows.iter().take_while(|x| !std::ptr::eq(*x, r)).count()
}

/// Every row in one line, with the numbers of the window.
fn overview(c: &Comparison) -> String {
    let changed = limits(c).into_iter().filter(Limit::changed);
    let changed: Vec<_> = changed
        .map(|l| format!("{} {}", l.name.to_lowercase(), l.text(l.used)))
        .collect();
    let mut h = String::from("<h2>Overview</h2>\n");
    if !changed.is_empty() {
        let changed = esc(&changed.join(", "));
        h += &format!("<p>Tolerances changed: {changed}</p>\n");
    }
    let repeats = c.rows.iter().any(|r| r.repeats.is_some());
    let mut heads = vec![
        ("What".to_owned(), false),
        ("Where".into(), false),
        ("Result".into(), false),
        ("Largest difference".into(), true),
        ("Outside".into(), true),
    ];
    if repeats {
        heads.push(("HEC-RAS runs apart".into(), true));
    }
    h += &table(if repeats { "over apart" } else { "over" }, &heads);
    h += "<tbody>";
    for r in &c.rows {
        let largest = match &r.numbers {
            Some(Numbers::Differences(d)) => d.largest.as_ref(),
            _ => None,
        };
        let mut texts = vec![
            Some(capital(&r.kind.to_string())),
            r.word.map(|w| w.to_string()),
            largest.map(|l| delta(l.difference, l.tolerance, r.unit)),
            outside(r),
        ];
        if repeats {
            texts.push(r.repeats.as_ref().map(|s| number(s.distance, &s.unit)));
        }
        h += &format!(
            "<tr><th scope=\"row\"><a href=\"#row-{}\" aria-label=\"{}\">{}</a></th>",
            spot(c, r),
            // Who goes from link to link doesn't hear the next cell.
            plain(&format!("{}, {}", r.quantity, r.kind)),
            r.quantity
        );
        for ((head, number), text) in heads[1..].iter().zip(texts) {
            let n = if *number { " class=\"n\"" } else { "" };
            let text = text.as_deref().map_or_else(|| "–".into(), name);
            h += &format!("<td{n} data-l=\"{}\">{text}</td>", esc(head));
        }
        h += "</tr>\n";
    }
    h + "</tbody></table>\n<p class=\"weak\">Every difference is the second result minus the first. This \
         report says where the two differ. It doesn't say which of them is right, or whether the model \
         fits the river.</p>\n"
}

/// What the results say of themselves, beside each other.
fn results(c: &Comparison, about: &About, which: &[usize]) -> String {
    let mut h = String::from(
        "<table class=\"sides\"><colgroup><col class=\"what\"><col><col></colgroup><thead><tr><th></th>",
    );
    for &i in which {
        h += &format!("<th scope=\"col\">{}</th>", side(i));
    }
    h += if which.len() == 1 {
        "<th></th></tr></thead><tbody>"
    } else {
        "</tr></thead><tbody>"
    };
    // A line of the table. `get` has the text of each column.
    let row = |h: &mut String, what: &str, get: &dyn Fn(usize) -> Option<String>| {
        let all: Vec<_> = (0..which.len()).map(get).collect();
        if all.iter().all(Option::is_none) {
            return;
        }
        *h += &format!("<tr><th scope=\"row\">{what}</th>");
        for (i, text) in all.into_iter().enumerate() {
            let text = text.unwrap_or_else(|| "–".into());
            *h += &format!("<td data-l=\"{}\">{text}</td>", side(which[i]));
        }
        if which.len() == 1 {
            *h += "<td></td>";
        }
        *h += "</tr>\n";
    };
    let mut line = |what: &str, get: &dyn Fn(usize) -> Option<String>| {
        row(&mut h, what, &|at| get(which[at]));
    };
    let file = |i: usize| &c.files[i];
    line("Summary", &|i| {
        Some(format!("<strong>{}</strong>", name(&summary(c, i))))
    });
    line("Mesh", &|i| mesh_of(file(i)).map(name));
    line("File", &|i| {
        let path = file(i).path.file_name().unwrap_or_default();
        Some(name(&path.to_string_lossy()))
    });
    if about.folders {
        line("Folder", &|i| {
            Some(name(&file(i).path.parent()?.display().to_string()))
        });
    }
    line("File date", &|i| {
        Some(esc(&crate::solvers::local_date(file(i).modified)))
    });
    line("File size (bytes)", &|i| Some(file(i).length.to_string()));
    line("Model time", &|i| {
        let w = c.windows.get(i).copied().flatten()?;
        Some(format!("{} to {}", w.start, w.end))
    });
    line("SHA-256 of the file", &|i| {
        Some(format!(
            "<span class=\"hash\">{}</span>",
            hex(&file(i).sha256)
        ))
    });
    line("Run record", &|i| {
        Some(match &file(i).origin.record {
            Ok(_) => "Belongs to this file.".into(),
            Err(RecordIssue::Absent) => {
                "As found: which files it was made from isn't recorded.".into()
            }
            Err(_) => "None that belongs to this file.".into(),
        })
    });
    let run = |i: usize, part: usize| match part {
        0 => Some(&file(i).origin.file),
        _ => file(i).origin.record.as_ref().ok(),
    };
    for (part, title) in ["Said by the file", "Said by the run record"]
        .into_iter()
        .enumerate()
    {
        let said: Vec<_> = which
            .iter()
            .map(|&i| run(i, part).map(origin).unwrap_or_default())
            .collect();
        let mut names: Vec<_> = said.iter().flatten().map(|s| s.name).collect();
        let mut seen = std::collections::HashSet::new();
        names.retain(|n| seen.insert(*n));
        if names.is_empty() {
            continue;
        }
        h +=
            &format!("<tr class=\"part\"><th scope=\"rowgroup\" colspan=\"3\">{title}</th></tr>\n");
        // What no file says takes one line for all.
        let mut missing = Vec::new();
        for what in names {
            let of = |said: &[Said]| {
                said.iter()
                    .find(|s| s.name == what)
                    .map(|s| s.value.clone())
            };
            if said.iter().all(|s| of(s) == Some(Fact::Missing)) {
                missing.push(what);
                continue;
            }
            row(&mut h, what, &|at| {
                let said = said[at].iter().find(|s| s.name == what)?;
                Some(name(&said.text()))
            });
        }
        if !missing.is_empty() {
            h += &format!(
                "<tr><th scope=\"row\">Not recorded</th><td colspan=\"2\">{}</td></tr>\n",
                missing.join(", ")
            );
        }
    }
    h + "</tbody></table>\n"
}

fn limit_table(c: &Comparison) -> String {
    let all = limits(c);
    let title = match all.iter().any(Limit::changed) {
        true => "Tolerances changed",
        false => "Usual tolerances",
    };
    let mut h = format!(
        "<h2>{title}</h2>\n<table class=\"limits\"><thead><tr><th scope=\"col\">What</th>\
         <th scope=\"col\" class=\"n\">Used here</th><th scope=\"col\" class=\"n\">Usual</th>\
         <th scope=\"col\">Changed</th></tr></thead><tbody>"
    );
    for l in &all {
        let changed = if l.changed() { "Changed" } else { "No" };
        h += &format!(
            "<tr><th scope=\"row\">{}</th><td class=\"n\" data-l=\"Used here\">{}</td>\
             <td class=\"n\" data-l=\"Usual\">{}</td><td data-l=\"Changed\">{changed}</td></tr>\n",
            l.name,
            esc(&l.text(l.used)),
            esc(&l.text(l.usual)),
        );
    }
    h += "</tbody></table>\n<p class=\"weak\">";
    h += "The tolerance of a flow is a share of the largest flow at the same place, and never less than the \
          minimum. ";
    h + "Water counts as wet above the wet depth.</p>\n"
}

/// The small lines below a row: numbers with their names.
#[derive(Default)]
struct More {
    /// Of the largest difference, and then of all of them.
    most: Vec<String>,
    facts: Vec<String>,
    lines: Vec<String>,
}

/// The parts of the text are apart, so that no line ends within a date.
fn fact(what: &str, text: &str) -> String {
    let parts: Vec<_> = text.split(" · ").map(name).collect();
    let text = parts.join(" · ");
    match what {
        "" => format!("<span>{text}</span>"),
        what => format!("<span><b>{what}</b> {text}</span>"),
    }
}

impl More {
    fn fact(&mut self, what: &str, text: &str) {
        self.facts.push(fact(what, text));
    }

    /// What every kind of row can have.
    fn rest(mut self, c: &Comparison, r: &Row, reason_shown: bool) -> Self {
        let note = left_out(r, c.unit);
        if !note.is_empty() {
            self.fact("", &note);
        }
        if let Some(s) = &r.repeats {
            let mut text = with_unit(&size(s.distance), &s.unit);
            if let Some(p) = &s.place {
                text += &format!(" at {}", place(r, p));
            }
            let times = when(s.times, ["Low run", "High run"]);
            if !times.is_empty() {
                text += &format!(" · {times}");
            }
            let [low, high] = s.runs.map(run);
            self.fact(
                "HEC-RAS runs apart",
                &format!("{text} · lowest {low}, highest {high}"),
            );
        }
        if r.reason.is_some() && !reason_shown {
            self.lines
                .push(format!("<p class=\"list\">{}</p>", name(&reason(r))));
        }
        for (i, places) in r.left_out.places.iter().enumerate() {
            if !places.is_empty() {
                let places: Vec<_> = places.iter().map(|p| place(r, p)).collect();
                self.lines
                    .push(format!("<p>{}</p>", only(i, "places", &places)));
            }
        }
        self.lines.extend(r.detail.as_deref().map(detail));
        self
    }

    fn html(self, columns: usize) -> String {
        if self.most.is_empty() && self.facts.is_empty() && self.lines.is_empty() {
            return String::new();
        }
        let facts = [self.most, self.facts].map(|f| match f.is_empty() {
            true => String::new(),
            false => format!("<div class=\"facts\">{}</div>", f.concat()),
        });
        format!(
            "<tr class=\"more\"><td colspan=\"{columns}\">{}{}</td></tr>",
            facts.concat(),
            self.lines.concat()
        )
    }
}

fn detail(text: &str) -> String {
    format!("<p class=\"weak\">Details: {}</p>", name(text))
}

/// What only one of the results has, as far as the window lists it.
fn only<T: ToString>(i: usize, what: &str, all: &[T]) -> String {
    let mut text: Vec<_> = all.iter().take(MOST).map(ToString::to_string).collect();
    if all.len() > MOST {
        text.push(format!("{} more {what}", all.len() - MOST));
    }
    format!(
        "{} only ({} {what}): {}",
        side(i),
        all.len(),
        name(&text.join(" · "))
    )
}

fn table(class: &str, heads: &[(String, bool)]) -> String {
    let mut h = format!("<table class=\"rows {class}\"><colgroup>");
    h += &"<col>".repeat(heads.len());
    h += "</colgroup><thead><tr>";
    for (head, number) in heads {
        let class = if *number { " class=\"n\"" } else { "" };
        h += &format!("<th scope=\"col\"{class}>{}</th>", esc(head));
    }
    h + "</tr></thead>\n"
}

/// Where a row begins.
fn first(c: &Comparison, r: &Row) -> String {
    format!(
        "<tbody class=\"whole\" id=\"row-{}\"><tr><th scope=\"row\">{}</th>",
        spot(c, r),
        name(&capital(&r.kind.to_string()))
    )
}

/// A row with its heading in each cell, for a narrow screen.
fn cells(
    c: &Comparison,
    r: &Row,
    heads: &[(String, bool)],
    texts: &[(&str, String)],
    more: More,
) -> String {
    let mut h = first(c, r);
    for ((head, number), (class, text)) in heads[1..].iter().zip(texts) {
        let n = if *number { "n " } else { "" };
        h += &format!(
            "<td class=\"{n}{class}\" data-l=\"{}\">{text}</td>",
            esc(head)
        );
    }
    h + "</tr>" + &more.html(heads.len()) + "</tbody>\n"
}

/// A row without numbers has its reason where they would be.
fn empty(c: &Comparison, r: &Row, columns: usize, has_word: bool) -> String {
    let word = match has_word {
        true => format!("<td class=\"word\" data-l=\"Result\">{}</td>", word(r)),
        false => String::new(),
    };
    let why = match r.reason {
        Some(_) => reason(r),
        None => Word::NotCompared.to_string() + ".",
    };
    format!(
        "{}{word}<td class=\"why\" colspan=\"{}\">{}</td></tr>{}</tbody>\n",
        first(c, r),
        columns - 1 - usize::from(has_word),
        name(&why),
        More::default().rest(c, r, true).html(columns),
    )
}

fn differences(c: &Comparison, rows: &[Row]) -> String {
    let u = rows[0].unit;
    let repeats = rows.iter().any(|r| r.repeats.is_some());
    let limit_unit = rows.iter().map(|r| limit_parts(r, c.unit).1);
    let limit_unit = limit_unit.max_by_key(|u| u.len()).unwrap_or_default();
    let mut heads = vec![
        ("Where".to_owned(), false),
        ("Result".into(), false),
        (format!("Largest difference ({u})"), true),
        ("Inside".into(), true),
        ("Outside".into(), true),
        (
            match limit_unit {
                "" => "Tolerance".into(),
                u => format!("Tolerance ({u})"),
            },
            true,
        ),
    ];
    if repeats {
        heads.push((format!("HEC-RAS runs apart ({u})"), true));
    }
    let mut h = table(if repeats { "seven" } else { "six" }, &heads);
    for r in rows {
        let Some(Numbers::Differences(d)) = &r.numbers else {
            h += &empty(c, r, heads.len(), true);
            continue;
        };
        let largest = d.largest.as_ref();
        let mut more = More::default();
        if let Some(l) = largest {
            // A time is counted from a start, which no other number of the row needs.
            let seconds = r.quantity == Quantity::HighestFlowTime;
            let value = |v: f64| match seconds {
                true => with_unit(&decimal(v), r.unit),
                false => decimal(v),
            };
            more.most.extend([
                fact("At", &location(r, l)),
                fact("First", &value(l.values[0])),
                fact("Second", &value(l.values[1])),
                fact("Exact difference", &decimal(l.difference)),
            ]);
            // Every other tolerance is the same everywhere, and stands in the row already.
            if let Some(Tolerance::OfLargest { .. }) = r.tolerance {
                more.most
                    .push(fact("Tolerance here", &decimal(l.tolerance)));
            }
            if let (true, Some(t)) = (seconds, l.times[0]) {
                let start = Moment(t.0 - (l.values[0] * 1000.).round() as i64);
                more.most.push(fact("Seconds since", &start.to_string()));
            }
        }
        more.fact("Values", &d.values.to_string());
        more.fact("Places", &d.places.to_string());
        more.fact("Equal", &d.equal.to_string());
        for (what, n) in [("Mean", d.mean), ("99%", d.size_99)] {
            if let Some(n) = n {
                more.fact(what, &size(n));
            }
        }
        if r.quantity == Quantity::HighestVelocity {
            more.fact("", "Compared by size");
        }
        if let Some(l) = largest
            && d.outside == 0
            && l.difference.abs() > l.tolerance
        {
            more.fact("", "Inside because of 32-bit file rounding.");
        }
        let texts = [
            ("word", word(r)),
            (
                "most",
                largest.map_or_else(|| "–".into(), |l| esc(&change(l.difference, l.tolerance))),
            ),
            ("", d.inside.to_string()),
            ("", d.outside.to_string()),
            ("", esc(&limit_parts(r, c.unit).0)),
            (
                "",
                r.repeats
                    .as_ref()
                    .map_or_else(|| "–".into(), |s| rounded(s.distance)),
            ),
        ];
        h += &cells(c, r, &heads, &texts, more.rest(c, r, false));
    }
    h + "</table>\n"
}

fn flooded(c: &Comparison, rows: &[Row]) -> String {
    let u = rows[0].unit;
    let heads = [
        ("Where".to_owned(), false),
        ("Result".into(), false),
        ("Both (cells)".into(), true),
        (format!("Both ({u})"), true),
        ("First only (cells)".into(), true),
        (format!("First only ({u})"), true),
        ("Second only (cells)".into(), true),
        (format!("Second only ({u})"), true),
    ];
    let mut h = table("eight", &heads);
    for r in rows {
        let Some(Numbers::Flooded(f)) = &r.numbers else {
            h += &empty(c, r, heads.len(), true);
            continue;
        };
        let mut more = More::default();
        let [first, second] = f.in_one;
        more.fact("Neither", &f.in_neither.to_string());
        more.fact("Inside", &f.within.to_string());
        more.fact("Outside", &f.outside().to_string());
        more.fact("Tolerance of the water surface", &limit(r, c.unit));
        let mut texts = vec![("word", word(r))];
        for n in [f.in_both, first, second] {
            texts.push(("", n.number.to_string()));
            texts.push(("", size(n.area)));
        }
        h += &cells(c, r, &heads, &texts, more.rest(c, r, false));
    }
    h + "</table>\n"
}

fn volumes(c: &Comparison, rows: &[Row]) -> String {
    let heads = ["Where", "First", "Second"].map(|t| (t.to_owned(), t != "Where"));
    let mut h = table("three", &heads);
    for r in rows {
        let Some(Numbers::Volume(pair)) = &r.numbers else {
            h += &empty(c, r, heads.len(), false);
            continue;
        };
        let texts = pair.each_ref().map(|v| ("", name(&volume(v))));
        h += &cells(c, r, &heads, &texts, More::default().rest(c, r, false));
    }
    h + "</table>\n"
}

fn figure(c: &Comparison, map: &Picture) -> String {
    let mut h = String::from("<figure><ul class=\"key\">");
    for (colors, what) in &map.key {
        h += "<li><svg viewBox=\"0 0 30 12\" aria-hidden=\"true\">";
        let width = 30. / colors.len().max(1) as f32;
        for (i, [r, g, b]) in colors.iter().enumerate() {
            let x = width * i as f32;
            h += &format!(
                "<rect x=\"{x}\" width=\"{width}\" height=\"12\" fill=\"#{r:02x}{g:02x}{b:02x}\"/>"
            );
        }
        h += &format!("</svg>{}</li>", esc(what));
    }
    let r = &c.rows[map.row];
    if r.quantity == Quantity::FloodedCells {
        let limit = esc(&limit(r, c.unit));
        h += &format!("<li>Tolerance of the water surface {limit}</li>");
    }
    if let Some(d) = r.wet_depth {
        h += &format!("<li>Wet above {} {}</li>", decimal(d), c.unit);
    }
    let text = name(&shown(c, map));
    h += &format!(
        "</ul><img src=\"{}\" alt=\"Map of the differences. The text below says what it shows.\"><figcaption>{text}",
        picture(&map.png)
    );
    for note in &map.notes {
        h += &format!(" {}", name(note));
    }
    if let Some(credit) = &map.credit {
        h += &format!(" <span class=\"weak\">Background: {}</span>", esc(credit));
    }
    h + "</figcaption></figure>\n"
}

/// What the words mean. Only those that are in this report.
fn terms(c: &Comparison) -> String {
    let differences = || {
        c.rows.iter().filter_map(|r| match &r.numbers {
            Some(Numbers::Differences(d)) => Some((r, d)),
            _ => None,
        })
    };
    let notes: Vec<_> = c.rows.iter().map(missing).collect();
    let noted = |what: &str| notes.iter().any(|n| n.contains(what));
    let any = |of: &[Quantity]| differences().any(|(r, _)| of.contains(&r.quantity));
    let has = |w| c.rows.iter().any(|r| r.word == Some(w));
    use Quantity::*;
    let highest = [
        HighestWaterSurface,
        HighestVelocity,
        HighestFlow,
        HighestFlowTime,
    ];
    let flooded = c
        .rows
        .iter()
        .any(|r| matches!(r.numbers, Some(Numbers::Flooded(_))));
    let volume = c
        .rows
        .iter()
        .any(|r| matches!(r.numbers, Some(Numbers::Volume(_))));
    let line_flow = differences().any(|(r, _)| {
        matches!(r.kind, Kind::ReferenceLines | Kind::BoundaryLines)
            && highest.contains(&r.quantity)
    });
    let all = [
        (
            has(Word::Identical),
            "Identical",
            "Every value is equal, and nothing was missing or left out.",
        ),
        (
            has(Word::WithinTolerance),
            "Within the tolerance",
            "No value is outside the tolerance, and none is missing in one result only. For flooded cells: the water surface of every cell that is wet in one result only is inside.",
        ),
        (
            has(Word::SameAsRepeats),
            "Same as HEC-RAS repeats itself",
            "Values are outside the tolerance, but each of them lies between the lowest and the highest of HEC-RAS's own runs at the same place and time. For flooded cells: every cell outside is wet in some of HEC-RAS's runs and dry in others.",
        ),
        (
            has(Word::Differs),
            "Differs",
            "At least one value is outside the tolerance, or a number is missing in one result only.",
        ),
        (
            has(Word::NotCompared),
            "Not compared",
            "There is no pair of values to compare. The reason stands beside it.",
        ),
        (
            any(&highest) || flooded,
            "Highest",
            "What each program keeps while it calculates, at every computation step.",
        ),
        (
            line_flow,
            "Highest flow of a line",
            "The value furthest from zero among the times that each file wrote, with its sign.",
        ),
        (
            any(&[WaterSurface, Velocity, Flow]),
            "Over time",
            "What each program writes at every mapping output time, compared at the times that both results have.",
        ),
        (
            differences().next().is_some(),
            "Equal",
            "The two numbers are the same to the last digit that the files keep.",
        ),
        (
            differences().next().is_some() || flooded,
            "Inside, outside",
            "A difference up to the tolerance is inside, a larger one is outside. Equal values are inside too.",
        ),
        (
            differences().any(|(_, d)| d.mean.is_some()),
            "Mean",
            "The mean of all differences, with its sign.",
        ),
        (
            differences().any(|(_, d)| d.size_99.is_some()),
            "99%",
            "99% of the differences are not larger than this, without their signs.",
        ),
        (
            any(&[HighestVelocity]),
            "Compared by size",
            "HEC-RAS keeps the largest velocity with its sign, and water that swings back and forth can have either. So only the sizes are compared.",
        ),
        (
            noted("reversed"),
            "Reversed",
            "The highest velocity points the other way in the second result.",
        ),
        (
            noted("missing"),
            "Missing",
            "A file has the place but no number for it.",
        ),
        (
            noted("dry in both"),
            "Dry in both",
            "Cells without water in both results. They are in no other number of the row.",
        ),
        (
            noted("too shallow"),
            "Too shallow",
            "Faces with no more water than the wet depth in both results. They are in no other number of the row.",
        ),
        (
            noted("wet in one"),
            "Wet in one",
            "Faces with enough water in one result only. They are in no other number of the row.",
        ),
        (
            noted("left out"),
            "Left out",
            "Times or places that only one of the results has.",
        ),
        (
            flooded,
            "Both, first only, second only",
            "Cells that are wet in both results or in one of them, by the highest water surface.",
        ),
        (
            flooded,
            "Neither",
            "Cells with a number in both results and wet in neither.",
        ),
        (
            c.rows.iter().any(|r| r.repeats.is_some()),
            "HEC-RAS runs apart",
            "How far HEC-RAS's own runs with the same inputs are from each other at most.",
        ),
        (
            volume,
            "Volume error",
            "What each program says about its own balance of water. The two stand side by side and are not counted against a tolerance.",
        ),
    ];
    let mut h = String::from("<h2>Words used here</h2>\n<dl class=\"terms\">");
    for (_, term, text) in all.iter().filter(|t| t.0) {
        h += &format!("<dt>{}</dt><dd>{}</dd>\n", esc(term), esc(text));
    }
    h + "</dl>\n"
}

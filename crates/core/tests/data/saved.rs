//! Reads a saved report again, so that its page and its numbers for programs can be held against each other
//! and against the window.
use serde_json::Value;

/// A row of the page with its texts, each below its heading or behind its name.
pub struct Line {
    pub quantity: String,
    pub kind: String,
    pub texts: Vec<(String, String)>,
}

impl Line {
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        let of = self.texts.iter().filter(move |(n, _)| n == name);
        of.map(|(_, text)| text.as_str())
    }

    /// The text below a heading, whose unit stands in brackets.
    pub fn get(&self, name: &str) -> &str {
        let found = self
            .texts
            .iter()
            .find(|(n, _)| n == name || n.strip_prefix(name).is_some_and(|u| u.starts_with(" (")));
        let found =
            found.unwrap_or_else(|| panic!("no {name} in {} of {}", self.quantity, self.kind));
        &found.1
    }

    fn unit(&self, name: &str) -> &str {
        let heads = self.texts.iter().map(|(n, _)| n.as_str());
        let mut units =
            heads.filter_map(|n| n.strip_prefix(name)?.strip_prefix(" (")?.strip_suffix(')'));
        units.next().unwrap_or_else(|| panic!("{name} has no unit"))
    }
}

fn between<'a>(text: &'a str, from: &str, to: &str) -> Option<(&'a str, &'a str)> {
    text.split_once(from)?.1.split_once(to)
}

/// The numbers for programs, as SKILL.md says to take them out.
pub fn data(html: &str) -> &str {
    assert_eq!(html.matches("<script").count(), 1);
    let block = between(html, "id=\"comparison\">", "</script>");
    block.unwrap().0
}

#[allow(dead_code)]
pub fn json(html: &str) -> Value {
    serde_json::from_str(data(html)).unwrap()
}

/// What a browser shows of it.
pub fn plain(html: &str) -> String {
    let mut text = String::new();
    for part in html.split('<') {
        text += part.split_once('>').map_or(part, |(_, t)| t);
    }
    for (a, b) in [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&amp;", "&"),
    ] {
        text = text.replace(a, b);
    }
    text
}

/// What a picture in the page is made of.
#[allow(dead_code)]
pub fn bytes(base64: &str) -> Vec<u8> {
    let letter = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => panic!("{c} is no letter of it"),
    };
    let letters: Vec<_> = base64.trim_end_matches('=').bytes().map(letter).collect();
    let four = |l: &[u8]| {
        let all = l.iter().fold(0u32, |all, x| all << 6 | u32::from(*x));
        let all = all << (6 * (4 - l.len())) << 8;
        all.to_be_bytes()[..l.len() - 1].to_vec()
    };
    letters.chunks(4).flat_map(four).collect()
}

pub fn lines(html: &str) -> Vec<Line> {
    let (_, table) = html.split_once("<h2>The comparison</h2>").unwrap();
    let (table, _) = table.split_once("<h2>").unwrap();
    let mut all = Vec::new();
    for part in table.split("<h3>").skip(1) {
        let (quantity, rows) = part.split_once("</h3>").unwrap();
        for row in rows.split("<tbody class=\"whole\">").skip(1) {
            let (kind, mut rest) = between(row, "<th scope=\"row\">", "</th>").unwrap();
            let mut texts = Vec::new();
            while let Some((cell, after)) = between(rest, "<td ", "</td>") {
                let (about, text) = cell.split_once('>').unwrap();
                match between(about, "data-l=\"", "\"") {
                    Some((head, _)) => texts.push((plain(head), plain(text))),
                    None if about.contains("why") => texts.push(("why".into(), plain(text))),
                    None => {
                        for fact in text.split("<span>").skip(1) {
                            let fact = fact.split_once("</span>").unwrap().0;
                            let (name, text) = between(fact, "<b>", "</b>").unwrap_or(("", fact));
                            texts.push((plain(name), plain(text).trim().into()));
                        }
                        texts.push(("below".into(), plain(text)));
                    }
                }
                rest = after;
            }
            all.push(Line {
                quantity: plain(quantity),
                kind: plain(kind),
                texts,
            });
        }
    }
    all
}

/// A number as it is shown must be the exact one, rounded to the digits that it is shown with.
fn same(shown: &str, exact: &Value, what: &str) {
    let exact = exact
        .as_f64()
        .unwrap_or_else(|| panic!("{what}: {exact} is no number"));
    let shown = shown.trim();
    for (sign, more) in [("> ", true), ("< ", false)] {
        if let Some(bound) = shown.strip_prefix(sign) {
            let bound: f64 = bound.parse().unwrap();
            assert!(
                exact != bound && (exact > bound) == more,
                "{what}: {shown}, not {exact}"
            );
            return;
        }
    }
    let number = shown.split(['%', ' ', ',']).next().unwrap();
    let value: f64 = number
        .parse()
        .unwrap_or_else(|_| panic!("{what}: {shown} is no number"));
    let (digits, power) = number.split_once('e').unwrap_or((number, "0"));
    let after = digits.split_once('.').map_or(0, |(_, d)| d.len()) as i32;
    let step = 10f64.powi(power.parse::<i32>().unwrap() - after);
    // The reader of the file can be wrong in the last of 17 digits.
    let near = (value - exact).abs() <= step * 0.500001 + exact.abs() * 1e-15;
    assert!(
        near && (value == 0. || (value < 0.) == (exact < 0.)),
        "{what}: {shown}, not {exact}"
    );
}

/// Holds every number of the page against those for programs, and returns how many there were.
pub fn agree(html: &str, json: &Value) -> usize {
    let lines = lines(html);
    let rows = json["rows"].as_array().unwrap();
    assert_eq!(lines.len(), rows.len(), "a row is missing");
    let mut count = 0;
    for (line, row) in lines.iter().zip(rows) {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        assert_eq!(line.quantity, text(&row["quantity"]));
        assert_eq!(
            line.kind.to_lowercase(),
            text(&row["place_kind"]).to_lowercase()
        );
        let mut check = |name: &str, number: &Value| {
            let value = if number.is_object() {
                &number["value"]
            } else {
                number
            };
            same(
                line.get(name),
                value,
                &format!("{name} of {} of {}", line.quantity, line.kind),
            );
            count += 1;
        };
        let notes: Vec<_> = line.all("").collect();
        let note = |number: &Value, what: &str| {
            let n = number.as_u64().unwrap();
            let there = notes
                .iter()
                .any(|t| t.split(" · ").any(|t| t == format!("{n} {what}")));
            assert_eq!(there, n > 0, "{n} {what} of {}", line.quantity);
        };
        if !row["word"].is_null() {
            assert_eq!(line.get("Result"), text(&row["word"]));
        }
        let (d, f, v) = (&row["differences"], &row["flooded"], &row["volume_error"]);
        if d.is_object() {
            for (name, key) in [
                ("Inside", "inside"),
                ("Outside", "outside"),
                ("Values", "values"),
                ("Places", "places"),
                ("Equal", "equal"),
            ] {
                check(name, &d[key]);
            }
            for (name, key) in [("Mean", "mean"), ("99%", "size_99_percent")] {
                match d[key]["value"].is_null() {
                    true => {
                        assert!(d[key]["reason"].is_string() && line.all(name).next().is_none())
                    }
                    false => check(name, &d[key]),
                }
            }
            if let Some(l) = d["largest"].as_object() {
                for (name, key) in [
                    ("Largest difference", "difference"),
                    ("Exact difference", "difference"),
                    ("First", "first"),
                    ("Second", "second"),
                    ("Tolerance here", "tolerance_here"),
                ] {
                    check(name, &l[key]);
                }
                assert_eq!(
                    line.unit("Largest difference"),
                    text(&l["difference"]["unit"])
                );
                let at = line.get("At");
                for time in l["times"].as_array().unwrap() {
                    assert!(at.contains(&text(time)), "{at}");
                }
                // A cross section begins with its reach here, and its river stands behind the time.
                let place = text(&l["place"]);
                assert!(place.split(", ").all(|p| at.contains(p)), "{at}: {place}");
            }
            for (key, what) in [
                ("reversed", "reversed"),
                ("missing_in_first", "missing in first"),
                ("missing_in_second", "missing in second"),
                ("missing_in_both", "missing in both"),
                ("dry_in_both", "dry in both"),
                ("too_shallow", "too shallow"),
                ("wet_in_one", "wet in one"),
            ] {
                note(&d[key], what);
            }
        } else if f.is_object() {
            for (name, key) in [
                ("Both", "in_both"),
                ("First only", "first_only"),
                ("Second only", "second_only"),
            ] {
                check(&format!("{name} (cells)"), &f[key]["cells"]);
                let unit = text(&f[key]["area"]["unit"]);
                check(&format!("{name} ({unit})"), &f[key]["area"]);
            }
            check("Tolerance of the water surface", &row["tolerance"]);
            for (name, key) in [
                ("Neither", "in_neither"),
                ("Inside", "inside"),
                ("Outside", "outside"),
            ] {
                check(name, &f[key]);
            }
        } else if let Some(pair) = v.as_array() {
            for (name, v) in ["First", "Second"].into_iter().zip(pair) {
                if v["error"]["value"].is_null() {
                    assert!(
                        line.get(name).starts_with("not recorded")
                            && v["error"]["reason"].is_string()
                    );
                } else {
                    check(name, &v["error"]);
                    assert!(
                        line.get(name).contains(&text(&v["error"]["unit"]))
                            || v["error"]["unit"] == "not recorded"
                    );
                }
                if let Some((_, percent)) = line.get(name).split_once('(') {
                    same(percent, &v["percent"]["value"], "percent");
                }
            }
        } else {
            assert_eq!(line.get("why"), text(&row["reason"]));
            assert!(!line.get("why").is_empty());
        }
        let apart = &row["hec_ras_runs_apart"];
        if apart.is_object()
            && line
                .texts
                .iter()
                .any(|(n, _)| n.starts_with("HEC-RAS runs apart ("))
        {
            check("HEC-RAS runs apart", &apart["distance"]);
        } else if apart.is_object() {
            same(
                line.all("HEC-RAS runs apart").next().unwrap(),
                &apart["distance"]["value"],
                "apart",
            );
        }
        if !d.is_object() {
            continue;
        }
        if let Some(share) = row["tolerance"]["share_of_largest_flow"].as_f64() {
            let percent = Value::from(share * 100.);
            check("Tolerance", &percent);
            let least = line.get("Tolerance").split_once("min ").unwrap().1;
            same(least, &row["tolerance"]["least"]["value"], "least");
        } else {
            check("Tolerance", &row["tolerance"]);
        }
    }
    count
}

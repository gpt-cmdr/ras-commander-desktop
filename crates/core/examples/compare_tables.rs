//! Compares the geometry tables of two files and prints the rows. Add `--json` for a program.
use ras_gui_core::table_compare::{Comparison, Row, compare};
use serde_json::{Value, json};
use std::{path::Path, sync::atomic::AtomicBool, time::Instant};

fn main() {
    let mut files: Vec<_> = std::env::args_os().skip(1).collect();
    let all = files.len();
    files.retain(|a| a != "--json");
    let [first, second] = files.as_slice() else {
        panic!("Give two geometry files");
    };
    let now = Instant::now();
    let go = AtomicBool::new(false);
    let found = compare(Path::new(first), Path::new(second), None, &go, &|_| {});
    let c = match found {
        Ok(found) => found.expect("nobody stops it"),
        Err(why) => {
            println!("{}", why.reason);
            std::process::exit(1);
        }
    };
    if files.len() < all {
        return println!("{}", to_json(&c));
    }
    for r in &c.rows {
        println!("{}, {} ({}): {}", r.kind, r.column, r.unit, r.word);
        println!("    {:?}, {} between rows", r.places, r.between_rows);
        if let Some(l) = &r.numbers.largest {
            let place = r.place().map_or_else(String::new, |p| p.to_string());
            println!("    largest {} of {:?} {place}", l.difference, l.values);
        }
        r.reason.iter().for_each(|why| println!("    {why}"));
    }
    eprintln!("{:.2} s", now.elapsed().as_secs_f64());
}

fn to_json(c: &Comparison) -> Value {
    let places = |all: &[_; 2]| json!(all.each_ref().map(|all: &Vec<_>| all.len()));
    let row = |r: &Row| {
        let (n, largest) = (&r.numbers, r.numbers.largest.as_ref());
        json!({
            "kind": r.kind.to_string(), "column": r.column, "unit": r.unit,
            "word": r.word.to_string(), "reason": r.reason,
            "identical": r.places.identical, "within": r.places.within,
            "differs": r.places.differs, "not_compared": r.places.not_compared,
            "values": n.values, "places": n.places, "equal": n.equal,
            "inside": n.inside, "outside": n.outside,
            "missing": n.missing, "missing_in_both": n.missing_in_both,
            "mean": n.mean, "size_99": n.size_99,
            "largest": largest.map(|l| l.difference), "pair": largest.map(|l| l.values),
            "tolerance": largest.map(|l| l.tolerance), "elevation": r.elevation,
            "at": largest.map(|l| l.place.to_string()),
            "between_rows": r.between_rows, "rows_outside": r.rows_outside,
            "other_row_count": r.other_row_count, "tables_missing": r.tables_missing,
            "first_missing": r.first_missing.each_ref().map(|m| {
                m.as_ref().map(|(place, why)| [place.to_string(), why.clone()])
            }),
            "left_out": places(&r.left_out),
        })
    };
    json!({
        "unit": c.unit, "rows": c.rows.iter().map(row).collect::<Vec<_>>(),
        "not_in_model": c.not_in_model,
        "not_compared_yet": c.files.each_ref().map(|f| &f.not_shown),
    })
}

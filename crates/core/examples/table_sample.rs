//! Compare the copied numbers with scripts/table_sample.py. No model data in the checkout.
use ras_gui_core::tables::{Number, Place::*, Refusal, open};
use std::{path::Path, time::Instant};

fn main() -> Result<(), Refusal> {
    let path = std::env::args_os().nth(1).expect("Give a model file");
    let f = open(Path::new(&path))?;
    if f.unassigned > 0 {
        eprintln!("{} tables belong to no cross section", f.unassigned);
    }
    if let Some(row) = std::env::args().nth(2) {
        let i = row.parse().expect("Give a cell number");
        for n in 1..=10 {
            let now = Instant::now();
            let t = f.read(Cell(&f.areas[0].name, i))?;
            eprintln!("{n} {:?} {} values", now.elapsed(), t.curve?.values.len());
        }
        return Ok(());
    }
    let write = |kind: &str, i, p| -> Result<(), Refusal> {
        let c = f.read(p)?.curve?;
        let text = c.copy();
        print!("{kind} {i} {} ", text.lines().count() - 1);
        for col in &c.columns {
            print!("{}", col.stored);
            if !col.unit.is_empty() {
                print!(" ({})", col.unit);
            }
            print!("\t");
        }
        for (v, stored) in text
            .lines()
            .skip(1)
            .flat_map(|r| r.split('\t'))
            .zip(&c.values)
        {
            macro_rules! bits {
                ($t:ty) => {
                    for b in v.parse::<$t>().unwrap().to_le_bytes() {
                        print!("{b:02x}");
                    }
                };
            }
            match stored {
                Number::Float(_) => bits!(f32),
                Number::Double(_) => bits!(f64),
                Number::Index(_) => bits!(i32),
                Number::Signed(_) => bits!(i64),
                Number::Unsigned(_) => bits!(u64),
            }
        }
        println!();
        Ok(())
    };
    for a in &f.areas {
        for i in 0..a
            .cells
            .unwrap_or(0)
            .min(a.real_cells.unwrap_or(100))
            .min(100)
        {
            write("cell", i, Cell(&a.name, i))?;
        }
        for i in 0..a.faces.unwrap_or(0).min(100) {
            write("face", i, Face(&a.name, i))?;
        }
    }
    if f.section_tables.is_ok() {
        for (i, x) in f.sections.iter().take(100).enumerate() {
            write("section", i, Section(&x.river, &x.reach, &x.station))?;
        }
    }
    for (i, a) in f.storage.iter().take(100).enumerate() {
        if a.has_curve {
            write("storage", i, Storage(&a.name))?;
        }
    }
    Ok(())
}

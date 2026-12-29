//! Prints what the GUI would show for a plan HDF: `inspect <plan.hdf> [other.hdf]`.

use ras_gui_core::project::{Input, Project};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = std::path::Path::new(args.first().ok_or("give a plan HDF or a project")?);
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("prj"))
    {
        for p in Project::open(path)?.plans {
            let error = p.error.unwrap_or_default();
            let done = p.native_results.is_some();
            println!("{} 2D {:?} results {done} {error}", p.number, p.two_d);
            match p.input {
                Input::Ready { path, .. } => println!("    reads {}", path.display()),
                Input::Missing { reason, .. } => println!("    not ready: {reason}"),
            }
            for x in p.problems {
                println!("    {}: {}", x.what, x.detail);
            }
        }
        return Ok(());
    }
    match ras_gui_core::results::summary(path) {
        Ok(s) => println!("{s:#?}"),
        Err(e) => println!("results: {e}"),
    }
    let layers = ras_gui_core::layers::read(path)?;
    println!("crs: {:?}\nnotes: {:?}", layers.crs, layers.notes);
    for l in &layers.layers {
        let sample: Vec<_> = l.columns.iter().map(|(name, _)| name).collect();
        println!("{} {:?} {} | {sample:?}", l.name, l.kind, l.shapes.len());
    }
    if let Some(other) = args.get(1) {
        println!(
            "{:#?}",
            ras_gui_core::results::compare(path, std::path::Path::new(other))?
        );
    }
    Ok(())
}

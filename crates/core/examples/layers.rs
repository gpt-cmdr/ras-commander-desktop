//! Prints the map layers of a project: `cargo run -p ras-gui-core --example layers -- <prj> <hdf>`.

fn main() {
    let mut args = std::env::args_os().skip(1).map(std::path::PathBuf::from);
    let (Some(prj), Some(hdf)) = (args.next(), args.next()) else {
        eprintln!("usage: layers <project.prj> <plan or geometry HDF>");
        std::process::exit(2);
    };
    match ras_gui_core::layers::read(&hdf) {
        Ok(l) => {
            for x in &l.layers {
                let head: String = x
                    .csv
                    .lines()
                    .nth(1)
                    .unwrap_or("")
                    .chars()
                    .take(70)
                    .collect();
                println!("{:<32} {:>7} {:?} {head}", x.name, x.features, x.kind);
            }
            println!("sources {:?}\nnotes {:?}", l.sources, l.notes);
        }
        Err(e) => println!("{e}"),
    }
    let m = ras_gui_core::mapper::read(&prj);
    println!("projection file: {}, notes {:?}", m.crs.is_some(), m.notes);
    for r in m.rasters {
        let style = match &r.style {
            ras_gui_core::mapper::Style::Terrain { colors } => format!("{} colours", colors.len()),
            ras_gui_core::mapper::Style::Classes(c) => {
                format!("{} classes, e.g. {:?}", c.len(), c.get(1))
            }
        };
        let pixels = match &r.pixels {
            Ok(ras_gui_core::mapper::Pixels::Combined { classes, .. }) => {
                format!("{} pairs", classes.len())
            }
            p => format!("{p:?}"),
        };
        println!("{} [{}] {style}\n    {pixels} {:?}", r.name, r.kind, r.note);
    }
}

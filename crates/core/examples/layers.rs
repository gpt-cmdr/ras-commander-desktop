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
                let head: Vec<_> = x.columns.iter().map(|(name, _)| name).collect();
                println!("{:<32} {:>7} {:?} {head:?}", x.name, x.shapes.len(), x.kind);
            }
            println!("sources {:?}\nnotes {:?}", l.sources, l.notes);
        }
        Err(e) => println!("{e}"),
    }
    let m = ras_gui_core::mapper::read(&prj);
    let crs = m.crs.map(|text| text.is_some());
    println!("projection file: {crs:?}, notes {:?}", m.notes);
    for group in &m.groups {
        println!("{} (shown: {})", group.name, group.on);
        for item in &group.items {
            println!("    {} (shown: {}) {:?}", item.name, item.on, item.what);
        }
    }
}

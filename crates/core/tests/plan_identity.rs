//! What the saved digest of a plan's inputs takes for a change.
use ras_gui_core::native::Texts;
use std::fs;
use std::path::PathBuf;

fn model(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("plan-identity-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let w = |n: &str, t: &str| fs::write(dir.join(n), t).unwrap();
    w(
        "M.prj",
        "Proj Title=M\nCurrent Plan=p01\nGeom File=g01\nGeom File=g02\nUnsteady File=u01\nPlan File=p01\nPlan File=p02\n",
    );
    w("M.p01", "Plan Title=One\nGeom File=g01\nFlow File=u01\n");
    w("M.p02", "Plan Title=Two\nGeom File=g02\nFlow File=u01\n");
    w("M.g01", "Geom Title=A\n");
    w("M.g02", "Geom Title=B\n");
    w("M.u01", "Flow Title=Storm\n");
    w(
        "M.rasmap",
        "<RASMapper><CurrentView><MaxX>1</MaxX></CurrentView></RASMapper>",
    );
    dir
}

fn differs(name: &str, change: impl Fn(&PathBuf)) -> bool {
    let dir = model(name);
    let look = || Texts::comparison(&dir.join("M.prj"), &dir.join("M.p01")).unwrap();
    let before = look();
    change(&dir);
    let after = look();
    let _ = fs::remove_dir_all(&dir);
    before != after
}

#[test]
fn what_the_plan_does_not_use_changes_nothing() {
    let edit = |f: &'static str, from: &'static str, to: &'static str| {
        move |dir: &PathBuf| {
            let f = dir.join(f);
            let text = fs::read_to_string(&f).unwrap();
            assert!(text.contains(from));
            fs::write(f, text.replace(from, to)).unwrap();
        }
    };
    let said = [
        (
            "another geometry edited",
            differs("g02", edit("M.g02", "B", "C")),
        ),
        (
            "another plan open in HEC-RAS",
            differs(
                "open",
                edit("M.prj", "Current Plan=p01", "Current Plan=p02"),
            ),
        ),
        (
            "a plan added to the project",
            differs(
                "added",
                edit("M.prj", "Plan File=p02\n", "Plan File=p02\nPlan File=p03\n"),
            ),
        ),
        (
            "another part of the map in view",
            differs("view", edit("M.rasmap", "<MaxX>1<", "<MaxX>2<")),
        ),
    ];
    assert!(said.iter().all(|s| !s.1), "{said:?}");
}

#[test]
fn a_layer_that_is_missing() {
    let dir = model("layer");
    fs::write(
        dir.join("M.rasmap"),
        r#"<RASMapper><Terrains><Layer Name="T" Type="TerrainLayer" Filename=".\Terrain\t.hdf" /></Terrains></RASMapper>"#,
    )
    .unwrap();
    let said = Texts::comparison(&dir.join("M.prj"), &dir.join("M.p01"));
    let _ = fs::remove_dir_all(&dir);
    assert!(said.is_ok());
}

#[allow(dead_code)]
#[path = "data/hdf.rs"]
mod hdf;

#[test]
fn missing_round2_each_layer_counts() {
    use hdf::{File, Values::Text, texts};
    for key in [
        "Terrain Filename",
        "Land Cover Filename",
        "Infiltration Filename",
        "Percent Impervious Filename",
        "Sediment Bed Material Filename",
    ] {
        let dir = model("layers");
        let mut g = File::default();
        g.say("Geometry", key, &[], Text(texts(&[".\\Layer.hdf"])));
        fs::write(dir.join("M.g01.hdf"), g.bytes()).unwrap();
        let mut layer = File::default();
        layer.say("Terrain/t", "File", &[], Text(texts(&["t.tif"])));
        fs::write(dir.join("Layer.hdf"), layer.bytes()).unwrap();
        fs::write(dir.join("t.tif"), "pixels").unwrap();
        let read = || {
            let mut m = Texts::comparison(&dir.join("M.prj"), &dir.join("M.p01")).unwrap();
            assert!(m.check(&false.into(), &|_| {}));
            m
        };
        let was = read();
        fs::write(dir.join("Layer.hdf"), "new infiltration").unwrap();
        assert_ne!(was, read(), "{key}");
        fs::remove_dir_all(&dir).unwrap();
    }
}

// Three squares in a row, along the y axis in feet and along x in metres.
// Faces 0..4 run across the row. Eight boundary edges meet one ghost each.
pub fn squares(metric: bool, second: bool) -> super::hdf::File {
    use super::hdf::{File, Values::*, texts};
    let mut f = File::default();
    let time = ["01JAN2024 00:00:00", "01JAN2024 01:00:00"];
    let plan = "Plan Data/Plan Information";
    for (where_, key, text) in [
        (
            "",
            "Units System",
            if metric { "SI Units" } else { "US Customary" },
        ),
        ("Results/Unsteady", "Program Version", "HEC-RAS 7.0.2"),
        (plan, "Simulation Start Time", time[0]),
        (plan, "Simulation End Time", time[1]),
    ] {
        f.say(where_, key, &[], Text(texts(&[text])));
    }
    let xy = |x: f64, y: f64| if metric { [x, y] } else { [100. - y, 20. + x] };
    let mut mesh = |key: &str, shape: &[usize], values| {
        f.put(&format!("Geometry/2D Flow Areas/A/{key}"), shape, values)
    };
    mesh(
        "FacePoints Coordinate",
        &[8, 2],
        F64((0..8)
            .flat_map(|i| xy(f64::from(i % 4) * 10., f64::from(i / 4) * 10.))
            .collect()),
    );
    mesh(
        "Cells Center Coordinate",
        &[3, 2],
        F64([5., 15., 25.].into_iter().flat_map(|x| xy(x, 5.)).collect()),
    );
    mesh(
        "Faces FacePoint Indexes",
        &[10, 2],
        I32(vec![
            0, 4, 1, 5, 2, 6, 3, 7, 0, 1, 1, 2, 2, 3, 4, 5, 5, 6, 6, 7,
        ]),
    );
    mesh("Faces Perimeter Info", &[10, 2], I32(vec![0; 20]));
    mesh("Faces Perimeter Values", &[1, 2], F64(vec![0.; 2]));
    mesh(
        "Faces Cell Indexes",
        &[10, 2],
        I32(vec![
            3, 0, 0, 1, 1, 2, 2, 4, 0, 5, 1, 6, 2, 7, 8, 0, 9, 1, 10, 2,
        ]),
    );
    mesh(
        "Cells Face and Orientation Info",
        &[11, 2],
        I32(vec![
            0, 4, 4, 4, 8, 4, 12, 1, 13, 1, 14, 1, 15, 1, 16, 1, 17, 1, 18, 1, 19, 1,
        ]),
    );
    mesh(
        "Cells Face and Orientation Values",
        &[20, 2],
        I32(vec![
            0, -1, 7, -1, 1, 1, 4, 1, 1, -1, 8, -1, 2, 1, 5, 1, 2, -1, 9, -1, 3, 1, 6, 1, 0, 1, 3,
            -1, 4, -1, 5, -1, 6, -1, 7, 1, 8, 1, 9, 1,
        ]),
    );
    mesh("Cells Minimum Elevation", &[11], F64(vec![10.; 11]));
    mesh("Cells Surface Area", &[11], F64(vec![100.; 11]));
    mesh("Faces Minimum Elevation", &[10], F64(vec![10.; 10]));
    let base = "Results/Unsteady/Output/Output Blocks/Base Output";
    let series = format!("{base}/Unsteady Time Series");
    f.put(
        &format!("{series}/Time Date Stamp"),
        &[2],
        Text(texts(&time)),
    );
    for (key, n, first, last) in [
        ("Water Surface", 11, [11., 12., 13.], [13., 10.5, 13.001]),
        ("Face Velocity", 10, [1., -3., 2.], [-3., 1.5, 2.001]),
    ] {
        let mut values = vec![0.; n];
        values[..3].copy_from_slice(if second { &last } else { &first });
        let mut early = values.clone();
        early[..3].copy_from_slice(&first);
        f.put(
            &format!("{series}/2D Flow Areas/A/{key}"),
            &[2, n],
            F64([early, values.clone()].concat()),
        );
        values.extend(vec![1. / 24.; n]);
        f.put(
            &format!("{base}/Summary Output/2D Flow Areas/A/Maximum {key}"),
            &[2, n],
            F64(values),
        );
    }
    f
}

// A bend in the bottom of cell 1 crosses its top edge.
pub fn crossing(second: bool) -> super::hdf::File {
    let mut f = squares(true, second);
    f.set("Geometry/2D Flow Areas/A/Faces Perimeter Info", [5, 1], 1.);
    for (j, v) in [15., 12.].into_iter().enumerate() {
        f.set("Geometry/2D Flow Areas/A/Faces Perimeter Values", [0, j], v);
    }
    f
}

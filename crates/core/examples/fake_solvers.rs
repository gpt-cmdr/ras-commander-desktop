//! Stand-in for the compare-solvers tests. No solver or device is needed.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "describe" {
        println!(
            r#"{{"schema":"fast-unsteady-describe/v1","version":"9.9.9",
        "solvers":[{{"name":"mkl"}},{{"name":"faer"}},{{"name":"amg"}},{{"name":"gpu-amg"}},
        {{"name":"gpu-amg-vram","opt_in_keys":["solver.gpu_swe"]}}]}}"#
        );
        return;
    }
    let input = std::fs::read_to_string(&args[1]).unwrap();
    compare(&args, input.strip_prefix("compare ").unwrap());
}

// Cases for the solver table. Write down every start, including ones that fail.
fn compare(args: &[String], case: &str) {
    use std::{fs, path::Path, process::exit, thread, time::Duration};
    let value = |key| &args[args.iter().position(|a| a == key).unwrap() + 1];
    let solver = value("--solver").as_str();
    let second = solver == "faer";
    let root = Path::new(&args[1]).parent().unwrap();
    if args[0] == "capabilities" {
        if second && case == "permission" && !args.iter().any(|a| a == "plan.breach") {
            println!(
                r#"{{"features":[{{"key":"plan.breach","support":"refused"}}],"opt_in":{{"keys":["plan.breach"],"verdict_with_keys":"supported"}}}}"#
            );
            exit(3);
        }
        if case == "stop-check" {
            fs::write(root.join("checking"), "").unwrap();
            thread::sleep(Duration::from_secs(2));
        }
        if second && case == "connection" {
            println!(r#"{{"refusals":[{{"key":"geometry.sa_2d_gate","support":"refused"}}]}}"#);
            exit(3);
        }
        if second && case == "blocked" {
            println!(
                r#"{{"refusals":[{{"key":"solver.route","support":"refused","detail":"no route"}}]}}"#
            );
            exit(3);
        }
        println!(r#"{{"features":[{{"key":"plan","support":"supported"}}]}}"#);
        return;
    }
    let out = value("--out");
    let log = root.join("starts");
    let starts = fs::read_to_string(&log).unwrap_or_default();
    let turn = starts.lines().filter(|s| *s == solver).count();
    fs::write(log, format!("{starts}{solver}\n")).unwrap();
    fs::write(out, "half").unwrap();
    if second {
        match case {
            "stop" => thread::sleep(Duration::from_secs(15)),
            "close" => {
                thread::sleep(Duration::from_secs(2));
                fs::write(root.join("ended"), "").unwrap();
                exit(1);
            }
            "path" => {
                eprintln!("Missing bundle file: {}", root.join("M.b01").display());
                exit(1);
            }
            _ if case == "fail" || (case == "partial" && turn == 1) => {
                eprintln!("no boundary at A");
                exit(1);
            }
            "refuse" => {
                println!(r#"{{"verdict":"refused","refusals":[{{"key":"plan.breach"}}]}}"#);
                exit(3);
            }
            _ => {}
        }
    }
    let first = !second || (case == "repeat" && turn > 0);
    fs::copy(root.join(if first { "a" } else { "b" }), out).unwrap();
    let used = if second && case == "other" {
        "amg"
    } else {
        solver
    };
    let time = if second && case == "missing" {
        None
    } else {
        Some([9, 2, 6][turn % 3] * if second { 2 } else { 1 })
    };
    let mut report = serde_json::json!({"engine_report":{"solver":used,"threads":1,"mkl_threads":(solver=="mkl").then_some(1)}});
    if case.starts_with('{') {
        report = serde_json::from_str(case).unwrap();
        report["threads"] = 2.into();
    } else if used == "gpu-amg" {
        report["engine_report"]["gpu_amg"] = serde_json::json!({"device_name":"Test device"});
    }
    report["verdict"] = "written".into();
    report["engine_report"]["run_s"] = time.into();
    println!("{report}");
}

//! A stand-in for `fast-unsteady` that the tests run. The last line of the input file picks what it does.
//! A copy named `old…` behaves like an engine from before `describe`. One named `noting…` writes down
//! each look it takes at a plan, in `looks.txt` beside it.

use std::io::Write as _;

#[path = "../tests/data/prepared.rs"]
mod prepared;

const DESCRIBE: &str = r#"{"schema":"fast-unsteady-describe/v1","version":"9.9.9",
"progress_schema":"fast-unsteady-progress/v1","gpu_plugin":{"loads":false,"detail":"no plugin"},
"rulesets":[{"name":"7.0"},{"name":"6.6"}],
"solvers":[
{"name":"mkl","in_build":false},
{"name":"faer","in_build":true,"default":true},
{"name":"amg","in_build":true,"experimental":true,"two_d_only":true},
{"name":"gpu-amg","in_build":true,"experimental":true,"two_d_only":true,"needs_gpu_plugin":true},
{"name":"gpu-amg-vram","in_build":true,"experimental":true,"two_d_only":true,
 "needs_gpu_plugin":true,"opt_in_keys":["solver.gpu_dw_vram","solver.gpu_swe"]}]}"#;

const OMITTED: &str =
    r#""omitted_outputs":{"entries":[{"output":"dss_file","reason":"no DSS file"}]}"#;

/// Stands in for Python with RAS Commander and HEC-RAS: writes what they write for a plan, except for
/// plan 05, which fails, and plan 06, which never ends.
fn hec_ras(args: &[String]) {
    let [project, _exe, task, plans @ ..] = args else {
        panic!("{args:?}")
    };
    let folder = std::path::Path::new(project).parent().unwrap();
    let write = |name: String, bytes: &[u8]| std::fs::write(folder.join(name), bytes).unwrap();
    for n in plans {
        println!(r#"RAS-GUI {{"started": "{n}"}}"#);
        match n.as_str() {
            "05" => {
                write(format!("M.p{n}.computeMsgs.txt"), b"No boundary at A\n");
                println!(r#"RAS-GUI {{"ended": "{n}", "error": "no files"}}"#);
                continue;
            }
            "06" => std::thread::sleep(std::time::Duration::from_secs(60)),
            _ => {}
        }
        let pre_solve = if task == "prepare" { ".tmp" } else { "" };
        write(format!("M.p{n}{pre_solve}.hdf"), &prepared::hdf(n, "ok"));
        write(format!("M.b{n}"), prepared::boundary(n).as_bytes());
        write("M.x02".into(), prepared::execution(n).as_bytes());
        println!(r#"RAS-GUI {{"ended": "{n}", "error": null}}"#);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    if args[0].ends_with("run.py") {
        return hec_ras(&args[1..]);
    }
    // The Rust pre-compute engine, stopped halfway.
    if args[0] == "build" {
        let out = std::path::Path::new(&args[3]);
        std::fs::create_dir_all(out).unwrap();
        let plan = std::path::Path::new(&args[1]).file_name().unwrap();
        let half = format!("{}.tmp.hdf", plan.to_string_lossy());
        std::fs::write(out.join(half), "half").unwrap();
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
    let exe = std::env::current_exe().unwrap();
    let name = exe.file_name().unwrap().to_string_lossy().into_owned();
    if args[0] == "describe" {
        if name.starts_with("old") {
            eprintln!("unknown command");
            std::process::exit(2);
        }
        println!("{DESCRIBE}");
        return;
    }
    let input = std::fs::read(&args[1]).unwrap_or_default();
    let input = String::from_utf8_lossy(&input);
    let mode = input.lines().last().unwrap_or_default().trim();
    let refused = mode == "refuse" || (mode == "breach" && !has("plan.breach"));
    if args[0] == "capabilities" {
        if name.starts_with("noting") {
            let input = std::path::Path::new(&args[1]).file_name().unwrap();
            let look = format!("{} {}\n", input.to_string_lossy(), args[3]);
            let mut file = std::fs::OpenOptions::new();
            let file = file.append(true).create(true);
            let mut file = file.open(exe.with_file_name("looks.txt")).unwrap();
            file.write_all(look.as_bytes()).unwrap();
        }
        let own_key = if mode == "route, first key" {
            "solver.gpu_dw_vram"
        } else {
            "solver.gpu_swe"
        };
        if has("gpu-amg-vram") && !has(own_key) {
            println!(
                r#"{{"refusals":[{{"key":"solver.vram","detail":"needs a key","support":"refused"}}]}}"#
            );
            std::process::exit(3);
        }
        if has("gpu-amg-vram") && mode.starts_with("route") {
            println!(
                r#"{{"features":[{{"key":"solver.route","detail":"use mkl","support":"refused"}}]}}"#
            );
            std::process::exit(3);
        }
        let support = if refused { "refused" } else { "supported" };
        let hint = if mode == "breach" && refused {
            r#""opt_in":{"keys":["plan.breach"],"verdict_with_keys":"supported"},"#
        } else {
            ""
        };
        println!(
            r#"{{{hint}{OMITTED},"features":[{{"key":"plan.breach","detail":"breach","support":"{support}"}}]}}"#
        );
        std::process::exit(if refused { 3 } else { 4 });
    }
    let out = &args[args.iter().position(|a| a == "--out").unwrap() + 1];
    eprintln!("engine says hello");
    if has("--progress") {
        eprintln!(
            r#"{{"schema":"fast-unsteady-progress/v1","sim_hours":3,"total_hours":4,"steps":1}}"#
        );
    }
    if refused {
        println!(r#"{{"verdict":"refused","refusals":[{{"key":"plan.breach","detail":"b"}}]}}"#);
        std::process::exit(3);
    }
    match mode {
        "ok" => {
            std::fs::write(out, "results").unwrap();
            println!(r#"{{"verdict":"written","engine_report":{{"solver":"faer"}}}}"#);
        }
        "omit" | "breach" => {
            std::fs::write(out, "results").unwrap();
            std::fs::write(format!("{out}.omitted_outputs.json"), "{}").unwrap();
            println!(
                r#"{{"verdict":"written",{OMITTED},"unqualified_features_used":["plan.breach"]}}"#
            );
            std::process::exit(4);
        }
        "crash" => {
            std::fs::write(out, "half").unwrap();
            std::process::exit(101);
        }
        "invalid" => {
            println!(
                r#"{{"verdict":"invalid","validation":[{{"item":"x-file","ok":false,"detail":"missing"}}]}}"#
            );
            std::process::exit(2);
        }
        _ => {
            std::fs::write(out, "half").unwrap();
            std::io::stderr().flush().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    }
}

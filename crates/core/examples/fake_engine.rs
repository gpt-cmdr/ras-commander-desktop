//! A stand-in for `fast-unsteady` that the tests run. The input file's text picks what it does.
//! A copy named `old…` behaves like an engine from before `describe`.

use std::io::Write as _;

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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    if args[0] == "describe" {
        let exe = std::env::current_exe().unwrap();
        if exe
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("old")
        {
            eprintln!("unknown command");
            std::process::exit(2);
        }
        println!("{DESCRIBE}");
        return;
    }
    let mode = std::fs::read_to_string(&args[1]).unwrap_or_default();
    let mode = mode.trim();
    let refused = mode == "refuse" || (mode == "breach" && !has("plan.breach"));
    if args[0] == "capabilities" {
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

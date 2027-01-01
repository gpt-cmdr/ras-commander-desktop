//! A stand-in for `fast-unsteady` that the tests run. The last line of the input file picks what it does.
//! For a plan that is not prepared, a line of its text file does: `Fake=never runs` or `Fake=not as 6.6`.
//! A copy named `old…` behaves like an engine from before `describe`. One named `noting…` writes down
//! each look it takes at a plan, in `looks.txt` beside it, also at one that is not prepared. One named
//! `gpu…` finds a graphics card, and has mkl as its default like the engine that is handed out.

use std::io::Write as _;

#[path = "../tests/data/prepared.rs"]
mod prepared;

#[allow(dead_code)]
#[path = "../tests/data/hdf.rs"]
mod hdf;

fn comparison(solver: bool, release: &str) -> Vec<u8> {
    use hdf::{File, Values::*, texts};
    let mut f = File::default();
    let mut say = |p, k, v: &str| f.say(p, k, &[], Text(texts(&[v])));
    say("", "Units System", "US Customary");
    let plan = "Plan Data/Plan Information";
    let times = ["01Jan2024 22:00:00", "01Jan2024 23:00:00"];
    say(plan, "Simulation Start Time", "01Jan2024 00:00:00");
    say(plan, "Simulation End Time", "02Jan2024 12:00:00");
    say("", "File Version", "HEC-RAS 6.6 September 2024");
    say("Geometry", "Complete Geometry", "True");
    say("Geometry/GeomPreprocess", "Made", "up");
    say("Event Conditions", "Completed Successfully", "True");
    let r = "Results/Unsteady";
    say(r, "Program Version", &format!("HEC-RAS {release}"));
    if !solver {
        say(r, "Program Name", "HEC-RAS");
        // Two computations can agree without being copies of the same file.
        say(r, "Test run", &std::process::id().to_string());
    }
    say(
        "Results/Unsteady/Summary",
        "Solution",
        "Unsteady Finished Successfully",
    );
    if solver {
        say(
            r,
            "Fast Unsteady Producer",
            "ras-commander-fast-unsteady 9.9.9",
        );
        say(r, "Fast Unsteady Solver", "faer");
    }
    f.put(
        "Geometry/Cross Sections/Attributes",
        &[1],
        Columns(vec![
            ("River", texts(&["River"])),
            ("Reach", texts(&["Top"])),
            ("RS", texts(&["100"])),
        ]),
    );
    let base = "Results/Unsteady/Output/Output Blocks/Base Output";
    let series = format!("{base}/Unsteady Time Series");
    f.put(
        &format!("{series}/Time Date Stamp"),
        &[2],
        Text(texts(&times)),
    );
    let level = if solver { 10.005 } else { 10. };
    f.put(
        &format!("{series}/Cross Sections/Water Surface"),
        &[2, 1],
        F64(vec![9., level]),
    );
    f.put(
        &format!("{base}/Summary Output/Cross Sections/Maximum Water Surface"),
        &[2, 1],
        F64(vec![level, 1. / 24.]),
    );
    f.bytes()
}

const DESCRIBE: &str = r#"{"schema":"fast-unsteady-describe/v1","version":"9.9.9",
"progress_schema":"fast-unsteady-progress/v1","gpu_plugin":{"loads":false,"detail":"no plugin"},
"rulesets":[{"name":"7.0"},{"name":"6.6"}],
"commands":[{"name":"early-check"},{"name":"solve"}],
"solvers":[
{"name":"mkl","in_build":false},
{"name":"faer","in_build":true,"default":true},
{"name":"amg","in_build":true,"experimental":true,"two_d_only":true},
{"name":"gpu-amg","in_build":true,"experimental":true,"two_d_only":true,"needs_gpu_plugin":true},
{"name":"gpu-amg-vram","in_build":true,"experimental":true,"two_d_only":true,
 "needs_gpu_plugin":true,"opt_in_keys":["solver.gpu_dw_vram","solver.gpu_swe"]}]}"#;

const OMITTED: &str =
    r#""omitted_outputs":{"entries":[{"output":"dss_file","reason":"no DSS file"}]}"#;
/// The same for a plan that asks for a restart file too.
const NO_RESTART: &str = r#""omitted_outputs":{"entries":[{"output":"dss_file","reason":"no DSS file"},
{"output":"restart_file_at_sim_end","reason":"no restart file"}]}"#;

/// Writes what HEC-RAS leaves for a plan, prepared or computed. `Then=breach` in the plan's text says
/// what the engine does with that. A `release` such as `7.0.2` stands in the files, and otherwise 6.6.
fn made(folder: &std::path::Path, n: &str, prepared: bool, release: &str) {
    let text = std::fs::read_to_string(folder.join(format!("M.p{n}"))).unwrap_or_default();
    let then = text.lines().find_map(|l| l.strip_prefix("Then="));
    let write = |name: String, bytes: &[u8]| {
        let mut bytes = bytes.to_vec();
        if release.starts_with(|c: char| c.is_ascii_digit())
            && let Some(at) = bytes.windows(10).position(|w| w == b"RAS 6.6 Se")
        {
            bytes[at..at + 10].copy_from_slice(format!("RAS {release:<6}").as_bytes());
        }
        std::fs::write(folder.join(name), bytes).unwrap();
    };
    let pre_solve = if prepared { ".tmp" } else { "" };
    write(
        format!("M.p{n}{pre_solve}.hdf"),
        &if !prepared && matches!(then, Some("compare" | "breach, compare")) {
            let mut bytes = comparison(false, release);
            if text.contains("Fake=whole") {
                bytes.extend(b"\ncompare");
            } else {
                let at = bytes
                    .windows(17)
                    .position(|w| w == b"Complete Geometry")
                    .unwrap();
                bytes[at] = b'X';
            }
            bytes
        } else {
            prepared::hdf(n, then.unwrap_or("ok"))
        },
    );
    write(format!("M.b{n}"), prepared::boundary(n).as_bytes());
    let geometry = if (then == Some("compare") || text.contains("Fake=whole"))
        && text.contains("Geom File=g01")
    {
        "01"
    } else {
        "02"
    };
    write(format!("M.x{geometry}"), prepared::execution(n).as_bytes());
}

/// Adds a line to the DSS file the plan names, and writes a restart file, as a plan can.
fn write_more(folder: &std::path::Path, n: &str) {
    let text = std::fs::read_to_string(folder.join(format!("M.p{n}"))).unwrap_or_default();
    let Some(dss) = text.lines().find_map(|l| l.strip_prefix("DSS File=")) else {
        return;
    };
    let dss = folder.join(dss.replace('\\', std::path::MAIN_SEPARATOR_STR));
    let file = std::fs::File::options().append(true).create(true).open(dss);
    writeln!(file.unwrap(), "plan {n}").unwrap();
    std::fs::write(folder.join(format!("M.p{n}.02JAN2000 0000.rst")), n).unwrap();
}

/// Until a test says so with a file `go` in this folder.
fn wait_for_go(folder: &std::path::Path) {
    for _ in 0..1200 {
        if folder.join("go").exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    std::process::exit(1);
}

/// Stands in for Python with RAS Commander: has the stand-in for HEC-RAS write what HEC-RAS writes for
/// a plan, except for plan 05, which fails, plan 06, which never ends, plan 08, which asks something
/// and ends without results, plan 09, with which it breaks down, and plan 10, before which it does.
/// Goes on with the next plan when the caller has taken away what this one wrote, and ends when a file
/// `nobody` beside the project says that nobody does.
fn script(args: &[String]) {
    let [run_py, _model, project, exe, task, plans @ ..] = args else {
        panic!("{args:?}")
    };
    let folder = std::path::Path::new(project).parent().unwrap();
    let mesh: serde_json::Value =
        serde_json::from_str(&std::env::var("RCD_MESH").unwrap_or_default()).unwrap_or_default();
    let ended = |n: &str, error: &str| {
        let kept = (!mesh[n].is_null()).then(|| mesh[n].is_string());
        let kept = serde_json::json!(kept);
        println!(
            r#"RAS-GUI {{"ended": "{n}", "mesh_kept": {kept}, "error": {error}, "messages": ["RAS: Warning in p{n}"]}}"#
        );
        let taken = std::path::Path::new(run_py).with_file_name(format!("{n}.taken"));
        for _ in 0..1200 {
            if taken.exists() || plans.last().unwrap() == n {
                return;
            }
            if folder.with_file_name("nobody").exists() {
                std::process::exit(0);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::process::exit(1);
    };
    // What it computes, how much of all is computed, and how long ago that was, in milliseconds.
    let stage = |name: &str, moment: &str, share: &str, ago: u128| {
        let at = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() - ago;
        println!(
            r#"RAS-GUI {{"stage": "{name}", "moment": "{moment}", "share": {share}, "at": {at}}}"#
        );
    };
    for n in plans {
        let text = std::fs::read_to_string(folder.join(format!("M.p{n}"))).unwrap_or_default();
        if let Some(expected) = text.lines().find_map(|l| l.strip_prefix("Expect=")) {
            assert_eq!(task, expected);
        }
        if let Some(log) = text.lines().find_map(|l| l.strip_prefix("Fake log=")) {
            let repeat = text.contains("Fake=fail repeat") && std::path::Path::new(log).exists();
            let mut log = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log)
                .unwrap();
            writeln!(log, "{task} {n}").unwrap();
            if repeat {
                ended(n, r#""no files""#);
                continue;
            }
        }
        if text.contains("Fake=refusal") {
            println!(
                r#"RAS-GUI {{"ended":"{n}","error":"The mesh can't be kept: no stored mesh was found. HEC-RAS was not started. Open the geometry in RAS Mapper and save it, or run without keeping the mesh.\nWhy?\nMissing geometry HDF"}}"#
            );
            continue;
        }
        if text.contains("Fake=different") || text.contains("Fake=face") {
            ended(
                n,
                if text.contains("Fake=face") {
                    r#""FacePoint(s) with more than 8 sides.""#
                } else {
                    r#""No flow""#
                },
            );
            continue;
        }
        if text.contains("Fake=mesh") {
            ended(n, r#""cell(s) with more than 8 sides.""#);
            continue;
        }
        if text.contains("Fake=fails") && task == "compute" {
            ended(n, r#""no files""#);
            continue;
        }
        let on = text.contains("Fake=computes on");
        if n != "10" {
            let since = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
            println!(r#"RAS-GUI {{"started": "{n}", "at": {since}}}"#);
            stage("pre-compute", "", "null", 0);
            stage("geometry", "", "null", 0);
            // As the window of HEC-RAS 6.6 showed them for plan 03 of Muncie.
            if on {
                stage("computing", "02JAN1900 01:27:00", "0.0604167", 8000);
                stage("computing", "02JAN1900 02:18:00", "0.0958333", 6000);
                stage("computing", "02JAN1900 03:20:50", "0.1309028", 0);
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
            stage("computing", "31DEC1999 24:00:00", "0.1309028", 0);
            if n == "12" {
                stage("writing", "", "null", 0);
            }
        }
        match n.as_str() {
            "05" => {
                write_more(folder, n);
                let messages = folder.join(format!("M.p{n}.computeMsgs.txt"));
                std::fs::write(messages, "No boundary at A\n").unwrap();
                ended(n, r#""no files""#);
                continue;
            }
            "08" => {
                println!(r#"RAS-GUI {{"asks": "RAS: Which one?"}}"#);
                if task == "geometry" {
                    geometry(folder);
                }
                ended(n, "null");
                continue;
            }
            "06" => {
                let last = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() - 120_000;
                println!(r#"RAS-GUI {{"quiet": "14:32", "quiet_at": {last}}}"#);
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
            // It computes on while it asks. Then somebody answers it.
            "11" => {
                println!(r#"RAS-GUI {{"asks": "RAS: Which one?"}}"#);
                stage("computing", "01JAN2000 00:14:30", "0.1409722", 0);
                println!(r#"RAS-GUI {{"moving": true}}"#);
            }
            "09" | "10" => {
                eprintln!("out of memory");
                std::process::exit(1);
            }
            _ => {}
        }
        let mut hec_ras = std::process::Command::new(std::env::current_exe().unwrap());
        hec_ras.args(["hec-ras", project, exe, task, n]);
        let hec_ras = hec_ras.stdin(std::process::Stdio::piped()).spawn();
        let mut hec_ras = hec_ras.unwrap();
        // Waiting would close it, and that is how it learns that this program has ended.
        let _open = hec_ras.stdin.take();
        assert!(hec_ras.wait().unwrap().success());
        ended(n, "null");
    }
}

/// Stands in for HEC-RAS. With plan 07, and plan 12 whose results it writes, it goes on until a test says so with a file `go` beside the
/// project. Windows ends the real one with the script. This one watches its input for that.
fn hec_ras(project: &str, exe: &str, task: &str, n: &str) {
    let folder = std::path::Path::new(project).parent().unwrap();
    let text = std::fs::read_to_string(folder.join(format!("M.p{n}"))).unwrap_or_default();
    let slow = task == "compute" && text.contains("Fake=slow");
    if n == "07" || n == "12" || slow {
        std::thread::spawn(|| {
            let _ = std::io::stdin().read_line(&mut String::new());
            std::process::exit(1);
        });
    }
    if n == "07" || n == "12" {
        let beside = folder.parent().unwrap();
        let mut half = std::fs::File::create(folder.join("half.hdf")).unwrap();
        writeln!(half, "half").unwrap();
        // A test reads it as soon as it is there.
        let part = beside.join("hec-ras.part");
        std::fs::write(&part, std::process::id().to_string()).unwrap();
        std::fs::rename(part, beside.join("hec-ras.pid")).unwrap();
        wait_for_go(beside);
    } else if n == "04" && folder.with_file_name("before 04").is_dir() {
        wait_for_go(&folder.with_file_name("before 04"));
    }
    if task == "geometry" {
        geometry(folder);
        let text = std::fs::read_to_string(folder.join(format!("M.p{n}"))).unwrap();
        if text.contains("Fake=several") {
            let g = text
                .lines()
                .find_map(|l| l.strip_prefix("Geom File=g"))
                .unwrap();
            for ext in ["g", "x"] {
                let suffix = if ext == "g" { ".hdf" } else { "" };
                let file = |id: &str| folder.join(format!("M.{ext}{id}{suffix}"));
                if g != "02" {
                    std::fs::rename(file("02"), file(g)).unwrap();
                }
            }
        }
        return;
    }
    if slow {
        // A Stop test can see exactly when the child has gone, even if its parent is gone first.
        let _child = text
            .lines()
            .find_map(|s| s.strip_prefix("Fake log="))
            .map(|log| {
                let file = std::fs::File::create(std::path::Path::new(log).with_extension("child"))
                    .unwrap();
                file.lock().unwrap();
                file
            });
        std::thread::sleep(std::time::Duration::from_secs(6));
    }
    made(folder, n, task == "prepare", exe);
    if task == "compute" && text.contains("Fake=big") {
        let f = std::fs::File::options()
            .write(true)
            .open(folder.join(format!("M.p{n}.hdf")))
            .unwrap();
        f.set_len(512 << 20).unwrap();
    }
    if task == "compute" {
        write_more(folder, n);
    }
}

fn geometry(folder: &std::path::Path) {
    let mode = std::fs::read_to_string(folder.join("mode")).unwrap_or_default();
    let x = match mode.as_str() {
        "omit x" => None,
        "cut" => Some("HEC-RAS 6.6\nSection"),
        "one line" => Some("HEC-RAS 6.6\n"),
        "wrong" => Some("HEC-RAS 7.0.2\nSection\n"),
        _ => Some("HEC-RAS 6.6\nSection\n"),
    };
    if let Some(bytes) = x {
        std::fs::write(folder.join("M.x02"), bytes).unwrap();
    }
    let file = folder.join("M.g02.hdf");
    match mode.as_str() {
        "old" => (),
        "empty" => {
            std::fs::write(file, include_bytes!("../tests/data/places-no-tables.hdf")).unwrap()
        }
        _ => std::fs::write(file, include_bytes!("../tests/data/tables.hdf")).unwrap(),
    }
    std::fs::write(folder.join("M.c02"), "new").unwrap();
}

/// Stands in for the Rust pre-compute program: makes a plan's files, except for plan 05, which it does
/// not take, plan 06, with which it never ends, and plan 07, with which it goes on until a test says so.
fn pre_compute(plan: &str, out: &str) {
    let (_, n) = plan.rsplit_once(".p").unwrap();
    if n == "05" {
        println!(r#"{{"verdict":"refused","features":[{{"key":"k","detail":"not qualified"}}]}}"#);
        std::process::exit(3);
    }
    let (plan, out) = (std::path::Path::new(plan), std::path::Path::new(out));
    if out.starts_with(plan.parent().unwrap()) {
        eprintln!("--out must be outside the project directory");
        std::process::exit(1);
    }
    std::fs::create_dir(out).unwrap();
    if n == "07" {
        wait_for_go(out.parent().unwrap().parent().unwrap());
    }
    let bundled = std::env::current_exe().unwrap().file_stem().unwrap() == "fast-precompute";
    made(out, n, true, if bundled { "7.0.2" } else { "" });
    if n == "06" {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // One named `hang` never answers, whatever it is asked. It leaves a file that says it has begun.
    if std::env::current_exe().unwrap().file_stem().unwrap() == "hang" {
        std::fs::write(
            std::env::current_exe().unwrap().with_extension("started"),
            "",
        )
        .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(120));
    }
    // One named `leaves` ends at once, but what it started still holds its pipes.
    if std::env::current_exe().unwrap().file_stem().unwrap() == "leaves" {
        if args[0] == "stay" {
            return std::thread::sleep(std::time::Duration::from_secs(8));
        }
        let exe = std::env::current_exe().unwrap();
        #[expect(clippy::zombie_processes, reason = "it is there to outlive this one")]
        let _stays = std::process::Command::new(exe).arg("stay").spawn().unwrap();
        return;
    }
    let has = |a: &str| args.iter().any(|x| x == a);
    if args[0] == "-c" {
        if std::env::current_exe().unwrap().file_stem().unwrap() == "python-old" {
            println!("Keeping the mesh needs RAS Commander 0.130.0 or newer, 0.96.2 is installed.");
        }
        println!("RAS_COMMANDER_FOUND");
        return;
    }
    if args[0].ends_with("run.py") && args[1] == "check-geometry" {
        if std::env::current_exe().unwrap().file_stem().unwrap() == "old-python" {
            println!(
                "Geometry preprocessor needs RAS Commander 0.97.0 or newer, 0.96.2 is installed."
            );
        } else {
            println!("RAS_COMMANDER_FOUND");
        }
        return;
    }
    if args[0] == "bridge.py" {
        return project_copy();
    }
    if args[0].ends_with("run.py") {
        return script(&args);
    }
    if args[0] == "hec-ras" {
        return hec_ras(&args[1], &args[2], &args[3], &args[4]);
    }
    if args[0] == "build" {
        return pre_compute(&args[1], &args[3]);
    }
    let exe = std::env::current_exe().unwrap();
    let name = exe.file_name().unwrap().to_string_lossy().into_owned();
    if args[0] == "describe" {
        if name.starts_with("old") {
            eprintln!("unknown command");
            std::process::exit(2);
        }
        let mut says = DESCRIBE.to_owned();
        if name.starts_with("gpu") {
            for (is, becomes) in [
                (r#""loads":false"#, r#""loads":true"#),
                (r#""in_build":true,"default":true"#, r#""in_build":true"#),
                (r#""in_build":false"#, r#""in_build":true,"default":true"#),
            ] {
                says = says.replace(is, becomes);
            }
        }
        println!("{says}");
        return;
    }
    let input = std::fs::read(&args[1]).unwrap_or_default();
    let input = String::from_utf8_lossy(&input);
    let mode = input.lines().last().unwrap_or_default().trim();
    let solver = args.iter().position(|a| a == "--solver");
    let solver = solver.map_or("", |i| args[i + 1].as_str());
    let on_gpu = solver.starts_with("gpu");
    let equal = mode == "breach, equal everywhere";
    let off = if on_gpu && !equal { "0.89" } else { "0.10" };
    let and_more = ", and so on".repeat(if mode == "breach at length" { 80 } else { 0 });
    // Needs a permission, and says then what a test has it say.
    let (told, mode) = match mode {
        "breach, compare" if has("plan.breach") => ("compare", "compare"),
        "breach, compare" => ("compare", "breach"),
        "breach, told" if has("plan.breach") => ("told", "told"),
        "breach, told" => ("told", "breach"),
        _ => (mode, mode),
    };
    // What only some of the solvers run.
    let mode = match (mode, on_gpu) {
        ("not on the gpu" | "not on the gpu, breach", true) => "refuse",
        ("breach on the gpu", true) | ("not on the gpu, breach", false) => "breach",
        ("not on the gpu" | "breach on the gpu", false) => "ok",
        ("breach at length" | "breach, equal everywhere", _) => "breach",
        ("only amg", _) if solver == "amg" => "ok",
        ("only amg", _) => "refuse",
        ("error on the gpu", true) => "error",
        ("error on the gpu", false) => "ok",
        ("error with faer", _) if solver == "faer" => "error",
        ("error with faer", _) => "refuse",
        _ => mode,
    };
    let note = |what: &str| {
        if name.starts_with("noting") {
            let input = std::path::Path::new(&args[1]).file_name().unwrap();
            let look = format!("{} {what}\n", input.to_string_lossy());
            let mut file = std::fs::OpenOptions::new();
            let file = file.append(true).create(true);
            let mut file = file.open(exe.with_file_name("looks.txt")).unwrap();
            file.write_all(look.as_bytes()).unwrap();
        }
    };
    if args[0] == "early-check" {
        note("early");
        let no_66 = input.contains("Fake=not as 6.6") && args.last().unwrap() == "6.6";
        let refused = input.contains("Fake=never runs") || no_66;
        let refusal = r#"{"key":"geometry.same_mesh_connection","detail":"Dam: radial gate","support":"refused"}"#;
        println!(
            r#"{{"schema":"fast-unsteady-early-check/v1","refusals":[{}],"geometry_edited_since":{refused}}}"#,
            if refused { refusal } else { "" }
        );
        std::process::exit(if refused { 3 } else { 0 });
    }
    let omitted = if mode == "restart" {
        NO_RESTART
    } else {
        OMITTED
    };
    // Two features that each need a permission of their own.
    let exception = match mode {
        "breach" => Some((
            "plan.breach",
            format!("a breach is up to {off} ft off{and_more}"),
        )),
        "wind" => Some(("plan.wind", "wind is up to 0.30 ft off".to_owned())),
        _ => None,
    };
    let exception = exception.filter(|(key, _)| !has(key));
    let refused = mode == "refuse" || exception.is_some();
    let failed = match mode {
        "no rules" => Some((
            "root: File Version has a rule set (HEC-RAS 7.0.x or 6.6)",
            "HEC-RAS 6.4.1",
        )),
        "invalid" => Some(("x-file", "missing")),
        _ => None,
    };
    if let Some((item, detail)) = failed {
        println!(
            r#"{{"verdict":"invalid","validation":[{{"item":"{item}","ok":false,"detail":"{detail}"}}]}}"#
        );
        std::process::exit(2);
    }
    if args[0] == "capabilities" {
        note(&args[3]);
        if mode == "slow check" {
            std::thread::sleep(std::time::Duration::from_millis(600));
        }
        if mode == "error" {
            eprintln!("out of memory");
            std::process::exit(1);
        }
        if mode == "lacks a table" {
            println!(
                r#"{{"features":[{{"key":"plan.2d_only","support":"refused"}}],
"opt_in":{{"verdict_with_keys":"refused","remaining_refusals":[
{{"key":"geometry.calibration_region_output","detail":"3 calibration region(s) (this route was not built)"}},
{{"key":"route.model_rejected","detail":"2d_diffusion_wave: missing dataset Geometry/Structures/US Cells"}},
{{"key":"geometry.structures","detail":"a bridge"}}]}}}}"#
            );
            std::process::exit(3);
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
        if matches!(
            mode,
            "one thread" | "four threads" | "no limit" | "unknown threads"
        ) {
            // Capability excerpts from 0.7.2, with no model data.
            let (route, threading, limit) = match mode {
                "unknown threads" => ("fd1d", "unknown", Some(3)),
                "one thread" => ("fd1d", "single", Some(1)),
                "four threads" => ("2d_diffusion_wave", "multi", Some(4)),
                _ => ("2d_diffusion_wave", "multi", None),
            };
            println!(
                "{}",
                serde_json::json!({"route":route, "threading":threading, "max_threads":limit,
                "features":[{"key":"units.us_customary","support":"supported"}]})
            );
            return;
        }
        let support = if refused { "refused" } else { "supported" };
        let route = match told {
            "told" => r#"{"key":"engine.2d_diffusion_wave","support":"supported"},"#,
            "told in 1D" => r#"{"key":"engine.fd1d","support":"supported"},"#,
            _ => "",
        };
        let hint = exception.map_or_else(String::new, |(key, off)| {
            format!(
                r#""opt_in":{{"keys":["{key}"],"verdict_with_keys":"supported",
"known_differences":{{"{key}":"{off}"}}}},"#
            )
        });
        println!(
            r#"{{{hint}{omitted},"features":[{route}{{"key":"plan.breach","detail":"breach","support":"{support}"}}]}}"#
        );
        std::process::exit(if refused { 3 } else { 4 });
    }
    let out = &args[args.iter().position(|a| a == "--out").unwrap() + 1];
    eprintln!("engine says hello");
    if has("--progress") && !mode.starts_with("told") {
        eprintln!(
            r#"{{"schema":"fast-unsteady-progress/v1","sim_hours":3,"total_hours":4,"steps":1}}"#
        );
    }
    // A run looks deeper than the check before it.
    if refused || mode == "refuse when run" {
        println!(r#"{{"verdict":"refused","refusals":[{{"key":"plan.breach","detail":"b"}}]}}"#);
        std::process::exit(3);
    }
    match mode {
        "compare" => {
            std::fs::write(out, comparison(true, "7.0.2")).unwrap();
            println!(r#"{{"verdict":"written","engine_report":{{"solver":"faer"}}}}"#);
        }
        "delegated" => {
            std::fs::write(out, "done").unwrap();
            println!(
                "{}",
                serde_json::json!({"verdict":"written","execution_backend":"cpu_delegated","threads":2,
                "warnings":["Bank: culvert group Drain: barrel 1 begins and ends in the same cell, so it carries no water",
                    "Check the first interval.", "Check the last interval."],
                "device":null,"device_note":"All systems below threshold.",
                "gpu_delegation":{"gpu_solves":0,"cpu_delegated_solves":7,"min_n":4096,"max_delegated_n":120},
                "engine_report":{"solver":"amg"}})
            );
        }
        "ok" | "no record" | "hold" | "snapshot" | "hold pair" | "one thread" => {
            if matches!(mode, "hold" | "snapshot" | "hold pair") {
                std::fs::write(out, "half").unwrap();
                for _ in 0..600 {
                    if let Ok(action) =
                        std::fs::read_to_string(std::path::Path::new(out).with_file_name("go"))
                    {
                        if action == "fail" {
                            eprintln!("no boundary at A\nstopped");
                            std::process::exit(101);
                        }
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            if mode == "hold pair" {
                std::fs::write(out, comparison(true, "7.0.2")).unwrap();
            } else if mode == "snapshot" {
                std::fs::write(out, include_bytes!("../tests/data/turned.hdf")).unwrap();
            } else {
                std::fs::write(out, "results").unwrap();
            }
            if mode == "no record" {
                // Something else has the name of the record.
                let p = std::path::Path::new(out).with_file_name("run.json");
                // The program can save the record between the two, for the run has only just begun.
                let mut tries = 0;
                while let Err(e) = std::fs::create_dir(&p)
                    && !p.is_dir()
                {
                    tries += 1;
                    assert!(tries < 100, "{} stays: {e}", p.display());
                    let _ = std::fs::remove_file(&p);
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
            println!(r#"{{"verdict":"written","engine_report":{{"solver":"faer"}}}}"#);
        }
        // Says what a test writes into `say` beside the results, as it comes, and ends with `end`.
        "told" | "told in 1D" => {
            std::fs::write(out, "half").unwrap();
            let say = std::path::Path::new(out).with_file_name("say");
            let mut told = 0;
            for _ in 0..3000 {
                let text = std::fs::read_to_string(&say).unwrap_or_default();
                // The last line can be there in part only.
                let whole = text.split_inclusive('\n').filter(|l| l.ends_with('\n'));
                for line in whole.skip(told) {
                    told += 1;
                    if line == "end\n" {
                        std::fs::write(out, "results").unwrap();
                        println!(
                            r#"{{"verdict":"written","engine_report":{{"solver":"faer"}},"timings":{{"read_s":0.11,"setup_s":0.02,"solve_s":0.3,"write_s":0.1,"total_s":0.53}}}}"#
                        );
                        return;
                    }
                    eprint!("{line}");
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        // Three steps do not converge.
        "steps" | "steps left" => {
            std::fs::write(out, "results").unwrap();
            let (follow, redone) = match has("--follow-ras-exactly") {
                true => (true, 0),
                false => (false, if mode == "steps" { 3 } else { 2 }),
            };
            println!(
                r#"{{"verdict":"written","engine_report":{{"solver":"faer","converged_steps":{{"follow_ras_exactly":{follow},"steps_redone":{redone},"pieces":{},"steps_not_converged":{}}}}}}}"#,
                2 * redone,
                3 - redone
            );
        }
        "omit" | "breach" | "wind" | "restart" => {
            std::fs::write(out, "results").unwrap();
            std::fs::write(format!("{out}.omitted_outputs.json"), "{}").unwrap();
            println!(
                r#"{{"verdict":"written",{omitted},"unqualified_features_used":["plan.breach"]}}"#
            );
            std::process::exit(4);
        }
        "crash" => {
            std::fs::write(out, "half").unwrap();
            std::process::exit(101);
        }
        // Says a lot, some of it without a line end, and at last why it stops.
        "talk" => {
            let mut err = std::io::BufWriter::new(std::io::stderr());
            for i in 0..5000 {
                writeln!(err, "step {i}").unwrap();
            }
            writeln!(err, "{}", ".".repeat(100_000)).unwrap();
            writeln!(err, "\nno boundary at A\nstopped").unwrap();
            err.flush().unwrap();
            std::process::exit(101);
        }
        _ => {
            std::fs::write(out, "half").unwrap();
            std::io::stderr().flush().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    }
}

fn project_copy() {
    use serde_json::{Value, json};
    let request: Value = serde_json::from_slice(&std::fs::read("request.json").unwrap()).unwrap();
    let project = std::path::Path::new(request["project"].as_str().unwrap());
    let mode = std::fs::read_to_string(project.with_extension("case")).unwrap_or_default();
    let send = |v: Value| {
        println!("{v}");
        std::io::stdout().flush().unwrap();
    };
    if mode == "old" {
        send(
            json!({"error":"Making a copy needs a newer RAS Commander than the one found (1.2.3)."}),
        );
        return;
    }
    let all = request["plans"].is_null();
    if !all {
        assert_eq!(request["plans"], json!(["p02"]));
    }
    let full = request["full"] == true;
    let mut blocked = serde_json::Map::new();
    if mode == "blocked" {
        for n in 1..=40 {
            blocked.insert(
                format!("{n:02}"),
                json!([format!(
                    "Plan {n:02} — Flow file u{n:02}, line 17 reads Rain.dss, which isn't there."
                )]),
            );
        }
    }
    let answer = if blocked.is_empty() {
        "Every plan can be run"
    } else {
        "Can't be run as it is"
    };
    let mut info = json!({"fingerprint":"seen","answer":answer,"blocked":blocked,"files":if mode == "blocked" {92} else if all {if full {27} else {21}} else {8},
        "outside":2,"sizes":{"none":12000000,"full":34000000},"missing":["Rain.dss"],"warnings":["Prepare all plans again."]});
    let Some(folder) = request["destination"].as_str() else {
        if mode == "late" && all && !full {
            std::thread::sleep(std::time::Duration::from_millis(650));
        }
        send(json!({"inventory":info}));
        return;
    };
    assert_eq!(request["reviewed"], "seen");
    assert_eq!(request["make_anyway"], !blocked.is_empty());
    if mode == "changed" {
        info["fingerprint"] = json!("new");
        info["answer"] = json!("Can't be run as it is");
        info["blocked"] = json!({"02":["Plan 02 — Rain.dss is missing."]});
        send(json!({"changed":info}));
        return;
    }
    if mode == "stop" || mode == "left" {
        if mode == "left" {
            send(json!({"staging":project.parent().unwrap()}));
        }
        send(json!({"doing":"Copying terrain…"}));
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "stop");
        if mode == "stop" {
            std::fs::write(folder, "yes").unwrap();
        }
        send(json!({"error":"Copy stopped. You can start again."}));
    } else if std::path::Path::new(folder).exists() {
        send(json!({"error":"That folder already exists. Choose a new name."}));
    } else {
        send(
            json!({"done":{"project":std::path::Path::new(folder).join("M.prj"),"inventory":info,"changed":["M.prj"]}}),
        );
    }
}

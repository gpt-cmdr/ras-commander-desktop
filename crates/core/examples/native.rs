//! Prepares or computes plans as the window does: `native <project.prj> prepare|compute <release> <p01>...`.
//! First it looks after a job that was left behind, and without plans it does only that.

use ras_gui_core::native::{Order, Said, Task, Texts, Tools, Work, look, recover};
use ras_gui_core::project::Project;
use std::path::Path;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, more @ ..] = args.as_slice() else {
        return Err("give a project, prepare or compute, a release and plans".into());
    };
    let notes = std::env::temp_dir().join("ras-commander-desktop-example");
    let left = recover(Path::new(path), &notes, true);
    let project = Project::open(Path::new(path))?;
    let result = match (left, more) {
        (Some(job), _) => {
            println!("A job goes on that was left behind");
            follow(Work::resume(job, || ()))
        }
        (None, [task, release, plans @ ..]) => {
            let tools = Tools::find();
            let chosen = project.plans.iter().filter(|p| plans.contains(&p.number));
            let order = Order {
                project: project.path.clone(),
                runs_dir: project.runs_dir(),
                notes: notes.clone(),
                plans: chosen.map(|p| p.path.clone()).collect(),
                task: if task == "prepare" {
                    Task::Prepare
                } else {
                    Task::Compute
                },
                hec_ras: tools.hec_ras(release),
                precompute: tools.precompute,
                named: None,
                texts: Texts::default(),
            };
            follow(Work::start(order, || ()))
        }
        _ => Ok(()),
    };
    let mut runs = Project::open(Path::new(path))?.hec_ras_runs;
    look(&mut runs, &notes);
    for run in runs {
        let (name, status) = (run.name(), run.status());
        println!(
            "{name} {:?} {status:?} {}",
            run.task,
            run.why().unwrap_or_default()
        );
    }
    result
}

fn follow(mut work: Work) -> Result<(), String> {
    loop {
        let result = work.finished();
        for said in work.news() {
            let at = work.started.elapsed().as_secs_f64();
            match said {
                Said::Doing(_) | Said::At(..) => {
                    println!("{at:6.1} {}", said.doing().unwrap());
                }
                Said::Stuck(what, help) => println!("{at:6.1} {what}. {help}"),
                Said::Ended(plan, None) => println!("{at:6.1} {plan} ended"),
                Said::Ended(plan, Some(e)) => println!("{at:6.1} {plan}: {e}"),
            }
        }
        if let Some(result) = result {
            return result;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

//! Prepares or computes plans as the window does: `native <project.prj> prepare|compute <release> <p01>...`.

use ras_gui_core::native::{Order, Said, Task, Tools, Work};
use ras_gui_core::project::Project;
use std::path::Path;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [project, task, release, plans @ ..] = args.as_slice() else {
        return Err("give a project, prepare or compute, a release and plans".into());
    };
    let project = Project::open(Path::new(project))?;
    let tools = Tools::find();
    let chosen = project.plans.iter().filter(|p| plans.contains(&p.number));
    let order = Order {
        project: project.path.clone(),
        runs_dir: project.runs_dir(),
        plans: chosen.map(|p| p.path.clone()).collect(),
        task: if task == "prepare" {
            Task::Prepare
        } else {
            Task::Compute
        },
        hec_ras: tools.hec_ras(release),
        precompute: tools.precompute,
        named: None,
        texts: ras_gui_core::native::Texts::default(),
    };
    let mut work = Work::start(order, || ());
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

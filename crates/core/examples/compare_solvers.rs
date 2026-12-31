//! Compare the three CPU solvers. Arguments: engine, project, plan number, private notes folder,
//! then any feature permissions explicitly granted for this trial.
use ras_gui_core::engine::{Choice, Engine, OptIn, Request, Solver};
use ras_gui_core::project::{Input, Project};
use ras_gui_core::solvers::{Options, run};
use std::path::Path;
use std::sync::atomic::AtomicBool;

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [engine, project, number, notes, keys @ ..] = args.as_slice() else {
        return Err("Expected engine, project, plan number and notes folder.".into());
    };
    let project = Project::open(Path::new(project))?;
    let plan = project
        .plans
        .iter()
        .find(|p| &p.number == number)
        .ok_or("Plan not found.")?;
    let (path, companions) = match &plan.input {
        Input::Ready {
            path, companions, ..
        } => (path, companions),
        Input::Missing { reason, .. } => return Err(reason.clone()),
    };
    let req = Request {
        engine: Engine::new(engine.into()),
        input: path.clone(),
        companions: companions.clone(),
        runs_dir: project.runs_dir(),
        notes: notes.into(),
        plan: number.clone(),
        choice: Choice {
            opt_in: OptIn {
                keys: keys.to_vec(),
                ruleset: false,
            },
            ..Default::default()
        },
        threads: 4,
        progress: false,
    };
    let opts = Options {
        solvers: vec![Solver::Mkl, Solver::Faer, Solver::Amg],
        ..Default::default()
    };
    let c = run(&req, &opts, &AtomicBool::new(false), |c| {
        if let Some(a) = c.attempts.last() {
            eprintln!("{} {:?}", a.solver, a.status);
        }
    })?;
    print!("{}", c.text());
    Ok(())
}

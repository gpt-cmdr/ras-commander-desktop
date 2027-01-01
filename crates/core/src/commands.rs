//! What an attached agent can do in the window. Its tool list is made from this table, and its calls
//! end in the same functions as the window's buttons, so it can do nothing a user could not.

use serde::Deserialize;
use serde_json::{Value, json};

/// What one command does and takes.
pub struct Spec {
    pub name: &'static str,
    pub summary: &'static str,
    /// Whether it leaves the window and the disk as they were.
    pub read_only: bool,
    /// JSON Schema of the arguments.
    pub properties: fn() -> Value,
}

pub const COMMANDS: [Spec; 6] = [
    Spec {
        name: "project_state",
        summary: "The open project: its plans and their input files, the selected plan, the engine, \
                  snapshot count and newest number, earlier runs of the engine and HEC-RAS, and which \
                  solvers can run it and what each refuses.",
        read_only: true,
        properties: || json!({}),
    },
    Spec {
        name: "select_plan",
        summary: "Select a plan in the window and have the engine check it. Read project_state for \
                  the answer.",
        read_only: false,
        properties: || json!({"plan": plan_schema()}),
    },
    Spec {
        name: "start_run",
        summary: "Ask to run a plan. The person at the window must approve each run, so this returns \
                  at once: follow it with run_status. An answer that starts with \"not now\" means that \
                  the plan is being worked on, or the solver still looked at: ask again when that has \
                  ended. A run writes to a new folder and never changes HEC-RAS files.",
        read_only: false,
        properties: || {
            json!({
                "plan": plan_schema(),
                "step": {"type":"string","enum":["geometry","pre-compute","compute"],
                         "description":"Geometry preprocessor or Pre-compute, or Compute with the solver selected in the window. Omit for Compute with the engine. Solver options apply only to an engine run."},
                "solver": {"type": "string", "enum": crate::engine::Solver::ALL.map(|s| s.flag()),
                           "description": "Omit for the one selected in the window."},
                "threads": {"type": "integer", "minimum": 1, "maximum": MAX_THREADS},
                "keep_mesh": {"type":"boolean","description":"Keep the stored 2D mesh in HEC-RAS. Omit to follow the current prepared files and result."},
                "follow_hec_ras_exactly": {
                    "type": "boolean",
                    "description": "true to compare with HEC-RAS results: a 2D time step that does \
                                    not converge is kept, as HEC-RAS keeps it. false takes such a \
                                    step again in smaller pieces, which HEC-RAS does not do. Omit \
                                    for what is set in the window."
                },
                "allow_unqualified": {
                    "type": "array", "items": {"type": "string"},
                    "description": "Keys project_state lists under needs. They admit features not \
                                    qualified against HEC-RAS; the results are for testing only."
                }
            })
        },
    },
    Spec {
        name: "run_status",
        summary: "Follow a step by plan and see what it made. Engine runs give progress and log, result file, \
                  solver, accuracy tier, omitted outputs and unqualified features. Read the result \
                  file itself with code.",
        read_only: true,
        properties: || {
            json!({"run": {"type": "string",
                           "description": "A run's name in project_state. Omit to follow approved steps and engine runs."}})
        },
    },
    Spec {
        name: "snapshot",
        summary: "Make a map of the highest values or a run snapshot without moving the view. Get by number or list newest first, before a number. Send the text with the picture.",
        read_only: false,
        properties: crate::snapshots::Request::schema,
    },
    Spec {
        name: "view_map",
        summary: "Show a finished run, or the selected plan's input file, on the window's map and \
                  return a picture of the whole model with it. `layers` are its layers in the \
                  picture, `drawn_around_it` the others, such as a terrain. A layer can lie under \
                  another one. Other runs and geometries are not in the picture; `left_out` names \
                  those that are switched on in the window, with their files.",
        read_only: false,
        properties: || {
            json!({"run": {"type": "string",
                           "description": "A run's name in project_state. Omit for the selected plan's \
                                           input."}})
        },
    },
];

pub const MAX_THREADS: usize = 64;

fn plan_schema() -> Value {
    json!({"type": "string", "description": "Plan number, such as p04. Omit for the selected plan."})
}

impl Spec {
    pub fn schema(&self) -> Value {
        json!({"type": "object", "properties": (self.properties)(), "additionalProperties": false})
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StartRun {
    pub plan: Option<String>,
    pub step: Option<String>,
    pub solver: Option<String>,
    pub threads: Option<usize>,
    pub keep_mesh: Option<bool>,
    pub follow_hec_ras_exactly: Option<bool>,
    pub allow_unqualified: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    ProjectState,
    Snapshot(Box<crate::snapshots::Request>),
    SelectPlan { plan: Option<String> },
    StartRun(StartRun),
    RunStatus { run: Option<String> },
    ViewMap { run: Option<String> },
}

impl Command {
    /// Reads a call. Arguments that are not in the table are an error, not ignored.
    pub fn parse(name: &str, arguments: &Value) -> Result<Self, String> {
        #[derive(Default, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        struct Nothing {}
        #[derive(Default, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        struct Plan {
            plan: Option<String>,
        }
        #[derive(Default, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        struct Run {
            run: Option<String>,
        }
        fn read<T: for<'a> Deserialize<'a>>(name: &str, value: &Value) -> Result<T, String> {
            let value = if value.is_null() {
                json!({})
            } else {
                value.clone()
            };
            serde_json::from_value(value).map_err(|e| format!("{name}: {e}"))
        }
        Ok(match name {
            "snapshot" => Self::Snapshot(Box::new(crate::snapshots::Request::parse(
                if arguments.is_null() {
                    json!({})
                } else {
                    arguments.clone()
                },
            )?)),
            "project_state" => {
                read::<Nothing>(name, arguments)?;
                Self::ProjectState
            }
            "select_plan" => Self::SelectPlan {
                plan: read::<Plan>(name, arguments)?.plan,
            },
            "start_run" => {
                let run: StartRun = read(name, arguments)?;
                if run.threads.is_some_and(|t| !(1..=MAX_THREADS).contains(&t)) {
                    return Err(format!("start_run: threads must be 1 to {MAX_THREADS}"));
                }
                if !matches!(
                    run.step.as_deref(),
                    None | Some("geometry" | "pre-compute" | "compute")
                ) {
                    return Err("Choose geometry, pre-compute or compute".into());
                }
                Self::StartRun(run)
            }
            "run_status" => Self::RunStatus {
                run: read::<Run>(name, arguments)?.run,
            },
            "view_map" => Self::ViewMap {
                run: read::<Run>(name, arguments)?.run,
            },
            _ => return Err(format!("no command named {name}")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_command_is_understood_and_strict() {
        for spec in &COMMANDS {
            assert!(
                Command::parse(spec.name, &Value::Null).is_ok(),
                "{}",
                spec.name
            );
            let odd = json!({"no_such_argument": 1});
            assert!(Command::parse(spec.name, &odd).is_err(), "{}", spec.name);
            // What the schema lists, the parser takes.
            for (key, schema) in (spec.properties)().as_object().unwrap() {
                let value = match schema["type"].as_str().unwrap() {
                    "integer" => json!(2),
                    "boolean" => json!(true),
                    "array" => json!(["plan.breach"]),
                    _ => json!("faer"),
                };
                let call = match (spec.name, key.as_str()) {
                    ("start_run", "step") => json!({"step":"geometry"}),
                    ("snapshot", "number") => json!({"kind":"get","number":2}),
                    ("snapshot", "before") => json!({"kind":"list","before":2}),
                    ("snapshot", "place") => json!({"place":{"cell":1}}),
                    ("snapshot", "kind") => json!({"kind":"map"}),
                    ("snapshot", "quantity") => json!({"quantity":"depth"}),
                    _ => json!({ key: value }),
                };
                assert!(
                    Command::parse(spec.name, &call).is_ok(),
                    "{} {key}",
                    spec.name
                );
            }
        }
        assert!(Command::parse("delete_project", &Value::Null).is_err());
        assert!(Command::parse("start_run", &json!({"threads": 0})).is_err());
    }
}

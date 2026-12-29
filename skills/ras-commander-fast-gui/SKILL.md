---
name: ras-commander-fast-gui
description: Drive an open RAS Commander Fast GUI window through its MCP tools - check which solvers can run a HEC-RAS plan, ask for a run, follow it and look at the map. Use when the ras-commander-fast-gui MCP server is connected.
---

# Working in an open RAS Commander Fast GUI window

A person is watching this window. The tools act on the project they have open; there is no tool to open
another one.

1. `project_state` first. It lists the plans and, for the selected plan, each solver's answer:
   `can_run`, or `refuses` with what blocks the plan and, when a permission would admit it, `needs`.
   Without `needs`, no permission makes that solver run the plan.
   While `checking` is true, ask again after a second.
2. `select_plan` to look at another plan, then `project_state` again.
3. `start_run` asks the person for approval. It returns at once. Follow `run_status` every few seconds:
   `awaiting_approval`, `declined`, `running`, then `finished`. While `running`, `runs` lists every plan
   that is running; the person may have started others. Do not ask again after `declined`.
4. `run_status` of a finished run gives the results HDF path. Read numbers from that file with code
   (RAS Commander, h5py), not from the map picture.
5. `view_map` shows the run in the window and returns a picture.

Choosing a solver: `mkl` and `faer` run 1D and 2D plans. `amg`, `gpu-amg` and `gpu-amg-vram` are
experimental and run 2D diffusion-wave plans; the last two need an NVIDIA GPU and the CUDA plugin.

Name the solver from `solver_that_ran`, not the one asked for. 1D finite-difference plans always use the
engine's own solver, and `gpu-amg` solves small systems on the CPU.

Report honestly:

- The engine is not HEC-RAS. Results are not for regulatory use until validated against HEC-RAS.
- `accuracy_tier` grades the kind of plan, not this model.
- Pass `allow_unqualified` only when the person wants it, and say so with the results: features under
  `unqualified` have not been qualified against HEC-RAS.
- Name anything under `omitted_outputs`.

For many plans, scripting or batch work, use the `fast-unsteady` command line or RAS Commander instead.

# RAS Commander Desktop

By [CLB Engineering](https://clbengineering.com/). Open a HEC-RAS project, inspect its plans, run them
with HEC-RAS or the [Fast Unsteady Engine](https://github.com/gpt-cmdr/ras-commander-fast-unsteady),
written in Rust, and look at the results on a map. Until December 2026 this was RAS Commander Fast GUI; its
settings and earlier runs are taken over, and [agent connections](#agents) are set up once more.

> **Experimental. Not for regulatory use.** The engine is not HEC-RAS and is not produced, reviewed
> or endorsed by the U.S. Army Corps of Engineers Hydrologic Engineering Center. Validate each model
> against official HEC-RAS before relying on its results.

## Get the program

Sign in to GitHub. Open the latest successful [checks run on main](https://github.com/gpt-cmdr/ras-commander-desktop/actions/workflows/checks.yml?query=branch%3Amain+event%3Apush).
Under **Artifacts**, download **RAS Commander Desktop.zip**. GitHub keeps it for 30 days.
Choose **Extract All**, read `START HERE.txt` and open `ras-commander-desktop.exe` on 64-bit Windows.
Keep the files together. Work in a copy of your project.

The zip includes the Fast Unsteady Engine, oneMKL and fast-precompute. It leaves out the CUDA plugin,
HEC-RAS and Python. See [Solvers](#solvers) and [HEC-RAS](#hec-ras) for when you need them.

If Windows says that `VCRUNTIME140.dll` was not found, install Microsoft's free
[Visual C++ runtime](https://aka.ms/vc14/vc_redist.x64.exe). HEC-RAS 6.6 and 7.0.2 need it too, so
most PCs with HEC-RAS have it.

## What it does

- **Plans**: the project's plans in a list beside the map, grouped by geometry. Tick the ones to run
  and press **Run ticked plans**: several run at the same time, and each shows whether it waits, runs
  or is done.
- **Validate** compares two results of a plan, second minus first. **Run and compare** asks
  before starting the missing runs. If Pre-compute reveals a permission the solver needs, HEC-RAS
  can continue while you choose **Allow and run** or **Leave it out**.
  Tick **HEC-RAS** again with the same version for a repeat. A different version starts a new pair.
  With existing results,
  choose the pair, tick only HEC-RAS repeats with the same inputs and press **Compare**.
  Select a row for both values and what
  was left out. **Count again** applies edited tolerances without running a plan. **Compare** keeps those
  settings until you choose **Usual tolerances** or other results. The page checks file sizes and dates
  every minute. **Check files** reads the full results. **Copy** gives a spreadsheet table with file
  hashes, units, tolerances and the reasons for omissions. Select a water surface or velocity row
  to locate its largest difference, or **Flooded cells** to see where each result is wet.
  **Save report…** writes the comparison as one page for any browser, which needs no internet. The same
  numbers are inside it as JSON for other programs. Folder names are left out unless you tick **Include
  folder names**. If the program is ended by force while it saves, the page that was to be replaced can stand
  in the folder as "replaced report …" and the new one as "unfinished report …".
- **Comparison in Plans**: when a run ends, its maximum water surfaces are compared with the HEC-RAS results of
  the same plan. **Matches** means no cross section or cell differs by more than 0.01 ft (0.003 m);
  otherwise the list shows the largest difference. Flows and hydrographs are not compared, and neither
  are results on another mesh or other cross sections; the plan's details say so. A run made before the
  plan was edited is marked **Edited since run**.
- **Plan**: how the selected plan stands, its simulation window, files and intervals, and whether text
  files were edited after HEC-RAS last computed it.
- **Solvers**: the engine's own answer for this plan from each of its solvers: runs, or what blocks it.
  What blocks it, and the engine's own words, are under **Why?**. The lists of solvers say in a few words
  what each is for.
- **The question before a run**: the engine looks at each plan before it runs. When the chosen solver does
  not simply run one, a short question says so, with a list of what can run it instead: the other
  solvers, **Pure Rust** first, and HEC-RAS last. For a feature that is not shown to match HEC-RAS, a line beside
  the button says how far results were off in tests on other models. Pressing the button is the
  permission, for that run only, and the run is marked for testing only. Choosing **Full GPU** is the
  permission that solver itself needs. A chosen solver that can run the plan and only needs a permission
  stays chosen, unless another needs none or was found closer to HEC-RAS. A run does not start when the
  plan's files have changed since. When the project, plan, geometry or flow file was saved while the
  question was open, or before HEC-RAS began with a plan that had to wait, the question comes again and
  says so.
- **Preprocessed with 6.4.1**: the engine does not take the files that this HEC-RAS version made for the
  plan. In the run question, **Pre-compute and run as** shows the version each plan will use.
  When the versions differ, the list names each plan’s version. Picking one version applies it to
  every plan that needs Pre-compute. Only versions that work for all those plans are offered.
- **HEC-RAS version**: the list beside the solver picks the version to solve as, 6.6 or 7.0.2, whatever
  version wrote the plan. Until one is picked, each plan is solved as its own version or the nearest to
  it. Plans with cross sections and 2D areas, and finite-volume 1D plans, are solved as 7.0.2 only.
- **Follow HEC-RAS exactly**: when a time step of a 2D area does not converge, HEC-RAS keeps it and goes
  on. The engine takes it again in smaller pieces, so its results differ from HEC-RAS there. Turn this on
  to compare the two. A run says how many steps were taken again or kept without converging. It is there
  for plans with 2D areas, on an engine from 0.7.
- **HEC-RAS as the solver**: HEC-RAS is the last entry in the list of solvers. The list beside it then
  has the installed versions, with the one the plans were authored in, or the nearest to it, picked. It
  also runs plans the engine has no input for. The line above the steps names the release for the
  selected plan. If a release you chose disappears, choose another before running HEC-RAS.
- On an unsteady plan, **Geometry preprocessor** makes the tables in a copy. **Show tables** and
  **Messages** open what it made and what HEC-RAS said. **Pre-compute** makes the files the engine
  reads. **Compute** runs the plan. Click a state for details. With HEC-RAS as solver, the selected
  release runs Geometry preprocessor and Compute. Pre-compute uses it too, but for 7.0.2 files
  it first tries the Rust program when available.
  With the engine, the first two steps use the **as** version, the next later installed release, or
  the latest if none is later. Without an engine they use the nearest release for the plan.
  Geometry preprocessor checks for RAS Commander 0.97.0 or newer before copying the project.
- **Keep the 2D mesh** lets HEC-RAS use the stored cells when another version made them. Choose it
  if rebuilding fails with “more than 8 sides”. It starts off unless the current prepared files or
  result used it. It needs RAS Commander 0.130.0 or newer and Shapely 2 or newer. Only the temporary
  copy is locked. A new breakline will not reshape a locked mesh. Rust Pre-compute does not lock it.
- Tick plans and open **Steps** to see how many plans or geometries will run with each version.
  For a 2D plan, a step that can start HEC-RAS asks about the mesh first. Shared geometry runs
  once, using the first ticked plan in project order.
  With HEC-RAS, **Run ticked plans** leaves out plans with missing files. With the engine it
  leaves out unprepared plans with missing files or an early refusal. The reason appears below
  the button. To try one anyway, use **Run anyway** on its page. Running a step leaves your
  ticks as they were.
- **Early check** looks for plans the engine cannot run before HEC-RAS spends time on them.
  **Run anyway** means files are missing or the check found a problem. Click the reason for details.
  The check needs an engine with the `early-check` command.
- **Runs**: every run so far with the solver that actually ran, its time and its log. **Run with all
  solvers** runs one plan with each solver that accepts it, one after another.
- **Results**: highest maximum water surface per 2D flow area and for the cross sections, the run
  summary, and the difference in maximum water surface from the HEC-RAS results of the same plan or
  from another run.
- **The window**: the plans are on the left, the map in the middle, and the selected plan and the layers
  on the right. **Runs** and **Results** are tabs in a drawer below the map, which can be enlarged over the
  map. Its tab and its height are as you left them at the next start. The switches at the top right open and
  close **Plan**, **Runs and results**, **Layers** and **Tables**, and dragging an edge resizes them. The
  project's name at the top holds **Open project…** and **Reload**, and the moon at the end of that line
  switches to dark colours. The line at the bottom says what is going on, with its **Stop**.
- **Kept for the next start**: the solver or HEC-RAS and its version, **Follow HEC-RAS exactly**, how many
  plans run at once, the threads, whether **Plan**, **Layers** and **Runs and results** are open, and the
  size of the window. **Agent access** and the street map start as your last click in any window left
  them, for your Windows user on this computer only. Clicks in two windows at the same moment count in the
  order in which they were saved. Windows that are already open keep their state. The permission for a run
  is not kept.
- **Map**: opens on the project's current plan. It is drawn by an embedded
  [RustGIS](https://github.com/opengeos/RustGIS). The scale bar is in feet for US customary models.
- **Layers**: the project's layers as RAS Mapper lists them, with its names, order and colours:
  features, geometries with every layer HEC-RAS wrote, each plan's results (maximum depth, velocity
  and water surface), map layers and terrains. Runs are listed with the results. Right-click a layer
  to zoom to it, make it transparent or move it. A layer whose file is missing is grey and says so.
  The selected plan and the terrain its geometry names are on at first.
- **Geometry tables**: click a cell, a cell face, a cross section or a storage area on the map to see
  its table and curve at the right, with the file they come from. **Tables** (Ctrl+5) finds the same
  places by number or name: `west 12` lists the cell and the face 12 of the 2D area West to choose from.
  Choose **Compared with** to see differences from another file, then select a row to see both curves and the numbers behind it.
  Cells and faces are numbered as in the file, from 0. With the keyboard, Tab goes to the table and the
  left and right arrows show its other columns. **Zoom to it** puts the place in the middle of the map,
  and **Copy** takes all digits. When preparing or HEC-RAS gives the plan other files, the panel is
  empty again.
- **Legend**: in a corner of the map, for the coloured layer on top. Every plan and run is drawn with
  the same colours, so that you can compare two of them. **Range…** changes the values.

## Solvers

| Solver | Runs | Needs | In the engine's log and for agents |
|---|---|---|---|
| **Pure Rust** | 1D, 2D and coupled plans | nothing else | `faer` |
| **Intel MKL** | the same plans | Intel oneMKL libraries | `mkl` |
| **Multigrid** | 2D diffusion wave | nothing else | `amg` |
| **GPU-assisted** | 2D diffusion wave | NVIDIA GPU and the engine's CUDA plugin | `gpu-amg` |
| **Full GPU** | 2D diffusion wave, its time steps on the GPU | the same, from a build with the resident solver | `gpu-amg-vram` |

Multigrid and the GPU solvers are experimental in the engine. 1D finite-difference plans always use the
engine's own solver, whichever is asked for, and GPU-assisted solves small systems on the CPU.
When the solver can use fewer threads than requested, the plan and the **Threads each** tooltip
show the limit if the engine reports it. For a plan that needs permission, the limit is not shown.
Runs and solver comparisons say when the processor solved every system despite a request for
graphics card assistance.
The engine, oneMKL and the CUDA plugin are found on their own when they are beside this program.
When one is missing or does not load, press the button at the top that names what runs the plans, left of
**Agent access**. It opens **Engine files**, which sets where they are. The engine's release archives
hold no CUDA plugin; it is built from the engine source, `crates/fast-unsteady-gpu-dw-cuda/cuda`. A plugin that loads can still lack
code for the installed card. The engine finds that out when the run starts, and the run then fails
with the engine's message.

## Agents

**Agent access** lets an MCP client, such as Claude Code, work in the open window. It is off until
you turn it on. Turning access off in any window also turns it off for the next start unless you
switch it on again. There are six tools:
`project_state`, `select_plan`, `start_run`, `run_status`, `snapshot` and `view_map`.

On Windows, choose **Agent access** and **Copy MCP entry**. Add that entry to your agent program
as a local MCP server. The command is the full path to `ras-commander-desktop.exe` and the arguments
are `["mcp"]`. For Claude Code, replace the example path with the full path to your program and run
`claude mcp add --scope user ras-commander-desktop -- "C:\full path\ras-commander-desktop.exe" mcp`.

The first tool call uses the window you last used among those with access on. If no window is open,
the helper opens one. It stays with that window and warns the agent before switching to another.
If you close the window, the same helper won't reopen it. A new chat can open one.
While access is on, any agent program you use on this computer can use this window. If a call
loses its connection, check what happened before asking again. The helper never repeats it.

- Every run an agent asks for waits for **Allow this run** in the window.
- Whenever access is on, the HTTP server listens on this computer only, on a random port, and needs a
  new token each time.
- The window shows that access is on. Each call is written to `agent-log.jsonl` in the settings folder.
- No tool opens another project, changes a file of the model or runs code. `snapshot` writes its own.

[The skill](skills/ras-commander-desktop/SKILL.md) tells an agent how to use them.

**If you used it as RAS Commander Fast GUI:** the program is now `ras-commander-desktop.exe`, so change
shortcuts and scripts that start it. In Claude Code, remove the old connection with
`claude mcp remove ras-commander-fast-gui` and, on Windows, add the new one with the command above. An agent
that has a copy of the skill needs the one from `skills/ras-commander-desktop`. The tools are the same.

HEC-RAS files are never changed. Each run gets a new folder,
`<project>/fast-unsteady-runs/<plan>-<UTC time>/`, with the results HDF, `run.json` (the request and
the engine's report) and `engine.log`. After an unexpected close on Windows, reopen the original project
to check on its runs. **Runs** and the line at the bottom show a Rust solver or a HEC-RAS that is still
working, and you can stop it there. A run in another window appears here automatically when that
window closes or the run ends.
If you know an **Unknown** run has stopped, choose **It isn't running any more** under **Runs**.
The program checks again whether it still goes on here and recovers complete results. Otherwise the run
stays **Unknown** with no results to view or compare, and the plan is free to run again.
A copy cannot control the original run.

HEC-RAS keeps one `.x##` file per geometry and marks it with the plan it computed last, and the engine
refuses it for any other plan. For such a plan this program gives the engine a copy marked with the
plan's own short identifier, in a folder that is removed when the engine is done. `run.json` says so
under `prepared`. The project's own file is not touched.

## HEC-RAS

When `fast-precompute` is beside this program, **Pre-compute** tries it first for 7.0.2 files. It needs neither HEC-RAS
nor Python, and takes only the plans it is qualified for. Other plans, and running plans in HEC-RAS, need
Windows, HEC-RAS and Python with [RAS Commander](https://github.com/gpt-cmdr/ras-commander)
(`pip install "ras-commander[compute]"`; set `RAS_COMMANDER_PYTHON` when `python` is not the one that has it).
HEC-RAS works on a temporary copy beside the project's folder, so that relative paths still hold; the
copy leaves out earlier results and is removed at the end. After a question before a run,
`fast-precompute` works on that copy too, and neither starts unless the project, plan, geometry and flow
file in it are those you were asked about. What either makes is kept in
`fast-unsteady-runs/hec-ras/`. Each time a plan is computed or prepared it gets a folder of its own there,
with a `run.json` from before anything starts. It says which version ran, how long it took and why it
failed, if it did. **Runs** lists them beside the runs of the engine, a preparation only when it did not
succeed.

Closing the window stops HEC-RAS. After an unexpected close it goes on with the plan it is at. When you
open the project again, the program keeps the results and removes the copy. HEC-RAS waits an hour for
that before the next plan. Then it ends, and **Runs** says of the plans that are left that it did not
begin with them.

Results that can't be kept yet, because another program has them open or the drive is full, stay in the
copy, and **Runs** says where that is and what is in the way. F5 tries again. **Leave them there**
ends the waiting: the run then says **Not kept**, and the copy stays until you delete it. A results file that
has reached the project by then is checked once more instead, and the run is finished if the file is whole and
is the one that HEC-RAS made.

A DSS or restart file that can't be kept isn't waited for. The results are there and can be used, the run says
**Not kept**, why, and in which folder the file still is. Copy it from there. You can delete the folder when no
plan is running or waiting in HEC-RAS. It can have several GB.

A plan is worked on in one place at a time: while the engine or HEC-RAS has it, or it waits for one of
them, the buttons that would start it again say so.

Nobody sees the windows of HEC-RAS while it works, so the program looks after them. It answers message
boxes and shows under the results what they said. When HEC-RAS finds errors in the model's data and only
waits, it is ended, and the plan fails with those errors. When nothing has moved for 20 minutes, or a box
can't be answered, the window says so; whether to stop it is up to you.

## Reporting a problem

**CLB Engineering** at the bottom right opens **About**: the versions of this program and the engine, the
HEC-RAS versions found, and Python. **Copy** takes them for a report. File paths are left out unless you tick
them.

## Limits

- The engine needs a plan HDF (`.p##.tmp.hdf` or a completed `.p##.hdf`) and the `.b##` and `.x##`
  files beside it, whole and from the same preparation. **Pre-compute** makes them. This program does not
  edit plans.
- Which plans run is up to the engine; its `docs/known-gaps.md` lists what it refuses.
- The early check finds what is certain to be refused. A plan it says nothing about can still be refused
  once it is prepared.
- The engine often cannot read files that HEC-RAS 6.3 and earlier wrote. When it cannot, the program
  offers to have a newer HEC-RAS prepare the plan again. The old files, with their results, stay.
- Geometry tables are those of the HEC-RAS version that prepared the plan. Solving as another version does
  not compute them again.
- The bundled Fast Unsteady Engine 0.7.2 reports progress for every plan, including 1D and coupled plans.
  Versions 0.7.0 and 0.7.1 report it only for standalone 2D diffusion wave. When an older engine gives
  no progress, the window shows elapsed time. What HEC-RAS is
  doing, which moment it computes and how far it is are read from the window in which it shows that. Tried
  with 6.6 and 7.0.2 in English. What isn't recognized there is left out.
- Cell faces and computation points are drawn once the map is close enough to tell them apart. The
  layer list says **zoom in to see** until then.
- The street map is off until you tick **Street map**, and then stays on until you turn it off. Its tiles
  come from openstreetmap.org, which sees the area on your screen. While it is on, the line at the bottom
  says so and turns it off.
- Terrain modifications are not drawn: the terrain is shown as it was before them.
- Event conditions and web maps are listed but not drawn. Of a plan's results, only the highest values
  are mapped.
- A model whose files, RAS Mapper project and terrain state no coordinate system is drawn in its own
  coordinates, with a note and no basemap, until you enter an EPSG code or choose a `.prj` file. The
  program does not guess one.
- No hydrographs, profiles or animation yet.

## Build and run

Rust 1.95 or later and a C compiler. The first build compiles RustGIS and is long.

```sh
cargo run --release -p ras-commander-desktop -- path/to/Project.prj
```

A project can also be opened by dropping its folder or its `.prj` file on the window. The program
asks first, and asks which one when a folder holds several.

The engine is a separate program. It is looked for in `FAST_UNSTEADY_EXE`, then beside this program,
then on `PATH`; **Choose…** in **Engine files** overrides that.

On Windows the window uses DirectX 12, which opens much faster than Vulkan did in testing. Set
`WGPU_BACKEND` (`dx12`, `vulkan` or `gl`) to choose another.

## Layout

| Crate | Job |
|---|---|
| `crates/core` | Project, engine runs, results, map layers, agent commands and MCP server. No UI. |
| `crates/app` | The window (egui) and the embedded RustGIS map. |

## Test

```sh
cargo test
```

Five window tests need HEC-RAS files and an engine, and are ignored by default; `crates/app/src/tests.rs` says how to
run them.

Agents and people who change the code start with [AGENTS.md](AGENTS.md) and
[how a change gets in](docs/development.md).

## Design notes

- [Should the Rust engines have an MCP server?](docs/mcp-decision.md)

## License

MIT. RustGIS is Apache-2.0.

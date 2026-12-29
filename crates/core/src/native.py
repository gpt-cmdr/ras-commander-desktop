"""Has HEC-RAS prepare or compute plans, through RAS Commander: run.py <prj> <Ras.exe> <task> <plan>..."""
import json
import sys
import threading
import time
from pathlib import Path


def say(**what):
    print("RAS-GUI " + json.dumps(what), flush=True)


import psutil
from ras_commander import RasCmdr, RasPreprocess, RasPrj, init_ras_project


def written(folder, stem, plan):
    """The sizes and times of what the solver reads, or None until all of it is there."""
    text = (folder / f"{stem}.p{plan}").read_text(errors="replace")
    geometry = next(l[11:].strip() for l in text.splitlines() if l.startswith("Geom File=g"))
    inputs = [folder / f"{stem}.b{plan}", folder / f"{stem}.x{geometry}"]
    # The solver goes on writing to this one, so it does not come to rest.
    hdf = folder / f"{stem}.p{plan}.tmp.hdf"
    try:
        about = [p.stat() for p in [hdf, *inputs]]
    except OSError:
        return None
    if not all(a.st_size for a in about):
        return None
    return [(a.st_size, a.st_mtime_ns) for a in about[1:]]


def end_at_solver(done, project, plan):
    """Ends HEC-RAS once it has started its solver, what the solver reads is there and at rest, and
    HEC-RAS's own writer (RasProcess) has ended. RAS Commander waits for a line in the solver's log,
    which some plans write only at the end of the solve."""
    before, since = None, 0.0
    while not done.wait(0.1):
        try:
            started = psutil.Process().children(recursive=True)
            names = [p.name().lower() for p in started]
        except psutil.NoSuchProcess:
            continue
        solving = any(n.startswith("rasunsteady") for n in names)
        writing = any(n.startswith("rasprocess") for n in names)
        now = written(project.parent, project.stem, plan) if solving and not writing else None
        if now is None or now != before:
            before, since = now, time.monotonic()
        elif time.monotonic() - since >= 1:
            # Ras.exe first, or it would act on the end of its solver.
            for wanted in ("ras.exe", "rasunsteady"):
                for p, name in zip(started, names):
                    if name.startswith(wanted):
                        try:
                            p.kill()
                        except psutil.NoSuchProcess:
                            pass


project, exe, task, *plans = sys.argv[1:]
ras = init_ras_project(project, exe, ras_object=RasPrj(), load_results_summary=False)
for plan in plans:
    say(started=plan)
    error = None
    try:
        if task == "prepare":
            done = threading.Event()
            threading.Thread(target=end_at_solver, args=(done, Path(project), plan), daemon=True).start()
            try:
                # Waiting is for the caller to end.
                result = RasPreprocess.preprocess_plan(
                    plan, ras_object=ras, max_wait=7 * 86400, fix_line_endings=False
                )
            finally:
                done.set()
        else:
            result = RasCmdr.compute_plan(plan, ras_object=ras, force_rerun=True, verify=True)
        if not result:
            error = str(getattr(result, "error", None) or "HEC-RAS did not finish the plan")
    except Exception as e:
        error = f"{type(e).__name__}: {e}"
    say(ended=plan, error=error)

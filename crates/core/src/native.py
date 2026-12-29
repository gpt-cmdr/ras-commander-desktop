"""Has HEC-RAS prepare or compute plans, through RAS Commander: run.py <prj> <Ras.exe> <task> <plan>..."""
import json
import sys
import threading


def say(**what):
    print("RAS-GUI " + json.dumps(what), flush=True)


import psutil
from ras_commander import RasCmdr, RasPreprocess, RasPrj, init_ras_project


def end_at_solver(done):
    """Ends HEC-RAS when it starts its solver: what the solver reads is then complete. RAS Commander waits
    for a line in the solver's log, which some plans write only much later."""
    while not done.wait(0.1):
        try:
            started = psutil.Process().children(recursive=True)
            if any(p.name().lower().startswith("rasunsteady") for p in started):
                # Ras.exe first, or it would act on the end of its solver.
                started.sort(key=lambda p: p.name().lower() != "ras.exe")
                for p in started:
                    if p.name().lower().startswith("ras"):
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
            threading.Thread(target=end_at_solver, args=(done,), daemon=True).start()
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

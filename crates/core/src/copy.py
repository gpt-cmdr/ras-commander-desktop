"""Run as bridge.py in a private working directory. Keep library output off the wire."""
import json
import os
from pathlib import Path
import sys
import threading

wire, sys.stdout = sys.stdout, sys.stderr


def say(**fields):
    print(json.dumps(fields), file=wire, flush=True)


def inventory(report):
    root = next(Path(f["source"]).parent for f in report.files if f["kind"] == "project")
    blocked = {n: [b["message"] for b in plan["blockers"]]
               for n, plan in report.plans.items() if not plan["can_run"]}
    return dict(answer=report.answer, blocked=blocked, files=len(report.files),
                outside=sum(not Path(f["source"]).is_relative_to(root) for f in report.files),
                sizes=report.sizes,
                missing=[f["source"] for f in report.omitted if f["reason"] == "already missing"],
                warnings=report.limitations + [f["inspection_warning"] for f in report.files
                                              if "inspection_warning" in f])


def main(request):
    import ras_commander as ras
    if not hasattr(getattr(ras, "RasCopy", None), "copy"):
        version = getattr(ras, "__version__", "version unknown")
        say(error=f"Making a copy needs a newer RAS Commander than the one found ({version}).")
        return
    project = Path(request["project"])
    options = dict(plans=request["plans"], results="full" if request["full"] else "none")
    if request["destination"] is None:
        say(inventory=inventory(ras.RasCopy.plan(project, **options)))
        return

    folder = Path(request["destination"])
    if not folder.is_absolute():
        say(error="Give the full path to a new folder.")
        return

    # Observe the library's own staging directory before creation, even if Python
    # dies during the first write. Never claim or remove a neighbour's folder.
    def observe(event, args):
        if event == "os.mkdir":
            path = Path(args[0])
            if path.parent == folder.parent and path.name.startswith(".ras-"):
                say(staging=str(path))

    sys.addaudithook(observe)
    stop = threading.Event()

    def listen():
        if os.read(sys.stdin.fileno(), 1):
            stop.set()

    threading.Thread(target=listen, daemon=True).start()
    stages = {"plan": "Checking the plans", "destination": "Checking the folder",
              "copy": "Copying", "recheck": "Checking the originals",
              "edit": "Updating references", "validate": "Reading the copy",
              "verify": "Checking the copy", "publish": "Finishing the copy"}

    def progress(stage, name):
        say(doing=stages.get(stage, "Making the copy") + (f" — {name}" if name else "…"))

    approval = request["approval"]
    if approval:
        current = inventory(ras.RasCopy.plan(project, **options))
        if current["blocked"] != approval:
            say(error="The plans have changed. Check the list again before copying.")
            return
    try:
        result = ras.RasCopy.copy(project, folder, make_anyway=bool(approval),
                                  progress=progress, stopped=stop.is_set, **options)
    except ras.CopyBlocked:
        say(error="A plan can no longer run. Check the list again before copying.")
        return
    info = inventory(result.report)
    info["warnings"].extend(result.warnings)
    info["missing"].extend(f["source"] for f in result.missing_external)
    info["missing"] = list(dict.fromkeys(info["missing"]))
    name = next(f["destination"] for f in result.report.files if f["kind"] == "project")
    say(done=dict(project=str(result.folder / name), inventory=info,
                  changed=[f["destination"] for f in result.changed]))


try:
    main(json.loads(Path(sys.argv[1]).read_text(encoding="utf8")))
except InterruptedError:
    say(error="Copy stopped. You can start again.")
except FileExistsError:
    say(error="That folder already exists. Choose a new name.")
except PermissionError:
    say(error="Access was denied. Check that you can read the project and write beside the new folder.")
except (ValueError, OSError) as error:
    reason = str(error).splitlines()[0] if str(error) else ""
    if "Traceback" in reason or "WinError" in reason or "Errno" in reason:
        reason = ""
    say(error=f"Check the project files and choose a new folder with enough space. {reason}".strip())
except Exception:
    say(error="RAS Commander couldn't finish. Check the project and your Python installation, then try again.")


"""Exercise the embedded bridge without installing RAS Commander."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "crates/core/src/copy.py"


class Copy(unittest.TestCase):
    def ask(self, module, *, lines=False, startup="", **options):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "ras_commander.py").write_text(module, encoding="utf8")
            request = dict(project=str(root / "M.prj"), plans=["p02"], full=True,
                           destination=None, reviewed="seen", make_anyway=False)
            (root / "request").write_text(json.dumps(request | options))
            run = subprocess.run([sys.executable, "-c", startup + SCRIPT.read_text(encoding="utf8"),
                                  "request"], cwd=root,
                                 input="", capture_output=True, timeout=10, text=True, check=True)
            if lines:
                return [json.loads(s) for s in run.stdout.splitlines() if s.startswith("{")]
            return json.loads(run.stdout.splitlines()[-1])

    def test_old_release(self):
        reply = self.ask('__version__ = "1.2.3"')
        self.assertIn("1.2.3", reply["error"])
        self.assertIn("newer RAS Commander", reply["error"])

    def test_never_show_a_traceback(self):
        reply = self.ask('raise RuntimeError("Traceback: private detail")')
        self.assertNotIn("Traceback", reply["error"])


    def test_the_report_keeps_the_library_words_and_counts(self):
        info = self.ask(LIBRARY)["inventory"]
        self.assertEqual(info["blocked"], {"02": ["Plan 02 — Flow file u02, line 17."]})
        self.assertEqual(info["answer"], "Can't be run as it is")
        self.assertEqual(info["outside"], 1)
        self.assertEqual(info["missing"], ["Rain.dss"])
        self.assertEqual(info["sizes"], {"none": 4, "full": 9})


    def test_only_the_reviewed_list_is_approved(self):
        destination = str(Path.cwd() / "unused")
        for override in [False, True]:
            reply = self.ask(LIBRARY, destination=destination, reviewed="old", make_anyway=override)
            self.assertEqual(reply["changed"]["fingerprint"], "seen")
        reply = self.ask(LIBRARY, destination=destination, make_anyway=True)
        self.assertEqual(reply["done"]["changed"], ["M.prj"])
        self.assertEqual(reply["done"]["inventory"]["missing"], ["Rain.dss", "Other.dss"])
        self.assertEqual(reply["done"]["inventory"]["warnings"], ["Prepare again.", "Recent save."])

        reply = self.ask(LIBRARY, destination=destination, reviewed="  ")
        self.assertIn("Check the list again", reply["error"])

    def test_progress_is_readable(self):
        module = LIBRARY.replace('progress("copy", "M.prj")', 'progress("copy", "Größe.dss"); progress("plan", None)')
        lines = self.ask(module, destination=str(Path.cwd() / "unused"), make_anyway=True, lines=True)
        self.assertEqual([x["doing"] for x in lines if "doing" in x],
                         ["Copying \u2014 Gr\u00f6\u00dfe.dss", "Checking the plans\u2026"])

    def test_old_copy_api(self):
        reply = self.ask('__version__="2.1"\nclass RasCopy:\n    def copy(): pass')
        self.assertIn("2.1",reply["error"])

    def test_noise_before_and_during_import(self):
        noisy = 'import os; os.write(1,b"noise")\n'
        self.assertIn("inventory",self.ask(noisy + LIBRARY))
        self.assertIn("inventory",self.ask(LIBRARY, startup=noisy))

    def test_long_file_signals_progress(self):
        module = LIBRARY.replace('progress("copy", "M.prj")',
            'import time; time.monotonic = lambda: 1e20; stopped()')
        lines = self.ask(module, destination=str(Path.cwd() / "unused"), make_anyway=True, lines=True)
        self.assertIn({"alive": True}, lines)

    def test_eof_stops_work(self):
        reply = self.ask(LIBRARY.replace('progress("copy", "M.prj")',
                         'import time; time.sleep(0.2)\n        if stopped(): raise InterruptedError()'),
                         destination=str(Path.cwd() / "unused"), make_anyway=True)
        self.assertIn("stopped",reply["error"])

    def test_normalized_staging_and_missing_parent(self):
        folder = Path.cwd() / "sub" / ".." / "unused"
        module = LIBRARY.replace('progress("copy", "M.prj")',
            'import os, sys; sys.audit("os.mkdir", os.path.join(os.path.dirname(folder), ".ras-test"), 0, -1)')
        lines = self.ask(module, destination=str(folder), make_anyway=True, lines=True)
        self.assertEqual(lines[0]["staging"], os.path.join(os.path.dirname(os.path.abspath(folder)), ".ras-test"))
        error = self.ask(LIBRARY, destination=str(Path.cwd() / "absent-folder" / "out"))
        self.assertIn("absent-folder",error["error"])


LIBRARY = """
from types import SimpleNamespace

class CopyChanged(ValueError):
    def __init__(self, report):
        self.report = report

class CopyBlocked(ValueError):
    pass

class RasCopy:
    @staticmethod
    def plan(project, plans, results):
        assert plans == ["p02"] and results == "full"
        issue = dict(message="Plan 02 — Flow file u02, line 17.")
        return SimpleNamespace(fingerprint="seen", files=[dict(source=str(project), kind="project", destination="M.prj"),
                                      dict(source=str(project.parent.parent / "Flow.dss"))],
            plans={"02": dict(can_run=False, blockers=[issue])}, answer="Can't be run as it is",
            sizes={"none": 4, "full": 9}, limitations=["Prepare again."],
            omitted=[dict(source="Rain.dss", reason="already missing")])

    @staticmethod
    def copy(project, folder, plans, results, make_anyway, progress, stopped, reviewed):
        if reviewed != "seen":
            raise CopyChanged(RasCopy.plan(project, plans, results))
        if not make_anyway:
            raise CopyBlocked()
        progress("copy", "M.prj")
        return SimpleNamespace(folder=folder, report=RasCopy.plan(project, plans, results),
            warnings=["Recent save."], changed=[dict(destination="M.prj")],
            missing_external=[dict(source="Other.dss")])
"""

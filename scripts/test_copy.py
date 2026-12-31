"""Exercise the embedded bridge without installing RAS Commander."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "crates/core/src/copy.py"


class Copy(unittest.TestCase):
    def ask(self, module, **options):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "ras_commander.py").write_text(module, encoding="utf8")
            request = dict(project=str(root / "M.prj"), plans=["p02"], full=True,
                           destination=None, approval=None)
            (root / "request").write_text(json.dumps(request | options))
            run = subprocess.run([sys.executable, "-c", SCRIPT.read_text(encoding="utf8"),
                                  "request"], cwd=root,
                                 capture_output=True, timeout=10, text=True, check=True)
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

    def test_only_the_reviewed_reasons_are_approved(self):
        destination = str(Path.cwd() / "unused")
        reply = self.ask(LIBRARY, destination=destination, approval={"02": ["Old reason"]})
        self.assertIn("changed", reply["error"])
        reply = self.ask(LIBRARY, destination=destination)
        self.assertIn("Check the list", reply["error"])
        reply = self.ask(LIBRARY, destination=destination,
                         approval={"02": ["Plan 02 — Flow file u02, line 17."]})
        self.assertEqual(reply["done"]["changed"], ["M.prj"])
        self.assertEqual(reply["done"]["inventory"]["missing"], ["Rain.dss", "Other.dss"])
        self.assertEqual(reply["done"]["inventory"]["warnings"], ["Prepare again.", "Recent save."])


LIBRARY = """
from types import SimpleNamespace

class CopyBlocked(ValueError):
    pass

class RasCopy:
    @staticmethod
    def plan(project, plans, results):
        assert plans == ["p02"] and results == "full"
        issue = dict(message="Plan 02 — Flow file u02, line 17.")
        return SimpleNamespace(files=[dict(source=str(project), kind="project", destination="M.prj"),
                                      dict(source=str(project.parent.parent / "Flow.dss"))],
            plans={"02": dict(can_run=False, blockers=[issue])}, answer="Can't be run as it is",
            sizes={"none": 4, "full": 9}, limitations=["Prepare again."],
            omitted=[dict(source="Rain.dss", reason="already missing")])

    @staticmethod
    def copy(project, folder, plans, results, make_anyway, progress, stopped):
        if not make_anyway:
            raise CopyBlocked()
        progress("copy", "M.prj")
        return SimpleNamespace(folder=folder, report=RasCopy.plan(project, plans, results),
            warnings=["Recent save."], changed=[dict(destination="M.prj")],
            missing_external=[dict(source="Other.dss")])
"""

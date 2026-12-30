"""The part of native.py that looks after HEC-RAS, with made-up processes and a made-up clock."""

import importlib.util
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

# Nothing is left beside the script, which the program is built from.
sys.dont_write_bytecode = True
SCRIPT = Path(__file__).parents[1] / "crates/core/src/native.py"


class Gone(Exception):
    pass


class Made:
    """A process that has a name and has used some seconds of the processor."""

    def __init__(self, pid, name, seconds=0.0):
        self.pid, self._name, self.seconds, self.ended = pid, name, seconds, False

    def name(self):
        if self.ended:
            raise Gone
        return self._name

    def cpu_times(self):
        return types.SimpleNamespace(user=self.seconds, system=0.0)

    def kill(self):
        self.ended = True


def script(processes):
    """native.py, without the packages it needs."""
    psutil = types.ModuleType("psutil")
    psutil.Error = Gone
    alive = lambda recursive: [p for p in processes if not p.ended]
    psutil.Process = lambda: types.SimpleNamespace(children=alive)
    spec = importlib.util.spec_from_file_location("native", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    with mock.patch.dict(sys.modules, {"psutil": psutil}):
        spec.loader.exec_module(module)
    module.boxes = lambda pids: []
    module.told = []
    module.say = lambda **what: module.told.append(what)
    return module


class Watching(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.project = Path(folder.name) / "Big.Creek.prj"
        self.errors = Path(folder.name) / "Big.Creek.p02.data_errors.txt"
        self.ras = Made(10, "Ras.exe")

    def test_errors_in_the_data_end_hec_ras(self):
        # The project has the errors of last week too.
        self.errors.write_text("old")
        native = script([self.ras, Made(11, "RasPlotDriver.exe")])
        watch = native.Watch(self.project, "02")
        for second in range(30):
            watch.look(second)
        self.assertEqual(watch.errors(), "")
        self.errors.write_text("There are no rivers in the geometry data.\n")
        watch.look(30)
        self.assertFalse(self.ras.ended, "it can still be writing")
        watch.look(40)
        self.assertTrue(self.ras.ended)
        self.assertTrue(watch.stopped)
        self.assertIn("no rivers", watch.errors())

    def test_errors_do_not_end_a_calculation_that_goes_on(self):
        solver = Made(12, "RasUnsteady64.exe")
        native = script([self.ras, solver])
        watch = native.Watch(self.project, "02")
        self.errors.write_text("only a warning")
        for second in range(60):
            watch.look(second)
        self.assertFalse(self.ras.ended or watch.stopped)

    def test_nothing_moving_is_said_once_and_so_is_its_end(self):
        solver = Made(12, "RasUnsteady.exe", 100.0)
        processes = [self.ras, solver]
        native = script(processes)
        watch = native.Watch(self.project, "02", quiet=60)
        for second in range(0, 50, 10):
            watch.look(second)
            solver.seconds += 9
        self.assertEqual(native.told, [])
        # A program that ends takes its seconds with it. That is no standstill, and no progress.
        solver.ended = True
        for second in range(50, 200, 10):
            self.ras.seconds += 0.01
            watch.look(second)
        self.assertEqual([list(t) for t in native.told], [["quiet"]])
        self.assertRegex(native.told[0]["quiet"], r"^\d\d:\d\d$")
        self.ras.seconds += 5
        watch.look(200)
        self.assertEqual(native.told[1:], [{"moving": True}])

    def test_what_hec_ras_uses_while_it_waits_is_no_progress(self):
        for share, told in [(0.0014, ["quiet"]), (0.05, [])]:
            ras = Made(10, "Ras.exe")
            native = script([ras])
            watch = native.Watch(self.project, "02")
            for second in range(0, 4 * 3600, 20):
                ras.seconds = share * second
                watch.look(second)
            self.assertEqual([k for t in native.told for k in t], told)

    def test_a_message_box_is_answered_and_remembered_once(self):
        native = script([self.ras])
        clicked = []
        native.click = clicked.append
        box = (77, "RAS: Overwrite the results?", {"no": 1, "yes": 2})
        native.boxes = lambda pids: [box] if pids == {10} else []
        watch = native.Watch(self.project, "02")
        watch.look(0)
        watch.look(1)
        self.assertEqual(clicked, [2, 2])
        self.assertEqual(watch.messages, ["RAS: Overwrite the results? (answered with yes)"])
        for buttons, wanted in [
            ({"ok": 1, "cancel": 2}, "ok"),
            ({"abort": 1, "retry": 2, "ignore": 3}, "abort"),
            ({"open": 1, "cancel": 2}, "cancel"),
            ({"what": 1}, None),
        ]:
            self.assertEqual(native.answer("RAS: x", buttons), wanted)
        examples = "Do you want to install the example projects for HEC-RAS?"
        self.assertEqual(native.answer(examples, {"yes": 1, "no": 2}), "no")

    def test_the_geometry_is_found_whatever_the_letters(self):
        plan = self.project.with_name("Big.Creek.p02")
        for line in ["Geom File=g07", "GEOM FILE= G07 "]:
            plan.write_text(f"Plan Title=T\n{line}\nFlow File=u01\n")
            files = script([]).solver_files(self.project, "02")
            names = ["Big.Creek.p02.tmp.hdf", "Big.Creek.b02", "Big.Creek.x07"]
            self.assertEqual([f.name for f in files], names)


class Working(unittest.TestCase):
    """The whole script, with a RAS Commander that does what a test says."""

    def ended(self, task, computes):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        project = Path(folder.name) / "M.prj"
        project.with_suffix(".p02").write_text("Geom File=g01\n")
        ras = types.ModuleType("ras_commander")
        ras.RasPrj = object
        ras.init_ras_project = lambda *_, **__: None
        run = lambda *_, **__: computes(project.with_suffix(".p02.data_errors.txt"))
        ras.RasCmdr = types.SimpleNamespace(compute_plan=run)
        ras.RasPreprocess = types.SimpleNamespace(preprocess_plan=run)
        native = script([])
        with mock.patch.dict(sys.modules, {"ras_commander": ras}), mock.patch("sys.stdin"):
            native.work(str(project), "Ras.exe", task, ["02"])
        self.assertEqual(native.told[0], {"started": "02"})
        return native.told[1]

    def test_hec_ras_that_ends_by_itself_says_what_is_wrong_too(self):
        def fails(errors):
            errors.write_text("River: White needs a upstream boundary condition.\n")
            return False

        for task in ["prepare", "compute"]:
            self.assertIn("White needs a upstream", self.ended(task, fails)["error"])
        self.assertEqual(
            self.ended("compute", lambda _: False)["error"], "HEC-RAS did not finish the plan"
        )

    def test_a_plan_that_was_computed_has_no_error(self):
        def computes(errors):
            errors.write_text("a note")
            return True

        self.assertIsNone(self.ended("compute", computes)["error"])


if __name__ == "__main__":
    unittest.main()

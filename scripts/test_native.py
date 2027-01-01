"""The part of native.py that looks after HEC-RAS, with made-up processes and a made-up clock."""

import contextlib
import functools
import importlib.util
import io
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import types
import unittest
from pathlib import Path
from unittest import mock

# Nothing is left beside the script, which the program is built from.
sys.dont_write_bytecode = True
SCRIPT = Path(__file__).parents[1] / "crates/core/src/native.py"


# What the window of the computations of versions 6.6 and 7.0.2 shows for the example Muncie.
BEGIN = """Plan: 'Writing Results to DSS' (Muncie.p04)
Simulation started at: 30Dec2026 12:47:06 PM

Writing Plan GIS Data...
Completed Writing Plan GIS Data
Writing Geometry...
  Terrain"""
MIDDLE = """
Completed Writing Geometry
Writing Event Conditions ...
Completed Writing Event Condition Data

Geometric Preprocessor HEC-RAS 7.0.2 October 2026
Finished Processing Geometry"""
COMPUTE = """

Performing Unsteady Flow Simulation  HEC-RAS 7.0.2 October 2026
""" + "02JAN1900 00:10:00\tCell 12\t0.01\n" * 9000
DONE = """
Writing Results to DSS
Finished Unsteady Flow Simulation
Reading Unsteady Data for Post Process...
Running Post Processor  HEC-RAS 7.0.2 October 2026"""
# The boxes of the run, 3 hours and 20 minutes after its start.
MUNCIE = ["2", "Unsteady Flow Computations", "0", "03:20:50", "02JAN1900", "3.3472", ".1309028"]


def window(messages, boxes, frame="Unsteady Flow Simulation"):
    """All its texts in their order, each with its kind."""
    frames = [
        ("Unsteady Post Processor", ["txtPostProcProg"]),
        ("Write Geometry Information", ["100", "COMPLETE", "Breach at 02JAN1900 02:56:00"]),
        ("Geometry Processor", ["1.000000", "Muncie", "237.6455", "Cross Section", "White", "1", "1"]),
        (frame, boxes),
        ("Steady Flow Simulation", ["txtSnetSim", "txtSnetPF"]),
    ]
    shown = [("ThunderRT6CommandButton", "Make Snapshot of Results (0-13%)")]
    for name, inside in frames:
        shown += [("ThunderRT6Frame", name), *(("ThunderRT6TextBox", box) for box in inside)]
        if name == "Write Geometry Information":
            shown += [("ThunderRT6Frame", "Computation Messages"), ("RichTextWndClass", messages)]
    return [*shown, ("ThunderRT6CommandButton", "Stop")]


class Gone(Exception):
    pass


class Made:
    """A process that has a name, has used some seconds of the processor and has read and written."""

    def __init__(self, pid, name, seconds=0.0):
        self.pid, self._name, self.seconds, self.ended = pid, name, seconds, False
        self.files = 0

    def name(self):
        if self.ended:
            raise Gone
        return self._name

    def cpu_times(self):
        return types.SimpleNamespace(user=self.seconds, system=0.0)

    def is_running(self):
        return not self.ended

    def io_counters(self):
        return types.SimpleNamespace(read_count=self.files, write_count=0)

    def kill(self):
        self.ended = True


def script(processes):
    """native.py, without the packages it needs."""
    psutil = types.ModuleType("psutil")
    psutil.Error = Exception
    psutil.NoSuchProcess = Gone
    alive = lambda recursive: [p for p in processes if not p.ended]
    psutil.Process = lambda: types.SimpleNamespace(children=alive)
    spec = importlib.util.spec_from_file_location("native", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    with mock.patch.dict(sys.modules, {"psutil": psutil}):
        spec.loader.exec_module(module)
    # As HEC-RAS shows itself while it waits. Those with words are message boxes.
    module.shown = [(1, "ThunderRT6Main", 10)]
    module.really_windows = module.windows
    module.windows = lambda pids: [w for w in module.shown if w[2] in pids]
    module.text = lambda window: "HEC-RAS Computations"
    module.really_fields = module.fields
    module.fields = lambda window, done: []
    module.owner = lambda window: {w: pid for w, _, pid in module.shown}.get(window)
    module.told = []
    module.now = lambda: 7
    module.really_say = module.say
    module.say = lambda **what: module.told.append(what)
    return module


class KeepMesh(unittest.TestCase):
    def test_versions_before_asking(self):
        import importlib.metadata as metadata
        import runpy
        for version, shapely, issue in [
            ("0.131.0.dev3", "2.0.0", ""),
            ("0.131.0rc1", "2.0.0", ""),
            ("0.130.0.post1", "2.0.0", ""),
            ("0.130.0rc1", "2.0.0", "RAS Commander 0.130.0"),
            ("0.130.0", "2.0.0", ""),
            (None, "2.0.0", "version could not be read"),
            ("no metadata", "2.0.0", "version could not be read"),
            ("0.130.0", "broken", "version could not be read"),
            ("0.129.1", "2.1.0", "RAS Commander 0.130.0"),
            ("0.130.0", "1.8.4", "Shapely 2"),
            ("0.130.0", None, "not installed"),
        ]:
            def installed(name):
                if name == "ras-commander":
                    if version == "no metadata":
                        raise metadata.PackageNotFoundError(name)
                    return version
                if shapely == "broken":
                    raise OSError("bad metadata")
                if shapely:
                    return shapely
                raise metadata.PackageNotFoundError(name)

            with mock.patch.object(metadata, "version", installed), mock.patch.object(
                    importlib.util, "find_spec", return_value=True), contextlib.redirect_stdout(io.StringIO()) as out:
                runpy.run_path(str(SCRIPT.with_name("python_check.py")))
            self.assertIn("RAS_COMMANDER_FOUND", out.getvalue())
            if issue:
                self.assertIn(issue, out.getvalue())
                if "version" not in issue:
                    self.assertIn(version if issue.startswith("RAS") else shapely or "not installed", out.getvalue())
            else:
                self.assertEqual("RAS_COMMANDER_FOUND", out.getvalue().strip())

    def run_job(self, task, keep, refuse=False, number="03", written=True):
        native = script([])
        calls = []
        ras = types.ModuleType("ras_commander")
        ras.__version__ = "0.130.0"
        ras.RasPrj = object
        ras.init_ras_project = lambda *_, **__: calls.append("read") or ras
        native.end_at_solver = lambda *_: None

        def launch(plan, **_):
            calls.append("launch " + plan)
            if task == "geometry" and written:
                project.with_suffix(".g03.hdf").write_bytes(b"new tables" + plan.encode())
            return True

        def lock(path):
            self.assertEqual(path, project.with_suffix(".g03"))
            calls.append("lock")
            if refuse == "missing":
                raise FileNotFoundError("Missing geometry HDF")
            if refuse:
                raise ValueError("Cell count differs for Upper")
            project.with_suffix(".g03.hdf").write_bytes(b"locked")

        ras.GeomPreprocessor = types.SimpleNamespace(run_geometry_preprocessor=launch)
        ras.RasCmdr = types.SimpleNamespace(compute_plan=launch)
        ras.RasPreprocess = types.SimpleNamespace(preprocess_plan=launch)
        geom = types.ModuleType("ras_commander.geom")
        geom.GeomStorage = types.SimpleNamespace(lock_2d_mesh=lock)
        modules = {"ras_commander": ras, "ras_commander.geom": geom}
        with tempfile.TemporaryDirectory() as folder, mock.patch.dict(sys.modules, modules):
            project = Path(folder) / "M.prj"
            plans = ["02", "04"]
            for n in plans:
                project.with_suffix(".p" + n).write_text("Geom File=g03\n")
            mesh = {} if keep is None else dict.fromkeys(plans, number if keep else False)
            with mock.patch.dict(os.environ, RCD_MESH=json.dumps(mesh)):
                native.work(str(project), "", task, plans, lambda p: calls.append("wait " + p))
        ended = [m for m in native.told if "ended" in m]
        self.assertEqual([m["ended"] for m in ended], plans)
        return calls, ended

    def test_lock_before_read_and_each_launch_even_with_shared_geometry(self):
        for task in ("geometry", "prepare", "compute"):
            for keep in (False, True):
                with self.subTest(task=task, keep=keep):
                    calls, ended = self.run_job(task, keep)
                    self.assertEqual(calls, (["lock", "read", "launch 02", "wait 02", "lock", "read", "launch 04"]
                                             if keep else ["read", "launch 02", "wait 02", "launch 04"]))
                    for message in ended:
                        self.assertIsNone(message["error"])
                        self.assertIs(message["mesh_kept"], keep)

    def test_lock_refused_never_reads_or_launches(self):
        calls, ended = self.run_job("prepare", True, True)
        self.assertEqual(calls, ["lock", "lock"])
        for message in ended:
            self.assertFalse(message.get("mesh_kept"))
            self.assertIn("The mesh can't be kept: the stored mesh is incomplete or does not match the geometry. "
                          "HEC-RAS was not started.", message["error"])
            self.assertIn("\nWhy?\nCell count differs for Upper", message["error"])
            self.assertIn("Open the geometry in RAS Mapper and save it, or run without keeping the mesh.",
                          message["error"])


    def test_wrong_geometry_or_missing_mesh(self):
        for number in ["", "3", "05", "0X", "03/elsewhere"]:
            with self.subTest(number=number):
                calls, ended = self.run_job("prepare", True, number=number)
                self.assertEqual(calls, [])
                self.assertIn("geometry number", ended[0]["error"])
        calls, ended = self.run_job("compute", True, "missing")
        self.assertEqual(calls, ["lock", "lock"])
        self.assertIn("no stored mesh was found. HEC-RAS was not started.", ended[0]["error"])

    def test_no_area_never_locks(self):
        calls, ended = self.run_job("compute", None)
        self.assertEqual(calls, ["read", "launch 02", "wait 02", "launch 04"])
        self.assertTrue(all(m.get("mesh_kept") is None for m in ended))

    def test_lock_alone_is_not_a_geometry_run(self):
        calls, ended = self.run_job("geometry", True, written=False)
        self.assertEqual(calls.count("lock"), 2)
        for message in ended:
            self.assertEqual("HEC-RAS left M.g03.hdf unchanged.", message["error"])


class Geometry(unittest.TestCase):
    def test_geometry_needs_quoted_paths_before_starting_hec_ras(self):
        native = script([])
        ras = types.ModuleType("ras_commander")
        ras.__version__ = "0.96.2"
        with mock.patch.dict(sys.modules, {"ras_commander": ras}):
            native.work("M.prj", "", "geometry", ["02"], None)
        self.assertIn("needs RAS Commander 0.97.0 or newer, 0.96.2 is installed", native.told[-1]["error"])

    def test_only_geometry_and_all_its_warnings(self):
        native = script([])
        calls = []
        ras = types.ModuleType("ras_commander")
        ras.__version__ = "0.97.0"
        ras.RasPrj = object
        ras.init_ras_project = lambda *_, **__: ras
        ras.RasCmdr = ras.RasPreprocess = None

        def run(plan, ras_object, geometry_only, max_wait, dialog_watchdog=True):
            calls.append((plan, ras_object, geometry_only, max_wait, dialog_watchdog))
            messages = project.with_suffix(".p02.comp_msgs.txt")
            messages.write_text("Warning at station 123")
            project.with_suffix(".p02.data_warnings.txt").write_text("Check mesh 10")
            return types.SimpleNamespace(warnings=["Check face 9"], compute_message_paths=[messages])

        ras.GeomPreprocessor = types.SimpleNamespace(run_geometry_preprocessor=run)
        with tempfile.TemporaryDirectory() as folder:
            project = Path(folder) / "M.prj"
            with mock.patch.dict(sys.modules, {"ras_commander": ras}):
                native.work(str(project), "", "geometry", ["02"], None)
        self.assertEqual(calls, [("02", ras, True, 7 * 86400, False)])
        for line in ("Check face 9", "Warning at station 123", "Check mesh 10"):
            self.assertIn(line, native.told[-1]["messages"])


    def test_geometry_data_error_overrules_success(self):
        native = script([])
        ras = types.ModuleType("ras_commander")
        ras.__version__ = "0.97.0"
        ras.RasPrj = object
        ras.init_ras_project = lambda *_, **__: None
        ras.RasCmdr = ras.RasPreprocess = None
        words = "There are no rivers in the geometry data."

        def run(*_, **__):
            project.with_suffix(".p02.data_errors.txt").write_text(words)
            return True

        ras.GeomPreprocessor = types.SimpleNamespace(run_geometry_preprocessor=run)
        with tempfile.TemporaryDirectory() as folder, mock.patch.dict(sys.modules, {"ras_commander": ras}):
            project = Path(folder) / "M.prj"
            native.work(str(project), "", "geometry", ["02"], None)
        self.assertIn(words, native.told[-1]["error"])
        self.assertNotIn(folder, native.told[-1]["error"])


class Watching(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.project = Path(folder.name) / "Big.Creek.prj"
        self.errors = Path(folder.name) / "Big.Creek.p02.data_errors.txt"
        self.ras = Made(10, "Ras.exe")

    def look(self, watch, looks, meanwhile=lambda look: None):
        for look in range(looks):
            meanwhile(look)
            watch.look()

    def test_errors_in_the_data_end_a_hec_ras_that_waits(self):
        # The project has the errors of last week too.
        self.errors.write_text("old")
        plots = Made(11, "RasPlotDriver.exe")
        native = script([self.ras, plots])
        watch = native.Watch(self.project, "02")

        def waits(_):
            plots.seconds += 0.0014

        self.look(watch, 60, waits)
        self.assertEqual(watch.errors(), "")
        self.errors.write_text("")
        self.look(watch, 60, waits)
        self.errors.write_text("There are no rivers in the geometry data.\n")
        self.look(watch, 30, waits)
        self.assertFalse(watch.stopped, "the time before the errors counted")
        self.look(watch, 1, waits)
        self.assertTrue(self.ras.ended and watch.stopped)
        self.assertFalse(plots.ended, "RAS Commander ends it")
        self.assertIn("no rivers", watch.errors())

    def test_a_hec_ras_that_works_is_never_ended(self):
        # Notes about the data, and then one kind of work at a time, each with hardly any of the rest.
        def computes(ras):
            ras.seconds += 0.02

        def reads(ras):
            ras.files += 1

        for work in [computes, reads]:
            ras = Made(10, "Ras.exe")
            native = script([ras])
            watch = native.Watch(self.project, "02")
            self.errors.write_text(f"only a note {work}")
            # It pauses up to 29 seconds.
            self.look(watch, 200, lambda look: look % 29 or work(ras))
            self.assertFalse(ras.ended or watch.stopped)
        # Windows doesn't say what it does.
        ras = Made(10, "Ras.exe")
        ras.io_counters = mock.Mock(side_effect=PermissionError)
        native = script([ras])
        watch = native.Watch(self.project, "02")
        self.errors.write_text("only a note")
        # All 60 simulated seconds can fit in one tick of the Windows clock.
        with mock.patch.object(time, "monotonic_ns", side_effect=range(60)):
            self.look(watch, 60)
        self.assertFalse(ras.ended or watch.stopped)
        # A program of its own that seems to do nothing is work too.
        solver = Made(12, "RasUnsteady64.exe")
        native = script([self.ras, solver])
        watch = native.Watch(self.project, "02")
        self.errors.write_text("only a warning")
        self.look(watch, 60)
        # When it ends, HEC-RAS goes on with what it left.
        solver.ended = True
        self.look(watch, 20)
        self.assertFalse(self.ras.ended or watch.stopped)
        # So is one that Windows says nothing about, and a window of the computations.
        nameless = Made(13, "")
        nameless.name = mock.Mock(side_effect=PermissionError)
        for processes, window in [([self.ras, nameless], []), ([self.ras], ["ThunderRT6FormDC"])]:
            native = script(processes)
            native.shown += [(2, kind, 10) for kind in window]
            watch = native.Watch(self.project, "02")
            self.errors.write_text(f"only a warning, {window}")
            self.look(watch, 60)
            self.assertFalse(self.ras.ended or watch.stopped)

    def test_nothing_moving_is_said_once_and_so_is_its_end(self):
        solver = Made(12, "RasUnsteady.exe", 100.0)
        native = script([self.ras, solver])
        watch = native.Watch(self.project, "02", quiet=60)

        def computes(_):
            solver.seconds += 9

        self.look(watch, 70, computes)
        self.assertEqual(native.told, [])
        # A program that ends takes its seconds with it. That is no standstill, and no progress.
        solver.ended = True
        self.look(watch, 59)
        self.assertEqual(native.told, [])
        self.look(watch, 1)
        self.assertEqual(len(native.told), 1)
        self.look(watch, 60)
        self.assertEqual([list(t) for t in native.told], [["quiet", "quiet_at"]])
        self.assertIsInstance(native.told[0]["quiet_at"], int)
        self.assertRegex(native.told[0]["quiet"], r"^\d\d:\d\d$")
        self.ras.seconds += 5
        self.look(watch, 1)
        self.assertEqual(native.told[1:], [{"moving": True}])

    def test_slow_work_is_told_from_waiting(self):
        def plots(p):
            p.seconds += 0.0014

        def slow_disk(p):
            p.files += 1

        def few_seconds(p):
            p.seconds += 0.005

        for name, work, every, told in [
            ("RasPlotDriver.exe", plots, 1, ["quiet", "quiet_at"]),
            ("RasUnsteady.exe", slow_disk, 1000, []),
            ("RasUnsteady.exe", few_seconds, 1, []),
        ]:
            helper = Made(12, name)
            native = script([self.ras, helper])
            watch = native.Watch(self.project, "02")
            self.look(watch, 5000, lambda look: look % every or work(helper))
            self.assertEqual([k for t in native.told for k in t], told)

    def test_a_number_that_windows_uses_again_is_another_program(self):
        first = Made(12, "RasGeomPreprocess.exe", 500.0)
        second = Made(12, "RasUnsteady.exe")
        processes = [self.ras, first]
        native = script(processes)
        watch = native.Watch(self.project, "02", quiet=60)
        self.look(watch, 1)
        processes[1] = second

        def computes(_):
            second.seconds += 1.5

        self.look(watch, 200, computes)
        self.assertEqual(native.told, [])

    def test_a_message_box_is_answered_and_remembered_once(self):
        native = script([self.ras])
        clicked = []
        native.click = lambda button, process: process is self.ras and not clicked.append(button)
        native.read = lambda box: ("RAS: Overwrite the results?", {"no": 1, "yes": 2})
        # That of another program that is shown at the same time is none of ours.
        native.shown = [(77, "#32770", 10), (78, "#32770", 99)]
        watch = native.Watch(self.project, "02")
        self.look(watch, 2)
        self.assertEqual(clicked, [2, 2])
        self.assertEqual(watch.messages(), ["RAS: Overwrite the results? (answered with yes)"])
        # It comes back after each answer, as another window.
        for window in range(100, 200):
            native.shown = [(window, "#32770", 10)]
            watch.look()
        self.assertEqual(len(clicked), 20)
        self.assertEqual(
            watch.messages(),
            [
                "RAS: Overwrite the results? (answered with yes; it came 19 times)",
                "RAS: Overwrite the results? (answered with nothing; it came 82 times)",
            ],
        )
        self.assertEqual(native.told, [{"asks": "RAS: Overwrite the results?"}])
        native.shown = []
        watch.look()
        self.assertEqual(native.told[1:], [{"moving": True}])
        # What a box says after the plan has ended belongs to the next one.
        watch = native.Watch(self.project, "02")
        native.shown = [(300, "#32770", 10)]
        watch.done.set()
        self.look(watch, 40)
        self.assertEqual(len(clicked), 20)
        self.assertEqual(len(native.told), 2)
        for buttons, wanted in [
            ({"ok": 1, "cancel": 2}, "ok"),
            ({"abort": 1, "retry": 2, "ignore": 3}, "abort"),
            ({"open": 1, "cancel": 2}, "cancel"),
            ({"what": 1}, None),
        ]:
            self.assertEqual(native.answer("RAS: x", buttons), wanted)
        examples = "Do you want to install the example projects for HEC-RAS?"
        self.assertEqual(native.answer(examples, {"yes": 1, "no": 2}), "no")
        terms = "HEC-RAS: Terms and Conditions for Use"
        self.assertIsNone(native.answer(terms, {"ok": 1, "cancel": 2}))

    def test_a_box_that_stays_is_left_to_the_user(self):
        countdown = (f"RAS: {n} seconds left" for n in range(1000))
        for buttons, pressed, after, read, asks in [
            ({"ok": 1}, 20, 20, lambda: "RAS: x", "RAS: x"),
            ({"what": 1}, 0, 3, lambda: "RAS: x", "RAS: x"),
            ({"ok": 1}, 20, 20, lambda: next(countdown), "RAS: 0 seconds left"),
            ({"ok": 1}, 20, 20, lambda: "", "a message without a text"),
        ]:
            native = script([self.ras])
            native.shown.append((77, "#32770", 10))
            native.read = lambda box: (read(), buttons)
            tries = []
            native.click = lambda button, process: not tries.append(button)
            watch = native.Watch(self.project, "02")
            self.errors.write_text(f"errors {asks} {pressed}")
            self.look(watch, after)
            self.assertEqual(native.told, [])
            self.look(watch, 1)
            self.assertEqual(native.told, [{"asks": asks}])
            self.look(watch, 100)
            self.assertEqual(len(tries), pressed)
            self.assertEqual(native.told, [{"asks": asks}])
            self.assertEqual(watch.messages(), [f"{asks} (answered with nothing)"])
            self.assertFalse(watch.stopped, "it waits for an answer")

    def test_an_answer_starts_the_wait_anew(self):
        native = script([self.ras])
        native.click = lambda *_: True
        # At first it is too busy to say what it asks.
        said = iter([("", {})])
        native.read = lambda box: next(said, ("RAS: Go on?", {"yes": 1}))
        watch = native.Watch(self.project, "02")
        self.errors.write_text("only a warning")
        self.look(watch, 28)
        native.shown.append((77, "#32770", 10))
        self.look(watch, 2)
        del native.shown[1]
        self.look(watch, 25)
        self.assertFalse(watch.stopped)
        self.assertEqual(watch.messages(), ["RAS: Go on? (answered with yes)"])
        self.assertEqual(native.told, [])
        # Windows does not say which windows there are.
        native.shown = []
        self.look(watch, 60)
        self.assertFalse(watch.stopped)

    def test_terms_of_use_are_for_a_person_to_accept(self):
        native = script([self.ras])
        native.shown.append((2, "ThunderRT6FormDC", 10))
        native.text = lambda window: "Terms and Conditions for Use (TCU)"
        native.click = lambda *_: self.fail("accepted")
        watch = native.Watch(self.project, "02")
        self.look(watch, 40)
        self.assertEqual(native.told, [{"asks": "Terms and Conditions for Use (TCU)"}])

    def shows(self, native):
        """Has the window of the computations show these messages and boxes."""
        native.shown.append((2, "ThunderRT6FormDC", 10))
        shows = []
        native.fields = lambda window, done: list(shows)
        watch = native.Watch(self.project, "02")

        def look(messages, *boxes, frame="Unsteady Flow Simulation"):
            shows[:] = window(messages, boxes, frame)
            native.told.clear()
            self.look(watch, 2)
            return native.told

        return look

    def test_the_stage_is_what_hec_ras_shows(self):
        # As versions 6.6 and 7.0.2 write it for the example Muncie.
        native = script([self.ras])
        look = self.shows(native)
        said = lambda stage, moment="", share=None: [
            {"stage": stage, "moment": moment, "share": share, "at": 7}
        ]
        self.assertEqual(look(""), [])
        self.assertEqual(look(BEGIN), said("pre-compute"))
        self.assertEqual(look(BEGIN + MIDDLE), said("geometry"))
        # So many messages come while it computes that the one it began with is long past.
        began, _, goes_on = COMPUTE.partition("Cell")
        self.assertEqual(look(BEGIN + MIDDLE + began), said("computing"))
        text = (BEGIN + MIDDLE + began + "Cell" + goes_on).replace("\n", "\r\n")
        self.assertEqual(look(text), [])
        self.assertEqual(look(text, *MUNCIE), said("computing", "02JAN1900 03:20:50", 0.1309028))
        self.assertEqual(look(text, *MUNCIE), [], "said twice")
        # More messages than are read, and nobody knows what the last ones are.
        many = BEGIN + "x" * native.MESSAGES
        later = ["3", MUNCIE[1], "0", "03:35:20", "02JAN1900", "3.5888", ".1410"]
        self.assertEqual(look(many, *later), said("computing", "02JAN1900 03:35:20", 0.141))
        self.assertEqual(look(text + DONE, *MUNCIE), said("writing"))
        # Another window has no such texts.
        native.text = lambda window: "Unsteady Flow Analysis"
        self.assertEqual(look(text, *MUNCIE), [])

    def test_what_hec_ras_has_computed_is_read_or_left_out(self):
        native = script([self.ras])
        at = lambda *changes, **more: native.simulation(
            window("", [dict(changes).get(i, box) for i, box in enumerate(MUNCIE)], **more)
        )
        moment, share = "02JAN1900 03:20:50", 0.1309028
        self.assertEqual(at(), (moment, share))
        self.assertEqual(at((3, "24:00:00")), ("02JAN1900 24:00:00", share))
        self.assertEqual(at((6, "9.722223E-03")), (moment, 0.009722223))
        self.assertEqual(at((6, " 1")), (moment, 1))
        # Empty, as they are named in the program, or of another kind: then nobody knows what the others
        # are either.
        nothing = ("", None)
        for i, boxes in {
            0: ["", "txtRun", "-2"],
            1: ["", "2"],
            2: ["", "txtIteration", "1 of 2"],
            3: ["", "0320", "3:20", "02JAN1900"],
            4: ["", "txtDate", "1/2/1900", "2JAN1900", "03:20:50"],
            5: ["", "txtHours", "nan", "-3.3472", "3,3472"],
            6: ["", "txtSnetPF", "nan", "inf", "-.1", "1.01", ",1309028", "13 %"],
        }.items():
            for box in boxes:
                self.assertEqual(at((i, box)), nothing, (i, box))
        # Empty ones can be among them, but must not stand for one of them.
        for boxes in [["", *MUNCIE], [*MUNCIE[:3], "", " ", *MUNCIE[3:]], [*MUNCIE, ""]]:
            self.assertEqual(native.simulation(window("", boxes)), (moment, share), boxes)
        # The hours are no share.
        shifted = ["", "2", "Unsteady Flow Computations", "0", "00:30:00", "02JAN1900", "0.5"]
        for boxes in [["", *MUNCIE[:6], ""], [*MUNCIE[:4], "", "", *MUNCIE[5:]], shifted]:
            self.assertEqual(native.simulation(window("", boxes)), nothing, boxes)
        # Not that frame, and not those boxes.
        self.assertEqual(at(frame="Unsteady Flow"), nothing)
        for boxes in [[], MUNCIE[1:], [*MUNCIE, "1"]]:
            self.assertEqual(native.simulation(window("", boxes)), nothing)

    def test_the_share_never_goes_back(self):
        look = self.shows(script([self.ras]))
        shares = []
        for share in [".1309028", ".1410", ".1309028", "0", ".1410", ".1510417"]:
            told = look(COMPUTE[:80], *MUNCIE[:6], share)
            shares += [t["share"] for t in told]
        self.assertEqual(shares, [0.1309028, 0.141, None, 0.141, 0.1510417])

    def test_a_change_of_other_numbers_is_said_now_and_then(self):
        native = script([self.ras])
        look = self.shows(native)
        clock = [1000]
        native.time = types.SimpleNamespace(monotonic=lambda: clock[0], strftime=time.strftime)
        # The geometry takes long, and only its messages go on.
        said = []
        for look_ in range(150):
            clock[0] += 1
            said += [look_ for _ in look(BEGIN + MIDDLE + "\n  cell" * (look_ // 2))]
        self.assertEqual(said, [0, 60, 120])
        # Nothing at all changes. The last change is still to be said.
        said = []
        for look_ in range(150):
            clock[0] += 1
            said += [look_ for _ in look(BEGIN + MIDDLE + "\n  cell" * 74)]
        self.assertEqual(said, [30])

    def test_the_silence_begins_with_the_last_change(self):
        for then in ["is read", "does not answer", "is gone", "goes while it is read"]:
            with self.subTest(f"the window {then}"):
                native = script([self.ras])
                look = self.shows(native)
                clock = [0]
                native.time = types.SimpleNamespace(
                    monotonic=lambda: clock[0], strftime=time.strftime
                )
                native.now = lambda: clock[0]
                read, there = native.fields, native.shown[:]
                said = []
                for clock[0] in [*range(70), 301]:
                    if clock[0] == 56 and then == "does not answer":
                        native.fields = lambda *_: None
                    if clock[0] == 56 and then == "is gone":
                        native.shown.pop()
                    if clock[0] == 56 and then == "goes while it is read":
                        native.fields = lambda *_: []
                    last = look(BEGIN + MIDDLE + "\n  cell" * (clock[0] >= 55))
                    said += [(clock[0], told["at"]) for told in last]
                # Five minutes after the last of these the program says that nothing changes, so not
                # before 355.
                self.assertEqual(said, [(0, 0), (60, 55)])
                # Nor is it said again once the window can be read again.
                native.fields, native.shown[:] = read, there
                self.assertEqual(look(BEGIN + MIDDLE + "\n  cell"), [])

    def test_a_question_is_answered_and_said_before_the_stage(self):
        native = script([self.ras])
        look = self.shows(native)
        native.shown.append((77, "#32770", 10))
        order = []
        native.read = lambda box: order.append("box") or ("RAS: Which one?", {})
        fields = native.fields
        native.fields = lambda *what: order.append("fields") or fields(*what)
        look(BEGIN)
        self.assertEqual(order, ["box", "fields"] * 2)
        look(BEGIN)
        self.assertEqual(native.told, [{"asks": "RAS: Which one?"}])
        # It goes on beside the question, which is still there.
        self.assertEqual([t["stage"] for t in look(BEGIN + MIDDLE)], ["geometry"])

    def test_a_look_at_the_window_takes_a_second_at_most(self):
        native = script([self.ras])
        clock, asked, done = [0.0], [], threading.Event()
        native.time = types.SimpleNamespace(monotonic=lambda: clock[0])

        def children(window, function, _):
            # As Windows does it.
            for child in range(41):
                if not function(child, None):
                    break

        def send(child, _message, _size, words, _flags, ms, _result):
            asked.append(ms)
            takes = times(child)
            # Windows knows that it hangs, and doesn't wait.
            if takes is None:
                return 0
            clock[0] += min(takes, ms / 1000)
            words.value = f"text {child}"
            return int(takes <= ms / 1000)

        native.user32 = lambda: types.SimpleNamespace(
            each=lambda function: function, EnumChildWindows=children, SendMessageTimeoutW=send
        )
        native.kind = lambda child: "ThunderRT6TextBox"
        look = lambda: native.really_fields(2, done)
        times = lambda child: 0.01
        self.assertEqual(look()[40], ("ThunderRT6TextBox", "text 40"))
        for slow, answers in [
            # It hangs, from the start or from one on, or is only slow.
            (lambda child: None, 1),
            (lambda child: 99, 1),
            (lambda child: 99 if child == 7 else 0.01, 8),
            (lambda child: 0.12, 8),
        ]:
            clock[0], times = 0.0, slow
            asked.clear()
            self.assertIsNone(look())
            # The rest of the second is for what is done with the texts.
            self.assertLessEqual(clock[0], 0.901)
            self.assertEqual(len(asked), answers)
        # Nor does the end of a plan wait for it.
        asked.clear()
        done.set()
        self.assertIsNone(look())
        self.assertEqual(asked, [])
        # What was known before stays.
        native = script([self.ras])
        look = self.shows(native)
        look(COMPUTE[:80], *MUNCIE)
        native.fields = lambda *_: None
        self.assertEqual(look(""), [])

    def test_of_many_messages_only_the_last_are_looked_at(self):
        native = script([self.ras])

        class Many(str):
            def splitlines(self, keepends=False):
                raise AssertionError("all of it")

        line = "02JAN1900 00:10:00\tCell 12\t0.01\r\n"
        many = Many(line * (native.MESSAGES // len(line) - 1))
        stage = lambda words: native.stage([("RichTextWndClass", words)], "computing")
        self.assertEqual(stage(many), "computing")
        done = "\r\nFinished Unsteady Flow Simulation\r\n" + line * 500
        self.assertEqual(stage(Many(many[20_000:] + done)), "writing")
        # Where it is cut, a line can look like the beginning of another one.
        for name, _ in native.STAGES:
            cut = "Not " + name + "\n"
            words = cut + "x" * (native.LAST - len(name) - 1)
            self.assertEqual(stage(words), "computing", name)

    def test_nothing_is_said_of_a_plan_that_ended_meanwhile(self):
        for part in ["fields", "stage", "simulation"]:
            native = script([self.ras])
            native.fields = lambda *_: window(COMPUTE[:80], MUNCIE)
            watch = native.Watch(self.project, "02")
            really = getattr(native, part)
            setattr(native, part, lambda *what: watch.done.set() or really(*what))
            watch.observe()
            self.assertTrue(watch.done.is_set())
            self.assertEqual(native.told, [], part)

    def test_no_window_of_another_program_is_read(self):
        # The program ended while the windows were listed, and another one has its number now.
        native = script([self.ras])
        native.shown.append((77, "#32770", 10))
        native.text = native.read = lambda window: self.fail("read")
        self.ras.is_running = lambda: False
        watch = native.Watch(self.project, "02")
        watch.look()
        self.assertEqual(watch.messages(), [])

    def test_only_a_button_of_a_running_program_of_ours_is_pressed(self):
        native = script([self.ras])
        pressed = []
        user = types.SimpleNamespace(PostMessageW=lambda *what: not pressed.append(what[0]))
        native.user32 = lambda: user
        for of, ended, wanted in [(10, False, True), (99, False, False), (10, True, False)]:
            native.owner = lambda button: of
            self.ras.ended = ended
            self.assertEqual(native.click(5, self.ras), wanted)
        self.assertEqual(pressed, [5])

    def test_only_what_a_person_could_press_is_a_button(self):
        native = script([self.ras])
        children = {1: "&Yes", 2: "OK", 3: "Cancel", 4: "Go on?"}
        user = types.SimpleNamespace(
            each=lambda function: function,
            EnumChildWindows=lambda box, function, _: [function(c, None) for c in children],
            IsWindowVisible=lambda child: child != 2,
            IsWindowEnabled=lambda child: child != 3,
        )
        native.user32 = lambda: user
        native.kind = lambda child: "Static" if child == 4 else "Button"
        native.text = lambda window: children.get(window, "RAS")
        self.assertEqual(native.read(77), ("RAS: Go on?", {"yes": 1}))

    def test_some_of_the_windows_are_not_taken_for_all(self):
        native = script([self.ras])
        for all_of_them, wanted in [(1, [(5, "ThunderRT6Main", 10)]), (0, [])]:

            def tops(function, _):
                for window in (5, 6, 7):
                    function(window, None)
                return all_of_them

            user = types.SimpleNamespace(
                each=lambda function: function,
                EnumWindows=tops,
                IsWindowVisible=lambda window: window != 6,
            )
            native.user32 = lambda: user
            native.owner = lambda window: 99 if window == 7 else 10
            native.kind = lambda window: "ThunderRT6Main"
            self.assertEqual(native.really_windows({10}), wanted)

    def test_nothing_goes_on_after_the_plan(self):
        native = script([self.ras])
        native.shown.append((77, "#32770", 10))
        native.click = lambda *_: True
        reads, go_on = threading.Event(), threading.Event()

        def slowly(box):
            reads.set()
            go_on.wait(5)
            return "RAS: Real warning", {"ok": 1}

        native.read = slowly
        with native.Watch(self.project, "02") as watch:
            self.assertTrue(reads.wait(5))
            threading.Timer(0.2, go_on.set).start()
        self.assertFalse(watch.thread.is_alive())
        self.assertEqual(watch.messages(), ["RAS: Real warning (answered with nothing)"])

    def test_the_solver_is_ended_once_its_files_are_at_rest(self):
        files = [self.project.with_suffix(e) for e in (".p02.tmp.hdf", ".b02", ".x01")]
        for f in files:
            f.write_text("x")
        nameless = Made(13, "")
        nameless.name = mock.Mock(side_effect=PermissionError)
        writes = lambda: files[1].write_text(files[1].read_text() + "x")
        for other, meanwhile, wanted in [
            (Made(13, "cmd.exe"), lambda: None, True),
            (Made(13, "cmd.exe"), writes, False),
            (Made(13, "RasProcess.exe"), lambda: None, False),
            (nameless, lambda: None, False),
        ]:
            ras, solver = Made(10, "Ras.exe"), Made(12, "RasUnsteady.exe")
            native = script([ras, solver, other])
            clock = iter(range(1000))
            native.time = types.SimpleNamespace(monotonic=lambda: next(clock))
            looks = iter([False] * 9)
            wait = lambda _: (meanwhile(), next(looks, True))[1]
            native.end_at_solver(types.SimpleNamespace(wait=wait), files)
            self.assertEqual((ras.ended, solver.ended, other.ended), (wanted, wanted, False))

    def test_what_is_said_can_be_read(self):
        native = script([])
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            print("something else that has not ended its line", end="")
            native.really_say(messages=["Größe \ud83d"], error=None)
        line = out.getvalue().splitlines()[1].removeprefix("RAS-GUI ")
        self.assertEqual(json.loads(line), {"messages": ["Größe ?"], "error": None})

    def test_errors_that_cannot_be_read_do_not_stop_the_rest(self):
        watch = script([]).Watch(self.project, "02")
        self.errors.write_text("x")
        with mock.patch.object(Path, "read_text", side_effect=PermissionError(13, "in use")):
            self.assertIn("Big.Creek.p02.data_errors.txt, which could not be read", watch.errors())

    def test_the_geometry_is_found_whatever_the_letters(self):
        plan = self.project.with_name("Big.Creek.p02")
        for line in ["Geom File=g07", "GEOM FILE= G07 "]:
            plan.write_text(f"Plan Title=T\n{line}\nFlow File=u01\n")
            files = script([]).solver_files(self.project, "02")
            names = ["Big.Creek.p02.tmp.hdf", "Big.Creek.b02", "Big.Creek.x07"]
            self.assertEqual([f.name for f in files], names)


class Working(unittest.TestCase):
    """The whole script, with a RAS Commander that does what a test says."""

    def ended(self, task, computes, processes=()):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        project = Path(folder.name) / "M.prj"
        project.with_suffix(".p02").write_text("Geom File=g01\n")
        ras = types.ModuleType("ras_commander")
        ras.__version__ = "0.97.0"
        ras.RasPrj = object
        ras.init_ras_project = lambda *_, **__: None

        def run(*_, dialog_watchdog=True, **__):
            self.assertFalse(dialog_watchdog, "two would answer the message boxes")
            return computes(project.with_suffix(".p02.data_errors.txt"))

        ras.RasCmdr = types.SimpleNamespace(compute_plan=run)
        ras.RasPreprocess = types.SimpleNamespace(preprocess_plan=run)
        native = script(processes)
        slow = []

        def end_at_solver(done, _):
            done.wait(5)
            time.sleep(0.1)
            slow.append("ended")

        native.end_at_solver = end_at_solver
        with mock.patch.dict(sys.modules, {"ras_commander": ras}):
            native.work(str(project), "Ras.exe", task, ["02"], self.fail)
        self.assertEqual(slow, ["ended"] if task == "prepare" else [])
        self.assertEqual(native.told[0], {"started": "02", "at": 7})
        self.assertEqual(native.told[1]["at"], 7)
        return native.told[1]

    def test_hec_ras_that_ends_by_itself_says_what_is_wrong_too(self):
        def fails(errors):
            errors.write_text("River: White needs a upstream boundary condition.\n")
            return False

        for task in ["prepare", "compute"]:
            error = self.ended(task, fails)["error"]
            self.assertEqual(
                error,
                "HEC-RAS did not finish the plan:\n"
                "River: White needs a upstream boundary condition.",
            )
        self.assertEqual(
            self.ended("compute", lambda _: False)["error"], "HEC-RAS did not finish the plan"
        )

    def test_a_hec_ras_that_was_lost_is_ended_before_the_next_plan(self):
        def loses_it(_):
            raise OSError("lost")

        ras, console = Made(10, "Ras.exe"), Made(11, "conhost.exe")
        self.assertEqual(self.ended("compute", loses_it, [ras, console])["error"], "OSError: lost")
        self.assertEqual((ras.ended, console.ended), (True, False))

    def test_a_plan_that_was_computed_has_no_error(self):
        def computes(errors):
            errors.write_text("a note")
            return True

        self.assertIsNone(self.ended("compute", computes)["error"])

    def two_plans(self, meanwhile):
        """What was told when the script did plans 02 and 03, and how often it slept between them.
        `meanwhile` does something in each sleep with the folder of the script and that of the model."""
        ras = types.ModuleType("ras_commander")
        ras.__version__ = "0.97.0"
        ras.RasPrj = object
        ras.init_ras_project = lambda *_, **__: None
        ras.RasPreprocess = None
        native = script([])
        ras.RasCmdr = types.SimpleNamespace(compute_plan=lambda plan, **_: True)
        sleeps = []
        with tempfile.TemporaryDirectory() as folder:
            here, model = Path(folder) / "note", Path(folder) / "model"
            here.mkdir()
            model.mkdir()
            native.__file__ = str(here / "run.py")
            Path(native.__file__).touch()

            def sleep(_):
                sleeps.append(1)
                self.assertLess(len(sleeps), 99_999)
                meanwhile(len(sleeps), here, model)

            native.time = types.SimpleNamespace(sleep=sleep, strftime=time.strftime)
            wait = functools.partial(native.wait_until_taken, str(model))
            with mock.patch.dict(sys.modules, {"ras_commander": ras}):
                native.work(str(Path(folder) / "copy/M.prj"), "", "compute", ["02", "03"], wait)
        started = [t["started"] for t in native.told if "started" in t]
        return started, len(sleeps)

    def test_the_next_plan_waits_until_the_results_are_taken(self):
        def taken(sleeps, here, _):
            if sleeps == 3:
                (here / "02.taken").touch()

        # Nobody has to be there after the last one.
        self.assertEqual(self.two_plans(taken), (["02", "03"], 3))

    def test_it_does_not_wait_for_ever_for_a_window(self):
        def nothing(*_):
            pass

        def no_note(sleeps, here, _):
            if sleeps == 3:
                (here / "run.py").unlink()

        def no_model(sleeps, _, model):
            if sleeps == 3:
                model.rmdir()

        for meanwhile, wanted in [(nothing, 18_000), (no_note, 3), (no_model, 3)]:
            looks = []
            with self.assertRaises(SystemExit, msg=meanwhile.__name__) as end:
                self.two_plans(lambda n, *folders: looks.append(n) or meanwhile(n, *folders))
            # Which is no failure.
            self.assertIsNone(end.exception.code)
            self.assertEqual(len(looks), wanted, meanwhile.__name__)


@unittest.skipUnless(sys.platform == "win32", "HEC-RAS runs on Windows")
class Together(unittest.TestCase):
    def test_what_the_script_started_ends_with_it(self):
        # As RAS Commander starts HEC-RAS: through a shell.
        starts = """
import runpy, subprocess, sys, time, types
sys.modules["psutil"] = types.ModuleType("psutil")
runpy.run_path(sys.argv[1])["hold_together"]()
wait = f'"{sys.executable}" -c "print(1, flush=True); import time; time.sleep(60)"'
subprocess.Popen(wait, shell=True)
time.sleep(60)
"""
        command = [sys.executable, "-B", "-c", starts, str(SCRIPT)]
        with subprocess.Popen(command, stdout=subprocess.PIPE) as process:
            self.assertEqual(process.stdout.readline().strip(), b"1")
            began = time.monotonic()
            process.kill()
            # The end comes when nobody has it open any more.
            self.assertEqual(process.stdout.read(), b"")
            self.assertLess(time.monotonic() - began, 20)


if __name__ == "__main__":
    unittest.main()

"""The part of native.py that looks after HEC-RAS, with made-up processes and a made-up clock."""

import contextlib
import functools
import importlib.util
import io
import json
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
    module.owner = lambda window: {w: pid for w, _, pid in module.shown}.get(window)
    module.told = []
    module.now = lambda: 7
    module.really_say = module.say
    module.say = lambda **what: module.told.append(what)
    return module


class Geometry(unittest.TestCase):
    def test_only_geometry_and_all_its_warnings(self):
        native = script([])
        calls = []
        ras = types.ModuleType("ras_commander")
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


    def test_prepare_keeps_only_proven_geometry_and_never_accepts_a_missing_file(self):
        native = script([])
        calls = []
        ras = types.ModuleType("ras_commander")
        ras.RasPrj = object
        ras.init_ras_project = lambda *_, **__: None
        ras.RasCmdr = None
        words = "Geometry preprocessor output file was not found. M.X02 Do you wish to run the preprocessor and continue?"
        native.end_at_solver = lambda *_: None

        def run(plan, clear_existing=True, **_):
            calls.append((plan, clear_existing, file.read_bytes(), file.stat().st_mtime_ns))
            return True

        ras.RasPreprocess = types.SimpleNamespace(preprocess_plan=run)
        with tempfile.TemporaryDirectory() as folder, mock.patch.dict(sys.modules, {"ras_commander": ras}):
            project = Path(folder) / "M.prj"
            file = project.with_suffix(".p04")
            stale = [project.with_suffix(s) for s in (".b04", ".bco04", ".p04.tmp.hdf")]
            for old in stale:
                old.write_bytes(b"old")
            x = project.with_suffix(".x02")
            x.write_bytes(b"fresh")
            body = b"Geom File=g02\r\nTitle=\xe9\r\nRun HTab="
            file.write_bytes(body + b"-1 \r\n")
            date = file.stat().st_mtime_ns
            native.work(str(project), "", "prepare", ["+04"], None)
            self.assertEqual(calls, [("04", False, body + b" 0 \r\n", date)])
            self.assertEqual(x.read_bytes(), b"fresh")
            self.assertFalse(any(old.exists() for old in stale))
            # Taking the first plan's outputs removes .x## from the working copy.
            project.with_suffix(".p07").write_bytes(file.read_bytes())
            native.work(str(project), "", "prepare", ["+04", "+07"], lambda _: x.unlink())
            self.assertEqual(x.read_bytes(), b"fresh")
            with mock.patch.object(native.Watch, "messages", return_value=[words]):
                native.work(str(project), "", "prepare", ["04"], None)
            self.assertEqual(calls[-1][:2], ("04", True))
            self.assertIn(b"Run HTab=-1", calls[-1][2])
            self.assertIn(words, native.told[-1]["error"])
            self.assertEqual(native.answer(words, {"yes": 1, "no": 2}), "no")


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
        self.assertEqual([list(t) for t in native.told], [["quiet"]])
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
            ("RasPlotDriver.exe", plots, 1, ["quiet"]),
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

"""Has HEC-RAS prepare or compute plans, through RAS Commander: run.py <prj> <Ras.exe> <task> <plan>..."""
import ctypes
import functools
import inspect
import json
import re
import sys
import threading
import time
from pathlib import Path

import psutil

# After so many looks without any progress, about one a second, the window says so. Some models take
# hours, but they move.
QUIET = 20 * 60
NO_TEXT = "a message without a text"

# The window in which HEC-RAS 6.6 and 7.0.2 show what they compute. They leave no file with it while they
# run.
COMPUTING = "HEC-RAS Computations"
# How the lines in it begin that come with a new part of the work.
STAGES = [
    ("Writing Plan GIS Data", "pre-compute"),
    ("Writing Geometry", "pre-compute"),
    ("Writing Event Conditions", "pre-compute"),
    ("Geometric Preprocessor", "geometry"),
    ("Performing Unsteady Flow Simulation", "computing"),
    ("Writing Results to DSS", "writing"),
    ("Finished Unsteady Flow Simulation", "writing"),
]


def say(**what):
    # A text that was cut can end with half a character, which nobody could read.
    line = json.dumps(what, ensure_ascii=False).encode("utf-8", "replace").decode()
    # In one piece and on a line of its own, whatever else is printed at the same time.
    sys.stdout.write(f"\nRAS-GUI {line}\n")
    sys.stdout.flush()


def started():
    """The programs that run for this script, with their names in small letters. One that Windows says
    nothing about has an empty name."""
    found = []
    for p in psutil.Process().children(recursive=True):
        try:
            found.append((p, p.name().lower()))
        except psutil.NoSuchProcess:
            pass
        except psutil.Error:
            found.append((p, ""))
    return found


def solver_files(project, plan):
    """What the solver reads for a plan: the HDF, which it goes on writing to, and two it only reads."""
    text = project.with_suffix(f".p{plan}").read_text(errors="replace")
    lines = (l.partition("=") for l in text.splitlines())
    geometry = next(v.strip()[1:] for k, _, v in lines if k.strip().lower() == "geom file")
    return [project.with_suffix(f".{e}") for e in (f"p{plan}.tmp.hdf", f"b{plan}", f"x{geometry}")]


def written(files):
    """The sizes and times of the files that come to rest, or None until all are there."""
    try:
        about = [p.stat() for p in files]
    except OSError:
        return None
    if not all(a.st_size for a in about):
        return None
    return [(a.st_size, a.st_mtime_ns) for a in about[1:]]


def end(processes):
    for p in processes:
        try:
            p.kill()
        except psutil.Error:
            pass


def end_at_solver(done, files):
    """Ends HEC-RAS once it has started its solver, what the solver reads is there and at rest, and
    HEC-RAS's own writer (RasProcess) has ended. RAS Commander waits for a line in the solver's log,
    which some plans write only at the end of the solve."""
    before, since = None, 0.0
    while not done.wait(0.1):
        running = started()
        names = [name for _, name in running]
        solving = any(n.startswith("rasunsteady") for n in names)
        writing = any(n.startswith("rasprocess") or not n for n in names)
        now = written(files) if solving and not writing else None
        if now is None or now != before:
            before, since = now, time.monotonic()
        elif time.monotonic() - since >= 1:
            # Ras.exe first, or it would act on the end of its solver.
            for wanted in ("ras.exe", "rasunsteady"):
                end([p for p, name in running if name.startswith(wanted)])


@functools.cache
def user32():
    user = ctypes.windll.user32
    handle, word = ctypes.c_void_p, ctypes.c_uint
    user.each = ctypes.WINFUNCTYPE(ctypes.c_int, handle, handle)
    user.EnumWindows.argtypes = [user.each, handle]
    user.EnumChildWindows.argtypes = [handle, user.each, handle]
    user.IsWindowVisible.argtypes = [handle]
    user.IsWindowEnabled.argtypes = [handle]
    user.GetClassNameW.argtypes = [handle, ctypes.c_wchar_p, ctypes.c_int]
    user.GetWindowThreadProcessId.argtypes = [handle, handle]
    user.SendMessageTimeoutW.argtypes = [handle, word, handle, ctypes.c_wchar_p, word, word, handle]
    user.PostMessageW.argtypes = [handle, word, handle, handle]
    return user


def kind(window):
    name = ctypes.create_unicode_buffer(256)
    user32().GetClassNameW(window, name, 256)
    return name.value


def owner(window):
    pid = ctypes.c_ulong()
    user32().GetWindowThreadProcessId(window, ctypes.byref(pid))
    return pid.value


def whole_text(window, size):
    words = ctypes.create_unicode_buffer(size)
    # WM_GETTEXT, for half a second at most: the program may hang.
    user32().SendMessageTimeoutW(window, 0x000D, size, words, 2, 500, None)
    return words.value


def text(window):
    return " ".join(whole_text(window, 4096).split())


def windows(pids):
    """The windows that these programs show, each with its kind and its program."""
    user, found = user32(), []

    @user.each
    def top(window, _):
        pid = owner(window)
        if pid in pids and user.IsWindowVisible(window):
            found.append((window, kind(window), pid))
        return True

    # Some of them would look like all of them.
    return found if user.EnumWindows(top, None) else []


def read(box):
    """What a message box says, and by name the buttons that a person could press."""
    user, words, buttons = user32(), [text(box)], {}

    @user.each
    def inside(child, _):
        if kind(child) == "Button":
            if user.IsWindowVisible(child) and user.IsWindowEnabled(child):
                buttons[text(child).replace("&", "").lower()] = child
        else:
            words.append(text(child))
        return True

    user.EnumChildWindows(box, inside, None)
    return ": ".join(w for w in words if w), buttons


def fields(window):
    """The texts inside the window of the computations, each with its kind."""
    user, found = user32(), []

    @user.each
    def inside(child, _):
        # A run can have many messages.
        size = 1 << 20 if kind(child) == "RichTextWndClass" else 64
        found.append((kind(child), whole_text(child, size)))
        return True

    user.EnumChildWindows(window, inside, None)
    return found


def stage(fields):
    """Which part of the work HEC-RAS says it is at, and the moment that it computes."""
    now, moment = "", ""
    for sort, words in fields:
        if sort == "RichTextWndClass":
            for line in map(str.strip, words.splitlines()):
                now = next((name for begin, name in STAGES if line.startswith(begin)), now)
        elif re.fullmatch(r"\d\d[A-Z]{3}\d{4} \d{4}", words.strip()):
            moment = words.strip()
    return now, moment if now == "computing" else ""


def belongs(window, process):
    """Whether a window still is one of this program: Windows uses numbers again."""
    return process.is_running() and owner(window) == process.pid


def click(button, process):
    pressed = belongs(button, process) and user32().PostMessageW(button, 0x00F5, None, None)
    return bool(pressed)


def answer(words, buttons):
    """The button that lets HEC-RAS go on, by its name. It works on a copy, so a yes can't harm the
    project. Terms of use are for a person to accept."""
    if "terms and conditions" in words.lower():
        return None
    wanted = ["ok", "yes", "close", "continue", "abort", "cancel", "no"]
    if "install the example projects" in words.lower():
        wanted = ["no", "cancel"]
    return next((b for b in wanted if b in buttons), None)


class Box:
    """A message box from when it was first seen until it is gone."""

    def __init__(self):
        self.words, self.pressed, self.looks = "", "nothing", 0


class Watch:
    """Looks after HEC-RAS while it works on a plan, because nobody sees its windows: answers its
    message boxes, ends it when it found errors in the data and waits, and says when nothing moves."""

    def __init__(self, project, plan, quiet=QUIET):
        # HEC-RAS writes this and goes on, ends, or shows an empty window and never ends.
        self.file = project.with_suffix(f".p{plan}.data_errors.txt")
        self.before = self.state()
        self.stopped = False
        self.boxes = []
        # Those that are there now, by window, and how often each answer was tried.
        self.open = {}
        self.tried = {}
        # For each program so far: its seconds of the processor, and its reads and writes.
        self.used = {}
        self.last = None
        # Looks in a row that found nothing done since the one before.
        self.still = 0
        self.quiet = quiet
        # What was done when something last moved, when that was, and how many looks ago.
        self.mark, self.since, self.calm = None, "", 0
        self.told = {"moving": True}
        self.stage = "", ""
        self.done = threading.Event()
        self.thread = threading.Thread(target=self.run, daemon=True)

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *_):
        self.done.set()
        # What it still says or ends would be taken for the next plan's.
        self.thread.join()

    def run(self):
        while not self.done.wait(1):
            try:
                self.look()
            except Exception as e:
                # Not looked after is still better than not computed.
                print(f"native.py: {type(e).__name__}: {e}", file=sys.stderr)

    def state(self):
        try:
            about = self.file.stat()
        except OSError:
            return None
        return about.st_size, about.st_mtime_ns

    def errors(self):
        """What HEC-RAS wrote about the model's data since it was started."""
        if self.state() in (None, self.before):
            return ""
        try:
            return self.file.read_text(errors="replace").strip()
        except OSError as e:
            return f"It wrote them to {self.file.name}, which could not be read: {e.strerror}"

    def messages(self):
        many = lambda n: f"; it came {n} times" if n > 1 else ""
        came = {}
        for box in self.boxes:
            what = f"{box.words or NO_TEXT} (answered with {box.pressed}"
            came[what] = came.get(what, 0) + 1
        return [f"{what}{many(n)})" for what, n in came.items()]

    def count(self, running):
        """The seconds and the reads and writes of all programs so far."""
        for p, name in running:
            try:
                times, files = p.cpu_times(), p.io_counters()
            except psutil.NoSuchProcess:
                continue
            except psutil.Error:
                # Not known is not still.
                self.used[p] = 0, time.monotonic_ns()
                continue
            # HEC-RAS that waits does nothing at all, but its drawing program uses 0.14 % of a
            # processor (measured with version 6.6).
            seconds = 0 if name.startswith("rasplotdriver") else times.user + times.system
            self.used[p] = seconds, files.read_count + files.write_count
        seconds, files = zip(*self.used.values()) if self.used else ((), ())
        return sum(seconds), sum(files)

    def answer_boxes(self, running):
        """Answers what HEC-RAS asks. Returns what is left to the user, and whether HEC-RAS shows its
        main window and nothing else."""
        ours = {p.pid: (p, name) for p, name in running}
        still_open, left, main, more = {}, None, False, False
        for window, sort, pid in windows(ours):
            process, name = ours[pid]
            if not belongs(window, process):
                continue
            if sort != "#32770":
                if name == "ras.exe" and sort.endswith("Main"):
                    main = True
                elif name == "ras.exe":
                    more = True
                    # Each version shows these once. Only a person can accept them.
                    title = text(window)
                    left = title if title.startswith("Terms and Conditions") else left
                    if title == COMPUTING:
                        self.say_stage(window)
                continue
            more = True
            box = still_open[window] = self.open.get(window) or Box()
            if box.looks == 0:
                self.boxes.append(box)
            box.looks += 1
            words, buttons = read(window)
            # The first time, the program may still be busy and say nothing.
            box.words = box.words or words
            button = answer(words, buttons)
            self.tried[words, button] = self.tried.get((words, button), 0) + 1
            if button is None and box.looks > 3 or max(box.looks, self.tried[words, button]) > 20:
                # It stays, or comes back again and again.
                left, box.pressed = box.words or NO_TEXT, "nothing"
            elif button and not self.done.is_set() and click(buttons[button], process):
                box.pressed = button
        self.open = still_open
        return left, main and not more

    def say_stage(self, window):
        now = stage(fields(window))
        if now[0] and now != self.stage and not self.done.is_set():
            self.stage = now
            say(stage=now[0], at=now[1])

    def look(self):
        running = started()
        asks, idle = self.answer_boxes(running)
        if self.done.is_set():
            return
        used, errors = self.count(running), self.state()

        # HEC-RAS that found errors and waits shows its main window only, has only these beside it, and
        # does nothing at all. While it computes, it shows the window of its computations (seen with
        # version 6.6).
        always = ("ras.exe", "rasplotdriver", "cmd.exe", "conhost")
        names = [name for _, name in running]
        waits = "ras.exe" in names and all(n.startswith(always) for n in names)
        waits = waits and idle and errors not in (None, self.before) and errors[0] > 0
        same = (used, errors) == self.last
        self.last = used, errors
        self.still = self.still + 1 if waits and same else 0
        if self.still >= 30 and not self.stopped:
            self.stopped = True
            end([p for p, name in running if name == "ras.exe"])

        # Looks are counted, not time: nothing moves while the computer sleeps.
        self.calm += 1
        if not self.mark or used[1] != self.mark[1] or abs(used[0] - self.mark[0]) > 1:
            self.mark, self.since, self.calm = used, time.strftime("%H:%M"), 0
        quiet = self.calm >= self.quiet
        tell = {"asks": asks} if asks else {"quiet": self.since} if quiet else {"moving": True}
        if tell != self.told:
            self.told = tell
            say(**tell)


def work(project, exe, task, plans):
    from ras_commander import RasCmdr, RasPreprocess, RasPrj, init_ras_project

    ras = init_ras_project(project, exe, ras_object=RasPrj(), load_results_summary=False)

    def alone(function):
        """Newer versions answer message boxes too, and keep what they say to themselves."""
        own = "dialog_watchdog" in inspect.signature(function).parameters
        return {"dialog_watchdog": False} if own else {}

    for plan in plans:
        say(started=plan)
        error = None
        with Watch(Path(project), plan) as watch:
            try:
                if task == "prepare":
                    done = threading.Event()
                    files = solver_files(Path(project), plan)
                    ender = threading.Thread(target=end_at_solver, args=(done, files), daemon=True)
                    ender.start()
                    try:
                        # Waiting is for the caller to end.
                        prepare = RasPreprocess.preprocess_plan
                        result = prepare(
                            plan,
                            ras_object=ras,
                            max_wait=7 * 86400,
                            fix_line_endings=False,
                            **alone(prepare),
                        )
                    finally:
                        done.set()
                        ender.join()
                else:
                    compute = RasCmdr.compute_plan
                    result = compute(
                        plan, ras_object=ras, force_rerun=True, verify=True, **alone(compute)
                    )
                if not result:
                    error = str(getattr(result, "error", None) or "HEC-RAS did not finish the plan")
            except Exception as e:
                error = f"{type(e).__name__}: {e}"
                # One that still runs would be taken for the next plan's.
                end([p for p, name in started() if name.startswith("ras")])
        # Beside good results these are only notes.
        if error and (wrong := watch.errors()):
            about = "HEC-RAS found errors in the model's data and did not go on"
            error = f"{about if watch.stopped else error}:\n{wrong}"
        say(ended=plan, error=error, messages=watch.messages())
        # The caller first takes away what this plan wrote. The next one can write into the same files.
        if not sys.stdin.readline():
            break


if __name__ == "__main__":
    work(*sys.argv[1:4], sys.argv[4:])

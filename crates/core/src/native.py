"""Has HEC-RAS prepare or compute plans, through RAS Commander:
run.py <folder of the project> <prj of its copy> <Ras.exe> <task> <plan>...

It goes on when the window that started it is ended by force. A later one reads what it said and tells it
by files beside this one when to go on."""
import ctypes
import functools
import inspect
import json
import os
import re
import shutil
import tempfile
import sys
import threading
import time
from pathlib import Path

import psutil

# After so many looks without any progress, about one a second, the window says so. Some models take
# hours, but they move.
QUIET = 20 * 60
# So many looks, five a second, for a window that takes the results of a plan: an hour.
ALONE = 5 * 60 * 60
NO_TEXT = "a message without a text"


def say(**what):
    # A text that was cut can end with half a character, which nobody could read.
    line = json.dumps(what, ensure_ascii=False).encode("utf-8", "replace").decode()
    # In one piece and on a line of its own, whatever else is printed at the same time.
    sys.stdout.write(f"\nRAS-GUI {line}\n")
    sys.stdout.flush()


class Limits(ctypes.Structure):
    """JOBOBJECT_EXTENDED_LIMIT_INFORMATION"""

    _fields_ = [
        ("times", ctypes.c_int64 * 2),
        ("flags", ctypes.c_uint32),
        ("sizes", ctypes.c_size_t * 2),
        ("active", ctypes.c_uint32),
        ("affinity", ctypes.c_size_t),
        ("classes", ctypes.c_uint32 * 2),
        ("counts", ctypes.c_uint64 * 6),
        ("memory", ctypes.c_size_t * 4),
    ]


def hold_together():
    """Has Windows end all that this script starts when it ends itself, however that happens. Whoever
    stops HEC-RAS then only has to end this script, and touches no other HEC-RAS."""
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateJobObjectW.restype = kernel.GetCurrentProcess.restype = ctypes.c_void_p
    kernel.AssignProcessToJobObject.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
    kernel.SetInformationJobObject.argtypes = [
        ctypes.c_void_p,
        ctypes.c_int,
        ctypes.c_void_p,
        ctypes.c_uint32,
    ]
    # Never closed: Windows does that when this script has ended.
    job = kernel.CreateJobObjectW(None, None)
    # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    limits = Limits(flags=0x2000)
    if not (
        job
        and kernel.SetInformationJobObject(job, 9, ctypes.byref(limits), ctypes.sizeof(limits))
        and kernel.AssignProcessToJobObject(job, kernel.GetCurrentProcess())
    ):
        raise ctypes.WinError(ctypes.get_last_error())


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


def text(window):
    words = ctypes.create_unicode_buffer(4096)
    # WM_GETTEXT, for half a second at most: the program may hang.
    user32().SendMessageTimeoutW(window, 0x000D, 4096, words, 2, 500, None)
    return " ".join(words.value.split())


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


def belongs(window, process):
    """Whether a window still is one of this program: Windows uses numbers again."""
    return process.is_running() and owner(window) == process.pid


def click(button, process):
    pressed = belongs(button, process) and user32().PostMessageW(button, 0x00F5, None, None)
    return bool(pressed)


MISSING_GEOMETRY = "geometry preprocessor output file was not found"


def answer(words, buttons):
    """The button that lets HEC-RAS go on, by its name. It works on a copy, so a yes can't harm the
    project. Terms of use are for a person to accept."""
    if "terms and conditions" in words.lower():
        return None
    wanted = ["ok", "yes", "close", "continue", "abort", "cancel", "no"]
    if "install the example projects" in words.lower() or MISSING_GEOMETRY in words.lower():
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


def now():
    """Milliseconds since 1970. A window can hear of it much later."""
    return time.time_ns() // 1_000_000


def geometry_choice(project, plan, reuse):
    """Set the copy's switch explicitly. RAS will use old tables without checking their inputs."""
    file = project.with_suffix(f".p{plan}")
    stamp = file.stat()
    text = file.read_bytes()
    flag = b" 0 " if reuse else b"-1 "
    changed, count = re.subn(rb"(?im)^([ \t]*Run HTab[ \t]*=)[^\r\n]*", rb"\g<1>" + flag, text)
    if reuse and not count:
        changed += b"\r\nRun HTab= 0 \r\n"
    if text != changed:
        file.write_bytes(changed)
        os.utime(file, ns=(stamp.st_atime_ns, stamp.st_mtime_ns))
    if reuse:
        for suffix in (f".b{plan}", f".bco{plan}", f".p{plan}.tmp.hdf"):
            project.with_suffix(suffix).unlink(missing_ok=True)


def work(project, exe, task, plans, taken):
    """Does the plans. `taken` waits until what a plan wrote is out of the way of the next one."""
    from ras_commander import RasCmdr, RasPreprocess, RasPrj, init_ras_project

    ras = init_ras_project(project, exe, ras_object=RasPrj(), load_results_summary=False)

    def alone(function):
        """Newer versions answer message boxes too, and keep what they say to themselves."""
        own = "dialog_watchdog" in inspect.signature(function).parameters
        return {"dialog_watchdog": False} if own else {}

    saved = {}
    for n, argument in enumerate(plans, 1):
        # Only the job that checked the record and installed its files adds the plus.
        reuse = argument.startswith("+")
        plan = argument.removeprefix("+")
        say(started=plan, at=now())
        error = None
        notes = []
        with Watch(Path(project), plan) as watch:
            try:
                if task == "geometry":
                    from ras_commander import GeomPreprocessor

                    run = GeomPreprocessor.run_geometry_preprocessor
                    warnings = Path(project).with_suffix(f".p{plan}.data_warnings.txt")
                    warnings.unlink(missing_ok=True)
                    result = run(
                        plan, ras_object=ras, geometry_only=True,
                        max_wait=7 * 86400, **alone(run),
                    )
                    notes.extend(map(str, getattr(result, "warnings", None) or []))
                    # Older releases give a count and the files, without the warning text.
                    for path in getattr(result, "compute_message_paths", None) or []:
                        path = Path(path)
                        if path.parent == warnings.parent and path != warnings and path.suffix != ".hdf":
                            lines = path.read_text(errors="replace").splitlines()
                            notes.extend(line for line in lines if "warning" in line.lower())
                    if warnings.is_file():
                        notes.append(warnings.read_text(errors="replace").strip())
                    if not result and (line := getattr(result, "first_error_line", None)):
                        notes.append(str(line))
                elif task == "prepare":
                    done = threading.Event()
                    geometry_choice(Path(project), plan, reuse)
                    files = solver_files(Path(project), plan)
                    if reuse and len(plans) > 1:
                        # HEC-RAS can update the HDF, and taking a plan's outputs removes .x##.
                        x = files[-1]
                        if x not in saved:
                            folder = tempfile.mkdtemp(dir=x.parent)
                            number = x.suffix[2:]
                            group = [x, x.with_suffix(f".g{number}.hdf"), x.with_suffix(f".c{number}")]
                            saved[x] = [shutil.copy2(p, folder) for p in group if p.exists()]
                        else:
                            for source in saved[x]:
                                shutil.copy2(source, x.parent)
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
                            clear_existing=not reuse,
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
        messages = watch.messages() + notes
        if task == "prepare":
            error = next((m for m in messages if MISSING_GEOMETRY in m.lower()), error)
        say(ended=plan, error=error, messages=messages, at=now())
        if n < len(plans):
            taken(plan)


def wait_until_taken(project, plan):
    """Ends the script when no window comes. The next one finds the results in the copy, and the plans
    after this one were not begun then."""
    for _ in range(ALONE):
        if Path(__file__).with_name(f"{plan}.taken").exists():
            return
        if not (Path(__file__).exists() and Path(project).exists()):
            break
        time.sleep(0.2)
    sys.exit()


if __name__ == "__main__":
    hold_together()
    work(*sys.argv[2:5], sys.argv[5:], functools.partial(wait_until_taken, sys.argv[1]))

"""Has HEC-RAS prepare or compute plans, through RAS Commander: run.py <prj> <Ras.exe> <task> <plan>..."""
import ctypes
import inspect
import json
import sys
import threading
import time
from pathlib import Path

import psutil

# Without any progress for this long, the window says so. Some models take hours, but they move.
QUIET = 20 * 60


def say(**what):
    print("RAS-GUI " + json.dumps(what), flush=True)


def started():
    """The programs that run for this script, with their names in small letters."""
    found = []
    try:
        for p in psutil.Process().children(recursive=True):
            try:
                found.append((p, p.name().lower()))
            except psutil.Error:
                pass
    except psutil.Error:
        pass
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
        writing = any(n.startswith("rasprocess") for n in names)
        now = written(files) if solving and not writing else None
        if now is None or now != before:
            before, since = now, time.monotonic()
        elif time.monotonic() - since >= 1:
            # Ras.exe first, or it would act on the end of its solver.
            for wanted in ("ras.exe", "rasunsteady"):
                end([p for p, name in running if name.startswith(wanted)])


def boxes(pids):
    """The message boxes of these programs: the window, what it says, and its buttons by name."""
    user = ctypes.windll.user32
    handle, word = ctypes.c_void_p, ctypes.c_uint
    each = ctypes.WINFUNCTYPE(ctypes.c_bool, handle, handle)
    user.EnumWindows.argtypes = [each, handle]
    user.EnumChildWindows.argtypes = [handle, each, handle]
    user.IsWindowVisible.argtypes = [handle]
    user.GetClassNameW.argtypes = [handle, ctypes.c_wchar_p, ctypes.c_int]
    user.GetWindowThreadProcessId.argtypes = [handle, handle]
    user.SendMessageTimeoutW.argtypes = [handle, word, handle, ctypes.c_wchar_p, word, word, handle]
    found = []

    def kind(window):
        name = ctypes.create_unicode_buffer(256)
        user.GetClassNameW(window, name, 256)
        return name.value

    def text(window):
        words = ctypes.create_unicode_buffer(4096)
        # WM_GETTEXT, for half a second at most: the program may hang.
        user.SendMessageTimeoutW(window, 0x000D, 4096, words, 2, 500, None)
        return " ".join(words.value.split())

    @each
    def top(window, _):
        pid = ctypes.c_ulong()
        user.GetWindowThreadProcessId(window, ctypes.byref(pid))
        if pid.value in pids and user.IsWindowVisible(window) and kind(window) == "#32770":
            words, buttons = [text(window)], {}

            @each
            def inside(child, _):
                if kind(child) == "Button":
                    buttons[text(child).replace("&", "").lower()] = child
                else:
                    words.append(text(child))
                return True

            user.EnumChildWindows(window, inside, None)
            found.append((window, ": ".join(w for w in words if w), buttons))
        return True

    user.EnumWindows(top, None)
    return found


def click(button):
    user = ctypes.windll.user32
    user.PostMessageW.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_void_p, ctypes.c_void_p]
    user.PostMessageW(button, 0x00F5, None, None)


def answer(words, buttons):
    """The button that lets HEC-RAS go on, by its name. It works on a copy, so a yes can't harm the
    project."""
    wanted = ["ok", "yes", "close", "continue", "abort", "cancel", "no"]
    if "install the example projects" in words.lower():
        wanted = ["no", "cancel"]
    return next((b for b in wanted if b in buttons), None)


class Watch:
    """Looks after HEC-RAS while it works on a plan, because nobody sees its windows: answers its
    message boxes, ends it when it found errors in the data and waits, and says when nothing moves."""

    def __init__(self, project, plan, quiet=QUIET):
        # HEC-RAS writes this and goes on, ends, or shows an empty window and never ends.
        self.file = project.with_suffix(f".p{plan}.data_errors.txt")
        self.before = self.state()
        self.stopped = False
        # What the message boxes said and how they were answered, with how often.
        self.answers = {}
        self.open = set()
        # For each program so far: its seconds of the processor, and its reads and writes.
        self.used = {}
        self.last = None
        # Looks in a row that found nothing done since the one before.
        self.still = 0
        self.quiet = quiet
        # What was done when something last moved, and when that was.
        self.mark = None
        self.told = False
        self.done = threading.Event()

    def __enter__(self):
        threading.Thread(target=self.run, daemon=True).start()
        return self

    def __exit__(self, *_):
        self.done.set()

    def run(self):
        while not self.done.wait(1):
            try:
                self.look(time.monotonic())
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
        return self.file.read_text(errors="replace").strip()

    def messages(self):
        many = lambda n: f"; it came {n} times" if n > 1 else ""
        return [
            f"{words} (answered with {button or 'nothing'}{many(n)})"
            for (words, button), n in self.answers.items()
        ]

    def count(self, running):
        """The seconds and the reads and writes of all programs so far, and how many there were."""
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
        return sum(seconds), sum(files), len(self.used)

    def look(self, now):
        running = started()
        window = {p.pid for p, name in running if name.startswith(("ras", "pipeserver"))}
        still_open = set()
        for handle, words, buttons in boxes(window):
            still_open.add(handle)
            button = answer(words, buttons)
            if handle not in self.open:
                self.answers[words, button] = self.answers.get((words, button), 0) + 1
            # One that comes back again and again is left to the user.
            if button and self.answers.get((words, button), 0) <= 20:
                click(buttons[button])
        self.open = still_open

        used = self.count(running)
        self.still = self.still + 1 if used == self.last else 0
        self.last = used

        # These are always there. Anything else is work that goes on.
        always = ("ras.exe", "rasplotdriver", "cmd.exe", "conhost")
        waits = self.still >= 10 and all(name.startswith(always) for _, name in running)
        if waits and not self.stopped and self.state() not in (None, self.before):
            self.stopped = True
            end([p for p, name in running if name == "ras.exe"])

        if self.mark is None or used[1:] != self.mark[0][1:] or used[0] - self.mark[0][0] > 1:
            self.mark = used, now, time.strftime("%H:%M")
            if self.told:
                self.told = False
                say(moving=True)
        elif now - self.mark[1] >= self.quiet and not self.told:
            self.told = True
            say(quiet=self.mark[2])


def work(project, exe, task, plans):
    from ras_commander import RasCmdr, RasPreprocess, RasPrj, init_ras_project

    ras = init_ras_project(project, exe, ras_object=RasPrj(), load_results_summary=False)
    # Newer versions answer message boxes too, and keep what they say to themselves.
    own = "dialog_watchdog" in inspect.signature(RasCmdr.compute_plan).parameters
    more = {"dialog_watchdog": False} if own else {}
    for plan in plans:
        say(started=plan)
        error = None
        with Watch(Path(project), plan) as watch:
            try:
                if task == "prepare":
                    done = threading.Event()
                    files = solver_files(Path(project), plan)
                    threading.Thread(target=end_at_solver, args=(done, files), daemon=True).start()
                    try:
                        # Waiting is for the caller to end.
                        result = RasPreprocess.preprocess_plan(
                            plan, ras_object=ras, max_wait=7 * 86400, fix_line_endings=False
                        )
                    finally:
                        done.set()
                else:
                    result = RasCmdr.compute_plan(
                        plan, ras_object=ras, force_rerun=True, verify=True, **more
                    )
                if not result:
                    error = str(getattr(result, "error", None) or "HEC-RAS did not finish the plan")
            except Exception as e:
                error = f"{type(e).__name__}: {e}"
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

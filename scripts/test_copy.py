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
            (root / "ras_commander.py").write_text(module)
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


import hashlib
import io
import os
import re
import stat
import struct
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import notices
import package


class Package(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.exe = self.root / package.PROGRAM
        self.exe.write_bytes(b"program")
        self.pins = {}
        self.data = {}
        for part in package.FILES:
            self.archive(part)
        self.out = self.root / "output"
        self.enterContext(patch("package.urlopen", lambda url, **kw: io.BytesIO(self.data[url])))
        self.enterContext(patch("package.notices", return_value="1.0"))

    def archive(self, part="fast-unsteady", extra=(), omit=None):
        data = io.BytesIO()
        with zipfile.ZipFile(data, "w") as z:
            for name in package.FILES[part]:
                if name != omit:
                    z.writestr(f"{part}/{name}", name)
            for name in extra:
                z.writestr(name, "ignored")
        url = f"https://example.org/{part}.zip"
        self.data[url] = data.getvalue().replace(b"a/xx/file", b"a\\xx\\file")
        self.pins[part] = dict(url=url, size=len(self.data[url]), version="1",
                               sha256=hashlib.sha256(self.data[url]).hexdigest())

    def build(self):
        package.build(self.exe, self.out, self.pins, "abc")

    def fails(self, why):
        with self.assertRaisesRegex(ValueError, why):
            self.build()
        self.assertFalse((self.out / package.NAME).exists())
        self.assertFalse((self.out / (package.NAME + ".zip")).exists())

    def test_checksum(self):
        self.pins["fast-unsteady"]["sha256"] = "0" * 64
        self.fails("SHA-256")

    def test_size(self):
        self.pins["fast-precompute"]["size"] += 1
        self.fails("size")

    def test_missing(self):
        self.archive(omit="mkl_core.3.dll")
        self.fails("mkl_core")

    def test_unsafe(self):
        for name in ("../file", "a/../b", "/file", "C:/file", "C:file", "a/xx/file", "NUL.txt", "a/COM1", "x*/file"):
            with self.subTest(name=name):
                self.archive(extra=[name])
                self.fails("unsafe")

    def test_duplicate(self):
        self.archive(extra=["a/file", "A/FILE"])
        self.fails("duplicate")

    def test_interrupted(self):
        with patch.object(zipfile.ZipFile, "_open_to_write", side_effect=KeyboardInterrupt):
            self.assertRaises(KeyboardInterrupt, self.build)
        self.assertEqual(list(self.out.iterdir()), [])

    def test_repeat_and_check(self):
        self.build()
        archive = self.out / (package.NAME + ".zip")
        os.utime(self.exe, (1000000000, 1000000000))
        self.out = self.root / "again"
        self.build()
        self.assertEqual(archive.read_bytes(), (self.out / archive.name).read_bytes())
        with zipfile.ZipFile(archive) as z:
            *names, last = z.namelist()
            self.assertEqual(names, sorted(names))
            self.assertEqual(last, package.NAME + "/SHA256SUMS")
            for item in z.infolist():
                self.assertEqual(item.date_time, (1980, 1, 1, 0, 0, 0))
                self.assertEqual(item.create_system, 3)
                self.assertEqual(item.external_attr, 0o100644 << 16)
                self.assertEqual(item.extra, b"")
                self.assertEqual(item.compress_type, zipfile.ZIP_DEFLATED)
            z.extractall(self.root)
        folder = self.root / package.NAME
        package.verify(folder)
        (folder / package.PROGRAM).write_bytes(b"Program")
        self.assertRaisesRegex(ValueError, "SHA-256", package.verify, folder)

    def test_signed(self):
        self.build()
        folder, archive = self.out / package.NAME, self.out / (package.NAME + ".zip")
        unsigned, checksums = archive.read_bytes(), folder / "SHA256SUMS"
        before = checksums.read_bytes()
        first, *others = sorted(folder.glob("*.exe"))
        self.assertEqual(len(others), 3)
        for program in others:
            program.write_bytes(program.read_bytes() + b" signature")
        why = "every program and nothing else"
        self.assertRaisesRegex(ValueError, why, package.signed, self.out)
        first.write_bytes(first.read_bytes() + b" signature")
        library = folder / "mkl_core.3.dll"
        library.write_bytes(b"changed")
        self.assertRaisesRegex(ValueError, why, package.signed, self.out)
        library.write_bytes(b"mkl_core.3.dll")
        archives = zipfile.ZipFile

        def changed_meanwhile(*args):
            library.write_bytes(b"MKL_core.3.dll")
            return archives(*args)
        with patch("zipfile.ZipFile", changed_meanwhile):
            self.assertRaisesRegex(ValueError, why, package.signed, self.out)
        library.write_bytes(b"mkl_core.3.dll")
        extra = folder / "extra.exe"
        extra.write_bytes(b"extra")
        self.assertRaisesRegex(ValueError, why, package.signed, self.out)
        extra.unlink()
        with patch.object(zipfile.ZipFile, "_open_to_write", side_effect=OSError("disk full")):
            self.assertRaisesRegex(OSError, "disk full", package.signed, self.out)
        self.assertEqual((archive.read_bytes(), checksums.read_bytes()), (unsigned, before))
        with patch.object(Path, "replace", side_effect=PermissionError("in use")):
            self.assertRaisesRegex(OSError, "in use", package.signed, self.out)
        self.assertEqual((archive.read_bytes(), checksums.read_bytes()), (unsigned, before))
        package.signed(self.out)
        once = archive.read_bytes()
        package.signed(self.out)
        self.assertEqual(archive.read_bytes(), once)
        self.assertEqual({p.name for p in self.out.iterdir()}, {folder.name, archive.name})
        with zipfile.ZipFile(archive) as z:
            z.extractall(self.root)
        unpacked = self.root / package.NAME
        package.verify(unpacked)
        self.assertEqual(package.files(unpacked), package.files(folder))
        for program in unpacked.glob("*.exe"):
            self.assertTrue(program.read_bytes().endswith(b" signature"))

    def image(self, delay=False, length=40, dll=b"MSVCP140.dll\0"):
        pe = bytearray(1024)
        pe[:2] = b"MZ"
        struct.pack_into("<I", pe, 60, 64)
        struct.pack_into("<4sHH12xH2xH", pe, 64, b"PE\0\0", 0x8664, 1, 240, 0x20b)
        struct.pack_into("<I", pe, 88 + 108, 16)
        struct.pack_into("<II", pe, 88 + (216 if delay else 120), 4096, length)
        struct.pack_into("<IIII", pe, 328 + 8, 512, 4096, 512, 512)
        struct.pack_into("<I", pe, 512 + (4 if delay else 12), 4096 + 64)
        pe[576:576 + len(dll)] = dll
        return pe

    def test_missing_dll(self):
        self.exe.write_bytes(self.image())
        self.assertRaisesRegex(ValueError, "msvcp140", package.check_dlls, self.root)

    def test_microsoft_runtime_stays_out(self):
        self.exe.write_bytes(self.image(dll=b"VCRUNTIME140.dll\0"))
        package.check_dlls(self.root)
        (self.root / "VCRuntime140.dll").write_bytes(self.exe.read_bytes())
        self.assertRaisesRegex(ValueError, "must not be in the zip", package.check_dlls, self.root)

    def test_missing_license(self):
        crate = dict(name="example", version="1", manifest_path=str(self.root / "Cargo.toml"),
                     license="MIT", license_file=None, source="registry")
        self.assertRaisesRegex(ValueError, "example", notices.license_files, crate)

    def test_only_normal_dependencies(self):
        def dep(name, kind):
            return {"pkg": name, "dep_kinds": [{"kind": kind}]}

        nodes = [{"id": "app", "deps": [dep("lib", None), dep("test", "dev"), dep("tool", "build")]},
                 {"id": "lib", "deps": [dep("nested", "normal")]}, {"id": "nested", "deps": []}]
        packages = [{"id": name, "source": "registry"} for name in ("lib", "nested", "test", "tool")]
        meta = {"packages": packages, "resolve": {"nodes": nodes}}
        self.assertEqual(notices.linked(meta, "app"), packages[:2])

    def test_vendored_licence(self):
        vendor = self.root / "vendor"
        vendor.mkdir()
        (vendor / "LICENSE").write_text("Additional terms")
        (self.root / "LICENSE").write_text("Main terms")
        crate = dict(name="example", manifest_path=str(self.root / "Cargo.toml"), license_file=None)
        self.assertIn("Additional terms", notices.license_files(crate))

    def test_delay_load(self):
        self.exe.write_bytes(self.image(delay=True, length=64))
        self.assertRaisesRegex(ValueError, "msvcp140", package.check_dlls, self.root)

    def test_zero_size(self):
        self.exe.write_bytes(self.image(length=0))
        self.assertRaisesRegex(ValueError, "msvcp140", package.check_dlls, self.root)

    def test_32_bit(self):
        pe = self.image()
        struct.pack_into("<H", pe, 68, 0x14c)
        struct.pack_into("<H", pe, 88, 0x10b)
        self.exe.write_bytes(pe)
        self.assertRaisesRegex(ValueError, "x64", package.check_dlls, self.root)

    def test_cut_header(self):
        self.exe.write_bytes(self.image()[:90])
        self.assertRaisesRegex(ValueError, "desktop.exe", package.check_dlls, self.root)

    def test_link(self):
        link = zipfile.ZipInfo("fast-unsteady/LICENSE")
        link.create_system = 3
        link.external_attr = (stat.S_IFLNK | 0o777) << 16
        self.archive(extra=[link], omit="LICENSE")
        self.fails("unsafe")

    def test_existing_output(self):
        self.out.mkdir()
        for name in (package.NAME, package.NAME + ".zip"):
            old = self.out / name
            old.write_bytes(b"keep")
            self.assertRaisesRegex(ValueError, "previous", self.build)
            self.assertEqual(old.read_bytes(), b"keep")
            old.unlink()

    def test_download_limit(self):
        source = io.BytesIO(b"x" * 100000)
        with patch("package.urlopen", return_value=source) as open_url, patch.object(source, "close"):
            self.fails("size")
            self.assertGreater(open_url.call_args.kwargs["timeout"], 0)
            self.assertLessEqual(source.tell(), self.pins["fast-unsteady"]["size"] + 1)

    def test_expansion_limit(self):
        with patch("package.MAX_UNPACKED", 10, create=True):
            self.fails("too large")

    def test_upstream_hash(self):
        with patch("notices.urlopen", return_value=io.BytesIO(b"changed")):
            self.assertRaisesRegex(ValueError, "SHA-256", notices.upstream, "example", "0" * 64)

    def test_workspace_notices(self):
        crate = dict(name="rustgis-map", manifest_path=str(self.root / "crates/map/Cargo.toml"))
        (self.root / "LICENSE").write_text("Main terms")
        source = self.root / "THIRD-PARTY-LICENSES.txt"
        source.write_text("Colour maps and https://epsg.org/terms-of-use.html")
        third = self.root / "third-party"
        third.mkdir()
        for i in range(11):
            (third / f"{i}.txt").write_text("Colour maps")
        self.assertIn(source.read_text(), notices.license_files(crate))
        (third / "0.txt").unlink()
        self.assertRaises(ValueError, notices.license_files, crate)
        (third / "0.txt").write_text("Missing terms")
        self.assertRaises(ValueError, notices.license_files, crate)
        source.unlink()
        self.assertRaises(FileNotFoundError, notices.license_files, crate)

    def test_required_crate_notices(self):
        (self.root / "LICENSE").write_text("Main terms")
        for name, file in [("terrio-crs", "NOTICE"), ("ras-commander-fast-hdf", "THIRD-PARTY-NOTICES.md")]:
            crate = dict(name=name, manifest_path=str(self.root / "Cargo.toml"), license_file=None)
            notice = self.root / file
            notice.write_text("Other terms")
            self.assertIn("Other terms", notices.license_files(crate))
            notice.unlink()
            self.assertRaises(FileNotFoundError, notices.license_files, crate)

    def test_instructions(self):
        start = (package.HERE / "START HERE.txt").read_text(encoding="utf-8")
        self.assertIn("fast-precompute", start)
        self.assertIn("CLB Engineering Corporation", start)
        self.assertNotIn("isn't signed", start)
        for text in (start, (package.HERE.parent / "README.md").read_text(encoding="utf-8")):
            self.assertIn("VCRUNTIME140.dll", text)
            self.assertIn("https://aka.ms/vc14/vc_redist.x64.exe", text)

    def test_workflow(self):
        workflow = (package.HERE.parent / ".github/workflows/checks.yml").read_text(encoding="utf-8")
        pattern = re.search("grep -Eq '([^']+)'", workflow)[1]
        for path in ("package.py", "pe.py", "notices.py", "test_package.py", "engines.json",
                     "signatures.ps1", "START HERE.txt"):
            self.assertRegex("scripts/" + path, pattern)
            self.assertNotRegex("scripts/" + path.replace(".", "-"), pattern)
        smoke = workflow.split("  unpack:\n")[1].split("  built:\n")[0]
        for check in ("$report.version", ".'fast-unsteady'.version", "Start-Sleep 5",
                      "FindAll", "'Engine'", "InvokePattern", "MainWindowHandle"):
            self.assertIn(check, smoke)
        # The trial presses this button, and runs only when these files change.
        about = "CLB Engineering, about this program"
        self.assertIn(f"'{about}'", smoke)
        frame = (package.HERE.parent / "crates/app/src/frame.rs").read_text(encoding="utf-8")
        self.assertIn(f'let name = "{about}";', frame)

    def test_only_main_signs(self):
        workflow = (package.HERE.parent / ".github/workflows/checks.yml").read_text(encoding="utf-8")
        top, jobs = workflow.split("\njobs:\n")
        jobs = {job.split(":")[0]: job for job in re.split(r"(?m)^  (?=\w+:$)", jobs)[1:]}
        self.assertIn("= 'gpt-cmdr/ras-commander-desktop refs/heads/main' ]; then sign=true; fi", jobs["rules"])
        self.assertIn("needs.rules.outputs.sign == 'false'", jobs["package"].split("steps:")[0])
        self.assertIn("sign: ${{ steps.plan.outputs.sign }}", jobs["rules"])
        self.assertIn("needs.rules.outputs.sign == 'true'", jobs["signed"].split("steps:")[0])
        for word in ("id-token", "AZURE_", "Azure/"):
            self.assertEqual([name for name, job in jobs.items() if word in job], ["signed"], word)
            self.assertNotIn(word, top)
        steps = jobs["signed"].split("steps:")[1]
        self.assertNotIn(" if:", steps)
        self.assertNotIn("continue-on-error", steps)
        order = ["*pack", "uses: Azure/login@", "uses: Azure/artifact-signing-action@", "package.py signed dist",
                 "Expand-Archive", "signatures.ps1", "*zip"]
        found = [steps.index(text) for text in order]
        self.assertEqual(found, sorted(found))
        # On the other PC they are looked at before one of them is started.
        self.assertLess(jobs["unpack"].index("signatures.ps1"), jobs["unpack"].index("fast-unsteady.exe"))
        self.assertIn("-ceq 'gpt-cmdr/ras-commander-desktop refs/heads/main') { scripts/signatures.ps1", jobs["unpack"])
        check = (package.HERE / "signatures.ps1").read_text(encoding="utf-8")
        for text in ("'Valid'", "CN=CLB Engineering Corporation,", "TimeStamperCertificate"):
            self.assertIn(text, check)

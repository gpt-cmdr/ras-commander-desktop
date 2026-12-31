import hashlib
import io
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
        self.crt = self.root / "vcruntime140.dll"
        self.crt.write_bytes(b"runtime")
        self.pins = {}
        self.data = {}
        for part in package.FILES:
            self.archive(part)
        self.out = self.root / "output"
        self.enterContext(patch("package.urlopen", lambda url: io.BytesIO(self.data[url])))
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
        self.data[url] = data.getvalue()
        self.pins[part] = dict(url=url, size=len(self.data[url]), version="1",
                               sha256=hashlib.sha256(self.data[url]).hexdigest())

    def build(self):
        package.build(self.exe, self.crt, self.out, self.pins, "abc")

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
        for name in ("../file", "a/../b", "/file", "C:/file", "C:file", r"a\..\file"):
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
        self.out = self.root / "again"
        self.build()
        self.assertEqual(archive.read_bytes(), (self.out / archive.name).read_bytes())
        with zipfile.ZipFile(archive) as z:
            self.assertEqual(z.namelist(), sorted(z.namelist()))
            z.extractall(self.root)
        folder = self.root / package.NAME
        package.verify(folder)
        (folder / package.PROGRAM).write_bytes(b"Program")
        self.assertRaisesRegex(ValueError, "SHA-256", package.verify, folder)

    def test_missing_dll(self):
        pe = bytearray(1024)
        pe[:2] = b"MZ"
        struct.pack_into("<I", pe, 60, 64)
        struct.pack_into("<4sHH12xH2xH", pe, 64, b"PE\0\0", 0x8664, 1, 240, 0x20b)
        struct.pack_into("<I", pe, 88 + 108, 16)
        struct.pack_into("<II", pe, 88 + 120, 4096, 40)
        struct.pack_into("<IIII", pe, 328 + 8, 512, 4096, 512, 512)
        struct.pack_into("<I", pe, 512 + 12, 4096 + 64)
        pe[576:593] = b"VCRUNTIME140.dll\0"
        self.exe.write_bytes(pe)
        self.crt.unlink()
        self.assertRaisesRegex(ValueError, "vcruntime140", package.check_dlls, self.root)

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

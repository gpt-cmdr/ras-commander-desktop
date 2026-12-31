"""python scripts/package.py build PROGRAM OUTPUT | signed OUTPUT | check FOLDER"""

import hashlib
import json
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path
from urllib.request import urlopen

from notices import notices
from pe import check_dlls

MAX_UNPACKED = 512 * 1024 * 1024
HERE = Path(__file__).resolve().parent
NAME = "RAS Commander Desktop"
PROGRAM = "ras-commander-desktop.exe"
LEGAL = ["LICENSE", "THIRD_PARTY_NOTICES.md"]
MKL = "rt core sequential def mc3 avx2 avx512 avx10 vml_def vml_mc3 vml_avx2 vml_avx512 vml_avx10 vml_cmpt"
FILES = {
    "fast-unsteady": LEGAL + ["fast-unsteady.exe", "LICENSE-oneMKL.txt", "onemkl-manifest.json"]
                     + [f"mkl_{part}.3.dll" for part in MKL.split()],
    "fast-precompute": LEGAL + ["fast-precompute.exe", "fast-precompute-hdf-writer.exe"],
}


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def unpack(part, pin, folder):
    archive = folder.parent / (part + ".zip")
    with urlopen(pin["url"], timeout=60) as source, archive.open("wb") as dest:
        remaining = pin["size"]
        while chunk := source.read(min(1024 * 1024, remaining + 1)):
            remaining -= len(chunk)
            if remaining < 0:
                raise ValueError(f"The download for {part} exceeds its pinned size.")
            dest.write(chunk)
    if archive.stat().st_size != pin["size"]:
        raise ValueError(f"The download for {part} has the wrong size.")
    if sha(archive) != pin["sha256"]:
        raise ValueError(f"The SHA-256 of {part} does not match.")
    with zipfile.ZipFile(archive) as z:
        if sum(i.file_size for i in z.infolist()) > MAX_UNPACKED:
            raise ValueError(f"The {part} archive is too large when unpacked.")
        seen = set()
        for item in z.infolist():
            name = item.orig_filename.removesuffix("/")
            if stat.S_ISLNK(item.external_attr >> 16) or any(
                not p or p.endswith((".", " ")) or re.search(r'[\\:<>"/|?*\x00-\x1f]', p)
                or re.fullmatch(r"(?i)CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|(?:COM|LPT)[1-9¹²³]", p.split(".")[0].rstrip())
                for p in name.split("/")
            ):
                raise ValueError(f"The {part} archive contains an unsafe name.")
            if name.casefold() in seen:
                raise ValueError(f"The {part} archive contains a duplicate name.")
            seen.add(name.casefold())
        legal = folder / "Licences" / part
        legal.mkdir()
        for filename in FILES[part]:
            member = Path(pin["url"]).stem + "/" + filename
            if member not in z.namelist():
                raise ValueError(f"The {part} archive lacks {filename}.")
            target = folder if filename.endswith((".dll", ".exe")) else legal
            with z.open(member) as source, (target / filename).open("xb") as dest:
                shutil.copyfileobj(source, dest)


def files(folder):
    return sorted(p.relative_to(folder).as_posix() for p in folder.rglob("*") if p.is_file())


def sums(folder):
    return "".join(f"{sha(folder / f)}  {f}\n" for f in files(folder) if f != "SHA256SUMS")


def verify(folder):
    if (folder / "SHA256SUMS").read_bytes() != sums(folder).encode():
        raise ValueError("The files do not match SHA-256 checksums in SHA256SUMS.")


def seal(folder, archive):
    """Returns the checksums of the bytes that went into the zip. They are its last file."""
    text = b""
    with zipfile.ZipFile(archive, "w") as z:
        for name in [f for f in files(folder) if f != "SHA256SUMS"] + ["SHA256SUMS"]:
            info = zipfile.ZipInfo(f"{NAME}/{name}")
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            if name == "SHA256SUMS":
                z.writestr(info, text)
                continue
            digest = hashlib.sha256()
            with (folder / name).open("rb") as src, z.open(info, "w") as dest:
                while chunk := src.read(1024 * 1024):
                    digest.update(chunk)
                    dest.write(chunk)
            text += f"{digest.hexdigest()}  {name}\n".encode()
    return text


def signed(out):
    """A signature changes a program, so its checksum and the zip are made again."""
    folder, archive = out / NAME, out / (NAME + ".zip")
    with tempfile.TemporaryDirectory(dir=out) as temp:
        zipped, checksums = Path(temp) / archive.name, Path(temp) / "SHA256SUMS"
        checksums.write_bytes(seal(folder, zipped))
        old, new = ({line[66:]: line[:64] for line in f.read_bytes().decode().splitlines()}
                    for f in (folder / checksums.name, checksums))
        if old.keys() != new.keys() or any((old[f] != new[f]) != f.endswith(".exe") for f in old):
            raise ValueError("Signing has to change every program and nothing else.")
        # In this order it can be done again after it was cut off between the two.
        zipped.replace(archive)
        checksums.replace(folder / checksums.name)


def build(program, out, pins, commit):
    out.mkdir(parents=True, exist_ok=True)
    filename = NAME + ".zip"
    if (out / NAME).exists() or (out / filename).exists():
        raise ValueError("Choose an output folder without a previous package.")
    with tempfile.TemporaryDirectory(dir=out) as temp:
        folder = Path(temp) / NAME
        legal = folder / "Licences"
        legal.mkdir(parents=True)
        shutil.copyfile(program, folder / PROGRAM)
        shutil.copy(HERE / "START HERE.txt", folder)
        shutil.copy(HERE.parent / "LICENSE", legal)
        for part in FILES:
            unpack(part, pins[part], folder)
        versions = {"program": {"version": notices(legal), "commit": commit}, **pins}
        (folder / "versions.json").write_bytes((json.dumps(versions, indent=2, sort_keys=True) + "\n").encode())
        archive = Path(temp) / filename
        (folder / "SHA256SUMS").write_bytes(seal(folder, archive))
        folder.rename(out / NAME)
        try:
            archive.rename(out / filename)
        except BaseException:
            (out / NAME).rename(folder)
            raise


if __name__ == "__main__":
    try:
        match sys.argv[1:]:
            case ["build", program, out]:
                commit = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
                build(Path(program), Path(out), json.loads((HERE / "engines.json").read_bytes()), commit)
            case ["signed", out]:
                signed(Path(out))
            case ["check", folder]:
                verify(Path(folder))
                check_dlls(Path(folder))
            case _:
                sys.exit(__doc__)
    except (OSError, ValueError, struct.error, zipfile.BadZipFile, subprocess.CalledProcessError) as error:
        sys.exit(str(error))

"""What is newer than what this program is built from, and which known holes are in it.

`python scripts/updates.py` prints a text for people, and nothing when there is nothing to say.
It needs Git, Python 3.11 and `cargo audit`, and looks at GitHub, crates.io and PyPI. It changes
nothing: each update is a pull request of its own, with its tests and its review.
"""

import json
import re
import subprocess
import sys
import tomllib
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# Programs this one starts but does not contain, with the version it was last tried with.
TRIED = {
    "https://github.com/gpt-cmdr/ras-commander-fast-unsteady": "0.7.0",
    "ras-commander": "0.128.0",
}


def number(version: str) -> tuple[int, ...] | None:
    """The numbers of a released version, or nothing for one that is not finished."""
    found = re.fullmatch(r"v?(\d+(?:\.\d+)*)(?:\+.*)?", version.strip())
    return tuple(map(int, found[1].split("."))) if found else None


def newer(ours: str, others: list[str]) -> str | None:
    """The highest finished version that is higher than ours."""
    finished = [v for v in others if number(v)]
    best = max(finished, key=number, default=None)
    return best if best and number(best) > (number(ours) or ()) else None


def declared(manifests: list[dict], lock: dict) -> tuple[dict[str, str], dict[str, str]]:
    """What the program itself asks for: versions from crates.io, and tags of repositories."""
    crates, repositories = {}, {}
    locked: dict[str, list[str]] = {}
    for package in lock["package"]:
        if "crates.io" in package.get("source", ""):
            locked.setdefault(package["name"], []).append(package["version"])
    for manifest in manifests:
        tables = [manifest.get("workspace", {}), manifest, *manifest.get("target", {}).values()]
        for table in tables:
            for kind in ("dependencies", "dev-dependencies", "build-dependencies"):
                for name, wanted in table.get(kind, {}).items():
                    wanted = wanted if isinstance(wanted, dict) else {"version": wanted}
                    if "git" in wanted:
                        repositories[wanted["git"]] = wanted.get("tag", "no tag")
                    elif "version" in wanted:
                        # Another library may bring an older copy of the same one; ours is what counts.
                        asked = number(wanted["version"].lstrip("=^~ ")) or ()
                        ours = [v for v in locked.get(name, []) if (number(v) or ())[: len(asked)] == asked]
                        if ours:
                            crates[name] = max(ours, key=number)
    return crates, repositories


def holes(audit: dict) -> list[str]:
    """Known security holes. Notices such as "nobody looks after this any more" are only counted."""
    lines = []
    for found in audit["vulnerabilities"]["list"]:
        advisory, package = found["advisory"], found["package"]
        fixed = " or ".join(found["versions"]["patched"]) or "no version yet"
        lines.append(
            f"- **{package['name']} {package['version']}**: {advisory['title']} "
            f"([{advisory['id']}](https://rustsec.org/advisories/{advisory['id']}.html)). Fixed in {fixed}."
        )
    return lines


def report(holes: list[str], notices: int, updates: list[str]) -> str:
    text = ""
    if holes:
        text += "## Known security holes\n\n" + "\n".join(holes) + "\n\n"
    if updates:
        text += "## Newer versions\n\n" + "\n".join(updates) + "\n\n"
    if text and notices:
        text += f"`cargo audit` has {notices} more notices, such as libraries that nobody looks after any more.\n\n"
    if text:
        text += (
            "What fits together goes into one pull request, with the tests and the review of any other change. "
            "RustGIS, egui and eframe belong together. This text is written anew every week, and the issue is "
            "closed when nothing is left.\n"
        )
    return text


def read(address: str) -> str:
    request = urllib.request.Request(address, headers={"User-Agent": "weekly-look"})
    with urllib.request.urlopen(request, timeout=60) as answer:
        return answer.read().decode()


def tags(repository: str) -> list[str]:
    out = subprocess.run(["git", "ls-remote", "--tags", "--refs", repository], capture_output=True, text=True, check=True)
    return [line.rsplit("/", 1)[1] for line in out.stdout.splitlines()]


def on_crates_io(name: str) -> list[str]:
    folder = {1: "1", 2: "2", 3: f"3/{name[0]}"}.get(len(name), f"{name[:2]}/{name[2:4]}")
    lines = read(f"https://index.crates.io/{folder}/{name}").splitlines()
    return [v["vers"] for v in map(json.loads, lines) if not v["yanked"]]


def on_pypi(name: str) -> list[str]:
    releases = json.loads(read(f"https://pypi.org/pypi/{name}/json"))["releases"]
    return [v for v, files in releases.items() if any(not f["yanked"] for f in files)]


def main() -> None:
    sys.stdout.reconfigure(encoding="utf-8")
    manifests = [tomllib.loads(p.read_text("utf-8")) for p in [ROOT / "Cargo.toml", *ROOT.glob("crates/*/Cargo.toml")]]
    crates, repositories = declared(manifests, tomllib.loads((ROOT / "Cargo.lock").read_text("utf-8")))
    updates = []
    for repository, ours in repositories.items():
        if new := newer(ours, tags(repository)):
            updates.append(f"- {repository}: **{new}**, we use {ours}")
    for name, ours in sorted(crates.items()):
        if new := newer(ours, on_crates_io(name)):
            updates.append(f"- [{name}](https://crates.io/crates/{name}): **{new}**, we use {ours}")
    for name, ours in TRIED.items():
        if new := newer(ours, tags(name) if "/" in name else on_pypi(name)):
            updates.append(f"- {name}: **{new}**, last tried with {ours} (`TRIED` in `scripts/updates.py`)")
    # It ends with 1 when it finds something, and then has an answer all the same.
    audit = subprocess.run(["cargo", "audit", "--json"], capture_output=True, text=True, encoding="utf-8", cwd=ROOT)
    if not audit.stdout.strip():
        sys.exit(f"cargo audit gave no answer: {audit.stderr.strip()}")
    audit = json.loads(audit.stdout)
    print(report(holes(audit), sum(map(len, audit["warnings"].values())), updates), end="")


if __name__ == "__main__":
    main()

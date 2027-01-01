"""What is newer than what this program is built from, and which known holes are in it.

`python scripts/updates.py` prints a text for people, and nothing when there is nothing to say.
It needs Git, Cargo with `cargo audit`, and looks at GitHub, crates.io and PyPI. It changes nothing:
each update is a pull request of its own, with its tests and its review. When a source gives no usable
answer, it ends with an error: silence would read as "nothing new".
"""

import json
import os
import re
import subprocess
import sys
import urllib.request
from datetime import date
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

ROOT = Path(__file__).resolve().parent.parent

# Programs this one starts but does not contain, with the version it was last tried with.
TRIED = {
    "https://github.com/gpt-cmdr/ras-commander-fast-unsteady": "0.7.2",
    "ras-commander": "0.128.0",
}


def number(version: str) -> tuple[int, ...] | None:
    """The numbers of a released version, or nothing for one that is not finished. 1 is 1.0.0."""
    found = re.fullmatch(r"v?(\d+(?:\.\d+)*)(?:\+.*)?", version.strip())
    return tuple(map(int, re.sub(r"(\.0+)+$", "", found[1]).split("."))) if found else None


def newer(ours: str, others: list[str]) -> str | None:
    """The highest finished version that is higher than ours."""
    finished = [v for v in others if number(v)]
    if not finished:
        raise ValueError(f"no finished version among {others[:5]}, we use {ours}")
    best = max(finished, key=number)
    # The finished 0.8.0 is newer than our 0.8.0-rc.1.
    begun = re.match(r"v?\d+(\.\d+)*", ours)
    behind = number(best) >= number(begun[0]) if begun and not number(ours) else number(best) > (number(ours) or ())
    return best if behind else None


def used(metadata: dict) -> tuple[dict[str, str], dict[str, str]]:
    """What our own crates ask for, as Cargo resolved it: versions from crates.io, and tags of repositories."""
    crates, repositories = {}, {}
    packages = {p["id"]: p for p in metadata["packages"]}
    for node in metadata["resolve"]["nodes"]:
        if node["id"] not in metadata["workspace_members"]:
            continue
        for package in (packages[d["pkg"]] for d in node["deps"]):
            source = package["source"] or ""
            if source.startswith("git+"):
                address = urlsplit(source.removeprefix("git+"))
                tag = parse_qs(address.query).get("tag", ["no tag"])[0]
                repositories[address._replace(query="", fragment="").geturl()] = tag
            elif "crates.io" in source:
                name, version = package["name"], package["version"]
                # Where two of our crates differ, the older one counts.
                crates[name] = min(version, crates.get(name, version), key=lambda v: number(v) or ())
    return crates, repositories


def holes(audit: dict) -> list[str]:
    """Known security holes. Notices, such as "nobody looks after this any more", are only counted."""
    lines = []
    for found in audit["vulnerabilities"]["list"]:
        advisory, package = found["advisory"], found["package"]
        fixed = " or ".join(found["versions"]["patched"]) or "no version yet"
        lines.append(
            f"- **{package['name']} {package['version']}**: {advisory['title']} "
            f"([{advisory['id']}](https://rustsec.org/advisories/{advisory['id']}.html)). Fixed in {fixed}."
        )
    return lines


def report(holes: list[str], notices: dict[str, int], updates: list[str]) -> str:
    text = ""
    if holes:
        text += "## Known security holes\n\n" + "\n".join(holes) + "\n\n"
    if updates:
        text += "## Newer versions\n\n" + "\n".join(updates) + "\n\n"
    if text and notices:
        kinds = ", ".join(f"{count} {kind}" for kind, count in sorted(notices.items()))
        text += f"`cargo audit` also has notices about libraries: {kinds}.\n\n"
    if text:
        text += (
            "What fits together goes into one pull request, with the tests and the review of any other change. "
            "RustGIS, egui and eframe belong together. This text is written anew every week, last on "
            f"{date.today()}, and the issue is closed when nothing is left.\n"
        )
    return text


def read(address: str) -> str:
    request = urllib.request.Request(address, headers={"User-Agent": "weekly-look"})
    with urllib.request.urlopen(request, timeout=60) as answer:
        return answer.read().decode()


def tags(repository: str) -> list[str]:
    ask = ["git", "-c", "credential.helper=", "ls-remote", "--tags", "--refs", repository]
    alone = {"env": {**os.environ, "GIT_TERMINAL_PROMPT": "0"}, "stdin": subprocess.DEVNULL, "timeout": 60}
    out = subprocess.run(ask, capture_output=True, text=True, check=True, **alone)
    return [line.split("\t")[1].removeprefix("refs/tags/") for line in out.stdout.splitlines()]


def on_crates_io(name: str) -> list[str]:
    name = name.lower()
    folder = {1: "1", 2: "2", 3: f"3/{name[0]}"}.get(len(name), f"{name[:2]}/{name[2:4]}")
    lines = read(f"https://index.crates.io/{folder}/{name}").splitlines()
    return [v["vers"] for v in map(json.loads, lines) if not v["yanked"]]


def on_pypi(name: str) -> list[str]:
    releases = json.loads(read(f"https://pypi.org/pypi/{name}/json"))["releases"]
    return [v for v, files in releases.items() if any(not f["yanked"] for f in files)]


def cargo(*what: str) -> dict:
    """What Cargo answers. `audit` ends with 1 when it finds something, and has an answer all the same."""
    out = subprocess.run(["cargo", *what], capture_output=True, text=True, encoding="utf-8", cwd=ROOT)
    if not out.stdout.strip():
        raise ValueError(f"cargo {what[0]} gave no answer: {out.stderr.strip()}")
    return json.loads(out.stdout)


def main() -> None:
    sys.stdout.reconfigure(encoding="utf-8")
    crates, repositories = used(cargo("metadata", "--format-version", "1", "--locked"))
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
    audit = cargo("audit", "--json")
    notices = {kind: len(found) for kind, found in audit["warnings"].items()}
    print(report(holes(audit), notices, updates), end="")


if __name__ == "__main__":
    main()

"""The checks that need no Rust. `python scripts/checks.py public|changelog|review|last-code`

public      nothing private and no model data is in the repository, in any commit of a change or in
            its text
changelog   a change to the program says what it means for the people who use it
review      an agent of another provider has accepted exactly the code that is about to be merged
last-code   prints the newest commit that is more than this change's review receipt

They need Git and Python 3.11, nothing else. BASE is the branch a change is merged into
(`origin/main` by default) and PR_NUMBER the number of its pull request.

They guard against mistakes, not against somebody who may write here and wants to get around them.
"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path

# Names that stand for anybody.
NOBODY = {"public", "default", "name", "you", "someone", "user", "username", "runner", "me"}
PERSON = re.compile(r"(?i)(?:\b[a-z]:|(?<![\w.])(?:/mnt)?/[a-z]|(?<![\w./]))[\\/]+(?:users|home)[\\/]+([\w.-]+)")

# What must never be public, by a name for the report, which does not repeat what was found.
PRIVATE = {
    "a network folder": r"(?<![\w:.\\])\\{2,4}(?!server\b)[A-Za-z][\w-]{2,}\\{1,2}[\w$]",
    "an address in a private network": r"(?i)(?<![\d.v])(?<!version )(?:192\.168|10\.\d{1,3}|172\.(?:1[6-9]|2\d|3[01]))\.\d{1,3}\.\d{1,3}(?!\.?\d)",
    "an e-mail address": r"(?i)(?<![\w.+-])(?!git@|noreply@)[\w.+-]+@(?!example\.|users\.noreply\.)[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,}\b",
    "a key or token": r"(?<![A-Za-z0-9])(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_\w{20,}|glpat-[\w-]{16,}|pypi-[\w-]{20,}|sk-[\w-]{20,}|AKIA[0-9A-Z]{16})|-----BEGIN [A-Z ]*PRIVATE KEY-----",
}

# Files of models. Made-up ones for tests are small and lie in a folder `tests/data`.
MODEL_DATA = re.compile(r"(?i)\.(hdf|h5|dss|prj|rasmap|tiff?|vrt|flt|gpkg|shp|dbf|[a-z]\d\d|zip|7z)$")
LARGEST_MODEL_FILE = 64 * 1024

# The companies that make the models. The same model from another subscription is the same family.
FAMILIES = {"alibaba", "anthropic", "deepseek", "google", "meta", "mistral", "moonshot", "openai", "xai", "zhipu"}
SEVERITIES = {"blocker", "major", "minor"}
OUTCOMES = {"fixed", "withdrawn", "later"}
MOST_ROUNDS = 3


def git(*args, stdin=None, text=True):
    out = subprocess.run(["git", *args], check=True, capture_output=True, input=stdin).stdout
    return out.decode("utf-8", "replace") if text else out


def base():
    return git("merge-base", os.environ.get("BASE") or "origin/main", "HEAD").strip()


def pr_number():
    number = os.environ.get("PR_NUMBER", "")
    if not re.fullmatch(r"[1-9]\d*", number):
        sys.exit("PR_NUMBER is not set to the number of the pull request")
    return int(number)


def receipt_name():
    return f"reviews/{pr_number()}.json"


def changed(first, last):
    """The files that differ, with their kind before and after. Nothing Git is told to ignore."""
    raw = git("diff-tree", "-r", "-z", "--raw", "--no-renames", "--ignore-submodules=none", first, last)
    fields = raw.split("\0")
    return {name: how.lstrip(":").split() for how, name in zip(fields[::2], fields[1::2])}


# public


def private_in(text, words=()):
    """What `text` holds that must not be public, by name."""
    found = [name for name, pattern in PRIVATE.items() if re.search(pattern, text)]
    if any(m.group(1).lower().rstrip(".") not in NOBODY for m in PERSON.finditer(text)):
        found.append("a folder of a person")
    if any(re.search(rf"(?<![a-z0-9]){re.escape(w)}(?![a-z0-9])", text.lower()) for w in words):
        found.append("a word from the private list")
    return found


def private_words():
    """Names that may not even be listed here: one per line in the file PRIVATE_WORDS_FILE names."""
    path = os.environ.get("PRIVATE_WORDS_FILE")
    if not path:
        return []
    lines = Path(path).read_text(encoding="utf-8").splitlines()
    return [w.strip().lower() for w in lines if w.strip() and not w.startswith("#")]


def file_problems(number, name, data, words):
    """What is wrong with one file. A name that is itself private is not repeated."""
    hidden = private_in(name, words)
    shown = f"file {number} (its name is private)" if hidden else name
    out = [f"{shown}: the name holds {what}" for what in hidden]
    if MODEL_DATA.search(name):
        if "/tests/data/" not in f"/{name}":
            out.append(f"{shown}: a model file outside tests/data")
        elif len(data) > LARGEST_MODEL_FILE:
            out.append(f"{shown}: model data of {len(data) // 1024} KB")
    # Text in a binary file counts too: an HDF file can hold the folder it was made in, also as UTF-16.
    texts = [data, data.replace(b"\0", b"")] if b"\0" in data else [data]
    for text in texts:
        for line, content in enumerate(text.decode("utf-8", "replace").splitlines(), 1):
            out += [f"{shown}:{line}: {what}" for what in private_in(content, words)]
    return list(dict.fromkeys(out))


def files_of_commits(first):
    """Every file as it was in any commit since `first`, also those a later commit removed."""
    names = {}
    for line in git("rev-list", "--objects", f"{first}..HEAD").splitlines():
        sha, _, name = line.partition(" ")
        if name:
            names[sha] = name
    data = git("cat-file", "--batch", stdin="\n".join(names).encode(), text=False)
    at = 0
    while at < len(data):
        end = data.index(b"\n", at)
        sha, kind, size = data[at:end].decode().split()
        if kind == "blob":
            yield names[sha], data[end + 1 : end + 1 + int(size)]
        at = end + int(size) + 2


def check_public():
    words, first, problems = private_words(), base(), []
    here = git("ls-files", "--cached", "--others", "--exclude-standard", "-z").split("\0")
    for number, name in enumerate(here, 1):
        if name and Path(name).is_file():
            problems += file_problems(number, name, Path(name).read_bytes(), words)
    for number, (name, data) in enumerate(files_of_commits(first), 1):
        found = file_problems(number, name, data, words)
        problems += [f"in a commit: {p}" for p in found if p not in problems]
    texts = {
        "a commit message": git("log", "--format=%B", f"{first}..HEAD"),
        "the pull request": os.environ.get("PR_TEXT", ""),
    }
    for where, text in texts.items():
        problems += [f"{where}: {what}" for what in private_in(text, words)]
    return problems


# changelog


def check_changelog():
    program = [n for n in changed(base(), "HEAD") if re.match(r"crates/.*/src/|skills/", n)]
    entry = Path(f"changelog.d/{pr_number()}.md")
    if program and not (entry.is_file() and entry.read_text(encoding="utf-8").strip()):
        return [f"{entry.as_posix()} is missing: say in a sentence or two what changes for the user"]
    return []


# review


def is_text(value):
    return isinstance(value, str) and bool(value.strip())


def is_texts(value):
    return isinstance(value, list) and bool(value) and all(map(is_text, value))


def receipt_problems(receipt, number, files):
    """What is wrong with a receipt in itself. `files` are the files the change touches."""
    out = []

    def need(ok, message):
        if not ok:
            out.append(message)
        return ok

    def objects(key):
        value = receipt.get(key)
        good = isinstance(value, list) and all(isinstance(v, dict) for v in value)
        return value if need(good, f"{key} is not a list of objects") else []

    def maker(who, what):
        family = who.get("family")
        known = isinstance(family, str) and family in FAMILIES
        need(known, f"{what}: the family is not one of {', '.join(sorted(FAMILIES))}")
        need(is_text(who.get("model")), f"{what}: the model is missing")
        return family if known else None

    if not isinstance(receipt, dict):
        return ["the receipt is not an object"]
    need(type(receipt.get("schema")) is int and receipt["schema"] == 1, "schema is not 1")
    mine = type(receipt.get("pull_request")) is int and receipt["pull_request"] == number
    need(mine, f"it is not for pull request {number}")
    builder = receipt.get("builder")
    family = maker(builder if isinstance(builder, dict) else {}, "builder")
    reviewers = objects("reviewers")
    need(reviewers, "no reviewer is named")
    for i, r in enumerate(reviewers, 1):
        who = f"reviewer {i}"
        need(is_text(r.get("lane")), f"{who}: the lane is missing")
        need(maker(r, who) != family, f"{who}: belongs to the builder's own family")
        need(r.get("fresh_context") is True, f"{who}: did not start fresh")
        need(r.get("verdict") == "accept", f"{who}: the verdict is not 'accept'")
        need(is_texts(r.get("ran")), f"{who}: ran is not a list of what the reviewer ran")
        need(is_texts(r.get("tried_to_break")), f"{who}: tried_to_break is not a list of attacks")
    rounds = receipt.get("rounds")
    need(type(rounds) is int and 1 <= rounds <= MOST_ROUNDS, f"rounds is not 1 to {MOST_ROUNDS}")
    for i, f in enumerate(objects("findings"), 1):
        severity, outcome = f.get("severity"), f.get("outcome")
        need(is_text(f.get("summary")), f"finding {i}: the summary is missing")
        need(is_text(severity) and severity in SEVERITIES, f"finding {i}: unknown severity")
        need(is_text(outcome) and outcome in OUTCOMES, f"finding {i}: unknown outcome")
        need(outcome == "fixed" or is_text(f.get("why")), f"finding {i}: no reason why it is not fixed")
        need(outcome != "later" or severity == "minor", f"finding {i}: only a minor one can wait")
    need(is_text(receipt.get("not_checked")), "not_checked is empty: say what nobody looked at")
    read = receipt.get("files_reviewed")
    if need(is_texts(read), "files_reviewed is not a list of files"):
        missing = sorted(set(files) - set(read))
        need(not missing, "not reviewed: " + ", ".join(missing))
    return out


def check_review():
    name, number = receipt_name(), pr_number()
    if not Path(name).is_file():
        return [f"{name} is missing: nobody of another provider has accepted this change yet"]
    try:
        receipt = json.loads(Path(name).read_text(encoding="utf-8"))
    except ValueError:
        return [f"{name} is not JSON"]
    first = base()
    problems = receipt_problems(receipt, number, [n for n in changed(first, "HEAD") if n != name])
    commit = receipt.get("reviewed_commit") if isinstance(receipt, dict) else None
    ours = git("rev-list", f"{first}..HEAD").split()
    if commit not in ours:
        return [*problems, "reviewed_commit is not the full SHA of a commit of this change"]
    # Whole trees are compared, so nothing can hide. Merging main in needs another look as well.
    later = changed(commit, "HEAD")
    kind = later.pop(name, None)
    if kind and kind[1] != "100644":
        problems.append(f"{name} is not an ordinary file")
    if later:
        problems.append("changed after the review: " + ", ".join(sorted(later)))
    return problems


def last_code():
    """The newest commit that does more than add or change this pull request's receipt."""
    commit, name = git("rev-parse", "HEAD").strip(), receipt_name()
    while True:
        parents = git("rev-list", "--parents", "-n", "1", commit).split()[1:]
        if len(parents) != 1 or set(changed(parents[0], commit)) != {name}:
            return commit
        commit = parents[0]


def main():
    what = sys.argv[1] if len(sys.argv) == 2 else ""
    if what == "last-code":
        print(last_code())
        return
    checks = {"public": check_public, "changelog": check_changelog, "review": check_review}
    if what not in checks:
        sys.exit(__doc__)
    problems = checks[what]()
    for p in problems:
        print(p)
    if problems:
        sys.exit(1)
    print(f"{what}: nothing found")


if __name__ == "__main__":
    main()

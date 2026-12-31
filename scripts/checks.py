"""The checks that need no Rust. `python scripts/checks.py public|changelog|review|code [commit]`

public      nothing private and no model data is in the repository, in any commit of a change or in
            the title, text and branch name of its pull request
changelog   a change to the program says what it means for the people who use it
review      an agent of another provider has accepted exactly the code that is about to be merged
code        prints a fingerprint of all the builds look at: the same one needs no second build

They need Git and Python 3.11, nothing else. BASE is the branch a change is merged into
(`origin/main` by default) and PR_NUMBER the number of its pull request.

They guard against mistakes, not against somebody who may write here and wants to get around them.
"""

import hashlib
import ipaddress
import json
import os
import re
import subprocess
import sys
from pathlib import Path

# Names that stand for anybody. A folder may have spaces in its name, so it goes on to the next
# separator, quote or end of line; in the middle of a sentence only its first word counts.
NOBODY = {"public", "default", "name", "you", "someone", "user", "username", "runner", "me"}
PERSON = re.compile(
    r"(?im)(?:\b[a-z]:|(?<![\w.])(?:/mnt)?/[a-z]|(?<![\w./]))[\\/]+(?:users|home)[\\/]+"
    r"([\w.-]+(?: [\w.-]+){0,3}(?=[\\/\"'`]|$)|[\w.-]+)"
)

# Addresses inside an office, a home or a private network over the internet.
ADDRESS = re.compile(
    r"(?i)(?<![\d.v])(?<!version )\d{1,3}(?:\.\d{1,3}){3}(?!\.?\d)"
    r"|(?<![\w:.])[0-9a-f]{1,4}(?::[0-9a-f]{0,4}){2,7}(?![\w:])"
)
NETWORKS = [
    ipaddress.ip_network(n)
    for n in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "100.64.0.0/10", "fc00::/7", "fe80::/10")
]

# What must never be public, by a name for the report, which does not repeat what was found.
# A network folder is written with two backslashes and then one, or in code with four and then two.
HOST = r"(?!(?:server|localhost|wsl\.localhost)\\)[A-Za-z0-9][\w.-]+"
PRIVATE = {
    "a network folder": rf"(?<![\w:.\\])(?:\\\\(?:\?\\UNC\\)?{HOST}\\(?!\\)[\w$]|\\{{4}}(?:\?\\\\UNC\\\\)?{HOST}\\\\[\w$])",
    "an e-mail address": r"(?i)(?<![\w.+-])(?!git@github\.com\b|noreply@(?:anthropic|github)\.com\b)[\w.+-]+@(?!example\.(?:com|org|net)\b|users\.noreply\.github\.com\b|\dx\.)[a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,}\b",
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

# Texts for people, which no build and no Rust test looks at. Only plain files with short, simple
# names: whether Windows can store any other name is for a build to find out.
TEXTS = re.compile(
    rb"100644 blob \w+\t(changelog\.d|docs|reviews)/"
    rb"(?!(?i:con|prn|aux|nul|com\d|lpt\d)\.)[\w-]{1,60}\.(md|json)"
)


def git(*args, stdin=None, text=True):
    out = subprocess.run(["git", *args], check=True, capture_output=True, input=stdin).stdout
    return out.decode("utf-8", "replace") if text else out


def main_branch():
    return os.environ.get("BASE") or "origin/main"


def base():
    return git("merge-base", main_branch(), "HEAD").strip()


def pr_number():
    number = os.environ.get("PR_NUMBER", "")
    if not re.fullmatch(r"[1-9]\d*", number):
        sys.exit("PR_NUMBER is not set to the number of the pull request")
    return int(number)


def receipt_name():
    return f"reviews/{pr_number()}.json"


def entries(raw):
    """(name, kind and content before and after) of Git's list of changes, which ends names with a zero."""
    fields = raw.split("\0")
    return [(name, how.lstrip(":").split()) for how, name in zip(fields[::2], fields[1::2])]


# Every difference, with full identities. Nothing Git is told to ignore, and no guess at renames.
DIFF = ["diff-tree", "-r", "-z", "--raw", "--no-renames", "--no-abbrev", "--ignore-submodules=none"]


def changed(first, last):
    """The files that differ, with their kind and content before and after."""
    return dict(entries(git(*DIFF, first, last)))


# public


def is_private_address(text):
    try:
        address = ipaddress.ip_address(text)
    except ValueError:
        return False
    return any(address in n and address != n.network_address for n in NETWORKS)


def private_in(text, words=()):
    """What `text` holds that must not be public, by name."""
    found = [name for name, pattern in PRIVATE.items() if re.search(pattern, text)]
    if any(is_private_address(m.group()) for m in ADDRESS.finditer(text)):
        found.append("an address in a private network")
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


def shown(name, words):
    """A file's name for a report, which is public: only its folder when the name itself is private."""
    folders = name.split("/")
    while folders and private_in("/".join(folders), words):
        folders.pop()
    known = "/".join(folders)
    return name if known == name else f"{known}/(a private name)".lstrip("/")


def content_problems(data, words):
    # Text in a binary file counts too: an HDF file can hold the folder it was made in, also as UTF-16.
    texts = [data, data.replace(b"\0", b"")] if b"\0" in data else [data]
    out = []
    for text in texts:
        for line, content in enumerate(text.decode("utf-8", "replace").splitlines(), 1):
            out += [f"{line}: {what}" for what in private_in(content, words)]
    return out


def file_problems(name, data, words, inside=None):
    """What is wrong with one file. `inside` is what is wrong with its content, when that is known."""
    where = shown(name, words)
    out = [f"{where}: the name holds {what}" for what in private_in(name, words)]
    if MODEL_DATA.search(name):
        if "/tests/data/" not in f"/{name}":
            out.append(f"{where}: a model file outside tests/data")
        elif len(data) > LARGEST_MODEL_FILE:
            out.append(f"{where}: model data of {len(data) // 1024} KB")
    out += [f"{where}:{p}" for p in (content_problems(data, words) if inside is None else inside)]
    return list(dict.fromkeys(out))


def contents(identities):
    """The content of each of these files, by its identity in Git."""
    data = git("cat-file", "--batch", stdin="\n".join(identities).encode(), text=False)
    at = 0
    while at < len(data):
        end = data.index(b"\n", at)
        sha, _, size = data[at:end].decode().split()
        yield sha, data[end + 1 : end + 1 + int(size)]
        at = end + int(size) + 2


def commit_problems(first, words):
    """What is wrong with any file in any commit since `first`, also with those a later one removed.

    Git lists each content once, under one name, so the names are taken from what each commit changed.
    """
    commits = git("rev-list", f"{first}..HEAD")
    if not commits:
        return []
    raw = git(*DIFF, "--stdin", "--root", "-m", "--no-commit-id", stdin=commits.encode())
    names = {}
    for name, (_, kind, _, sha, _) in entries(raw):
        if kind not in ("000000", "160000"):  # removed, or a commit of another repository
            names.setdefault(sha, {})[name] = None
    out = []
    for sha, data in contents(names) if names else ():
        inside = content_problems(data, words)
        out += [p for name in names[sha] for p in file_problems(name, data, words, inside)]
    return out


def pull_request_text():
    """What people wrote on GitHub. It comes from GitHub's own file: a variable would show in the log."""
    path = os.environ.get("GITHUB_EVENT_PATH")
    event = json.loads(Path(path).read_text(encoding="utf-8")) if path else {}
    about = event.get("pull_request") or {"title": "", "body": "", "head": {"ref": ""}}
    text = "\n".join([about["title"], about["body"] or "", about["head"]["ref"]])
    return "\n".join(line.rstrip() for line in text.splitlines())


def check_public():
    words, first, problems = private_words(), base(), []
    for name in git("ls-files", "--cached", "--others", "--exclude-standard", "-z").split("\0"):
        if name and Path(name).is_file():
            problems += file_problems(name, Path(name).read_bytes(), words)
    problems += [f"in a commit: {p}" for p in commit_problems(first, words) if p not in problems]
    texts = {
        "a commit message": git("log", "--format=%B", f"{first}..HEAD"),
        "the pull request": pull_request_text(),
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
        if outcome == "later":
            need(severity == "minor", f"finding {i}: only a minor one can wait")
            issue = f.get("issue")
            need(type(issue) is int and issue > 0, f"finding {i}: no issue says that it waits")
    need(is_text(receipt.get("not_checked")), "not_checked is empty: say what nobody looked at")
    read = receipt.get("files_reviewed")
    if need(is_texts(read), "files_reviewed is not a list of files"):
        missing = set(files) - set(read)
        need(not missing, "not reviewed: " + listed(missing))
    return out


def listed(names):
    words = private_words()
    return ", ".join(sorted({shown(n, words) for n in names}))


def each_key_once(pairs):
    out = dict(pairs)
    if len(out) != len(pairs):
        raise ValueError("a key is there twice")
    return out


def put_together(commit, main):
    """The files Git makes of a commit and main by itself, or None if the two are in conflict."""
    made = subprocess.run(["git", "merge-tree", "--write-tree", main, commit], capture_output=True)
    return made.stdout.decode().strip() if made.returncode == 0 else None


def check_review():
    name, number = receipt_name(), pr_number()
    # GitHub merges a change that was built on another one into that one's branch, also when that
    # branch has long been merged. It would look merged, and main would not have it.
    into = os.environ.get("GITHUB_BASE_REF") or "main"
    if into != "main":
        return [f"this pull request goes into {into}, not into main: change its target, then push again"]
    if not Path(name).is_file():
        return [f"{name} is missing: nobody of another provider has accepted this change yet"]
    try:
        receipt = json.loads(Path(name).read_text(encoding="utf-8"), object_pairs_hook=each_key_once)
    except ValueError as e:
        return [f"{name} can't be read: {e}"]
    main = base()
    commit = receipt.get("reviewed_commit") if isinstance(receipt, dict) else None
    known = commit in git("rev-list", f"{main}..HEAD").split()
    seen = commit if known else "HEAD"
    files = changed(git("merge-base", main_branch(), seen).strip(), seen)
    problems = receipt_problems(receipt, number, [n for n in files if n != name])
    if not known:
        return [*problems, "reviewed_commit is not the full SHA of a commit of this change"]
    kind = git("ls-tree", "HEAD", "--", name).split()[:1]
    if kind != ["100644"]:
        problems.append(f"{name} is not an ordinary file")
    # What is about to be merged has to be the reviewed code and today's main, put together by Git alone.
    # That GitHub's own merge would do as well, and the builds and tests try the two together.
    # With more than one common ancestor Git also takes in what the reviewer had no reason to look at.
    code = put_together(commit, main)
    if len(git("merge-base", "--all", main, commit).split()) > 1:
        why = "the reviewed code and main have several common ancestors"
        problems.append(f"{why}: the merge needs its own review")
    elif code is None:
        problems.append("the reviewed code and main are in conflict: the merge needs its own review")
    elif later := set(changed(code, "HEAD")) - {name}:
        problems.append(f"changed after the review: {listed(later)}")
    return problems


def code(commit="HEAD"):
    """A fingerprint of everything the builds and tests look at, whatever commits led there."""
    files = git("ls-tree", "-r", "-z", "--full-tree", commit, text=False).split(b"\0")
    seen = [f for f in files if not TEXTS.fullmatch(f)]
    return hashlib.sha256(b"\0".join(seen)).hexdigest()


def main():
    if sys.argv[1:2] == ["code"]:
        print(code(*sys.argv[2:]))
        return
    what = sys.argv[1] if len(sys.argv) == 2 else ""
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

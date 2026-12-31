"""Breaks each rule of checks.py once: `python -m unittest discover -s scripts`."""

import copy
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import chdir
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parent))
import checks  # noqa: E402

GOOD = {
    "schema": 1,
    "pull_request": 7,
    "reviewed_commit": "",
    "builder": {"family": "openai", "model": "a"},
    "reviewers": [
        {
            "lane": "whole change",
            "family": "google",
            "model": "b",
            "fresh_context": True,
            "verdict": "accept",
            "ran": ["cargo test: 3 passed"],
            "tried_to_break": ["an empty file"],
        }
    ],
    "rounds": 1,
    "findings": [{"severity": "major", "summary": "a", "outcome": "fixed"}],
    "files_reviewed": ["crates/a/src/lib.rs"],
    "not_checked": "Linux",
}


class Private(unittest.TestCase):
    def test_what_is_private_is_found(self):
        slash, users, home = "\\", "Us" + "ers", "/ho" + "me/"
        for text, what in {
            rf"C:{slash}{users}{slash}janet.doe{slash}x": "folder of a person",
            rf"C:{slash}{users}{slash}Jane.Doe": "folder of a person",
            f"C:/{users}/janet/x": "folder of a person",
            f"/c/{users}/janet/x": "folder of a person",
            f"/{users}/janet/x": "folder of a person",
            f"C:{slash * 2}{users}{slash * 2}janet{slash * 2}x": "folder of a person",
            f"{home}janet/x": "folder of a person",
            f"in {home}Janet.": "folder of a person",
            f"C:{slash}{users}{slash}User Name{slash}x": "folder of a person",
            f'"C:{slash}{users}{slash}User Name"': "folder of a person",
            f"{slash * 2}nas01{slash}projects{slash}model{slash}a.txt": "network folder",
            f"{slash * 2}fs{slash}team{slash}folder": "network folder",
            f"{slash * 2}nas.corp.local{slash}jobs{slash}project": "network folder",
            f"{slash * 2}server-01{slash}jobs": "network folder",
            f"{slash * 2}?{slash}UNC{slash}nas01{slash}jobs": "network folder",
            f"{slash * 2}nas01{slash}a.txt": "network folder",
            f'"{slash * 4}nas01{slash * 2}a.txt"': "network folder",
            "ssh 192." + "168.1.20": "address",
            "at 192." + "168.1.20.": "address",
            "10." + "0.0.7": "address",
            "http://172." + "16.4.7:80": "address",
            "100." + "64.1.7": "address",
            "fd00" + ":1234::1": "address",
            "[fe80" + "::1]": "address",
            "janet" + "@firm.com": "e-mail",
            "janet" + "@firm.co.uk": "e-mail",
            "git" + "@firm.com": "e-mail",
            "noreply" + "@firm.com": "e-mail",
            "ghp_" + "a1" * 18: "key",
            "glpat-" + "a1" * 10: "key",
            "-----BEGIN RSA " + "PRIVATE KEY-----": "key",
        }.items():
            with self.subTest(text):
                self.assertTrue(any(what in f for f in checks.private_in(text)), checks.private_in(text))

    def test_what_is_public_is_not(self):
        for text in [
            r"C:\Models\Study\Study.prj",
            r"C:\Users\<name>\x",
            r"C:\Users\Public\Documents",
            "/home/runner/work",
            "https://example.com/users/guide",
            "crates/app/home/settings.rs",
            "git" + "@github.com:a/b.git",
            "Co-Authored-By: x <noreply@anthropic.com>",
            "someone@example.com",
            "actions/checkout@v7.0.1",
            "127.0.0.1:8080",
            "version 10.2.1",
            "version 10.0.190.45",
            r"\\?\C:\x",
            r"a\\b\\c",
            r"\\server\share",
            r'"\\folder\\file"',
            r'"\\?\\C:\\x"',
            "::1 and 2001:db8::1 at 12:30:45",
            "std::fs::read, f32::MAX",
            "300.168.1.20",
            "10.0.0.0/8",
            "icon@2x.png",
            "eframe@0.38",
            "mask-" + "a1" * 15,
        ]:
            with self.subTest(text):
                self.assertEqual(checks.private_in(text), [])

    def test_a_word_of_the_private_list_is_found_but_not_repeated(self):
        found = checks.private_in("results of the Muddy River model", ["muddy river"])
        self.assertEqual(found, ["a word from the private list"])
        self.assertEqual(checks.private_in("muddy rivers", ["muddy river"]), [])

    def test_a_private_file_name_is_not_repeated(self):
        name = "notes " + "janet" + "@firm.com.txt"
        found = checks.file_problems(name, b"ssh 192." + b"168.1.20", [])
        self.assertEqual(len(found), 2)
        self.assertNotIn("janet", " ".join(found))
        self.assertIn("docs/", checks.file_problems("docs/" + name, b"", [])[0])

    def test_text_of_two_bytes_a_letter_is_read(self):
        data = ("C:/" + "Users/janet").encode("utf-16")
        self.assertEqual(checks.file_problems("a.bin", data, []), ["a.bin:1: a folder of a person"])

    def test_model_files_are_small_and_with_the_tests(self):
        for name, size, message in [
            ("a.prj", 10, "outside tests/data"),
            ("models/a.rasmap", 10, "outside tests/data"),
            ("models/a.p01", 10, "outside tests/data"),
            ("crates/a/tests/data/a.hdf", 70000, "68 KB"),
        ]:
            with self.subTest(name):
                self.assertIn(message, " ".join(checks.file_problems(name, b"0" * size, [])))
        self.assertEqual(checks.file_problems("crates/a/tests/data/a.hdf", b"0" * 1000, []), [])


class Receipt(unittest.TestCase):
    def problems(self, **change):
        return checks.receipt_problems({**copy.deepcopy(GOOD), **change}, 7, ["crates/a/src/lib.rs"])

    def test_a_good_one_passes(self):
        self.assertEqual(self.problems(), [])
        later = {"severity": "minor", "summary": "a", "outcome": "later", "why": "rare", "issue": 3}
        self.assertEqual(self.problems(findings=[later]), [])
        self.assertEqual(self.problems(findings=[]), [])

    def test_each_rule_can_fail(self):
        def reviewer(**change):
            return [{**GOOD["reviewers"][0], **change}]

        def finding(**change):
            return [{**GOOD["findings"][0], **change}]

        for change, message in [
            ({"schema": 2}, "schema"),
            ({"schema": True}, "schema"),
            ({"pull_request": 8}, "not for pull request 7"),
            ({"pull_request": "7"}, "not for pull request 7"),
            ({"builder": {"family": "google", "model": "a"}}, "own family"),
            ({"builder": {}}, "builder: the family"),
            ({"builder": []}, "builder: the family"),
            ({"builder": {"family": "openai", "model": ["a"]}}, "builder: the model"),
            ({"reviewers": []}, "no reviewer"),
            ({"reviewers": {"family": "google"}}, "not a list of objects"),
            ({"reviewers": ["google"]}, "not a list of objects"),
            ({"reviewers": reviewer(family="Google")}, "the family is not one of"),
            ({"reviewers": reviewer(family="google ")}, "the family is not one of"),
            ({"reviewers": reviewer(family=["google"])}, "the family is not one of"),
            ({"reviewers": reviewer(fresh_context="yes")}, "fresh"),
            ({"reviewers": reviewer(verdict="revise")}, "not 'accept'"),
            ({"reviewers": reviewer(ran=[])}, "ran is not"),
            ({"reviewers": reviewer(ran=True)}, "ran is not"),
            ({"reviewers": reviewer(tried_to_break=[""])}, "tried_to_break is not"),
            ({"reviewers": reviewer(lane="")}, "the lane"),
            ({"reviewers": reviewer(model="")}, "the model"),
            ({"rounds": 4}, "rounds"),
            ({"rounds": 0}, "rounds"),
            ({"rounds": True}, "rounds"),
            ({"findings": finding(severity="small")}, "severity"),
            ({"findings": finding(severity=["major"])}, "severity"),
            ({"findings": finding(outcome="open")}, "outcome"),
            ({"findings": finding(outcome="withdrawn")}, "no reason"),
            ({"findings": finding(outcome="withdrawn", why=True)}, "no reason"),
            ({"findings": finding(outcome="later", why="busy", issue=3)}, "only a minor one"),
            ({"findings": finding(severity="minor", outcome="later", why="busy")}, "no issue"),
            ({"findings": finding(severity="minor", outcome="later", why="a", issue=True)}, "no issue"),
            ({"findings": None}, "findings is not"),
            ({"not_checked": ""}, "not_checked"),
            ({"files_reviewed": []}, "files_reviewed is not"),
            ({"files_reviewed": ["other"]}, "not reviewed: crates/a/src/lib.rs"),
        ]:
            with self.subTest(change):
                found = self.problems(**change)
                self.assertTrue(any(message in p for p in found), found)
        self.assertEqual(checks.receipt_problems([], 7, []), ["the receipt is not an object"])


class Repository(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(folder.cleanup)
        inside = chdir(folder.name)
        inside.__enter__()
        self.addCleanup(inside.__exit__, None, None, None)
        env = {"BASE": "main", "PR_NUMBER": "7", "PRIVATE_WORDS_FILE": "", "GITHUB_EVENT_PATH": ""}
        env["GITHUB_BASE_REF"] = "main"
        env |= {f"GIT_{who}_{what}": "x" for who in ("AUTHOR", "COMMITTER") for what in ("NAME", "EMAIL")}
        env |= {"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
        changed = mock.patch.dict(os.environ, env)
        changed.start()
        self.addCleanup(changed.stop)
        checks.git("init", "-q", "-b", "main")
        self.lines = [f"line {i}" for i in range(40)]
        self.commit("crates/a/src/lib.rs", "\n".join(self.lines))
        checks.git("switch", "-q", "-c", "change")
        self.lines[30] = "changed"
        self.reviewed = self.commit("crates/a/src/lib.rs", "\n".join(self.lines))

    def commit(self, name, text, message="x"):
        path = Path(name)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8", newline="\n")
        checks.git("add", "-A")
        checks.git("commit", "-q", "-m", message)
        return checks.git("rev-parse", "HEAD").strip()

    def receipt(self, **change):
        text = json.dumps({**GOOD, "reviewed_commit": self.reviewed, **change})
        return self.commit("reviews/7.json", text)

    def test_a_change_waits_for_its_review(self):
        self.assertIn("is missing", checks.check_review()[0])
        self.receipt()
        self.assertEqual(checks.check_review(), [])

    def test_a_change_that_goes_elsewhere_than_into_main_waits(self):
        self.receipt()
        with mock.patch.dict(os.environ, GITHUB_BASE_REF="fix/below"):
            self.assertIn("into fix/below, not into main", " ".join(checks.check_review()))
        del os.environ["GITHUB_BASE_REF"]
        self.assertEqual(checks.check_review(), [])

    def test_a_key_that_is_there_twice_is_refused(self):
        good = json.dumps({**GOOD, "reviewed_commit": self.reviewed})
        for text in [
            good[:-1] + ', "findings": []}',
            good.replace('"verdict": "accept"', '"verdict": "revise", "verdict": "accept"'),
        ]:
            json.loads(text)
            self.commit("reviews/7.json", text)
            self.assertIn("twice", " ".join(checks.check_review()))

    def later(self):
        return [p for p in checks.check_review() if p.startswith("changed after the review")]

    def test_a_private_file_name_is_not_repeated_by_the_review(self):
        self.commit("docs/janet" + "@firm.com.txt", "x")
        self.receipt()
        found = " ".join(checks.check_review())
        self.assertIn("changed after the review: docs/", found)
        self.receipt(reviewed_commit=checks.git("rev-parse", "HEAD").strip())
        found += " ".join(checks.check_review())
        self.assertIn("not reviewed: docs/", found)
        self.assertNotIn("janet", found)

    def test_code_changed_after_the_review_is_found(self):
        self.receipt()
        self.commit("crates/a/src/lib.rs", "\n".join([*self.lines, "one more"]))
        self.assertEqual(self.later(), ["changed after the review: crates/a/src/lib.rs"])

    def test_a_change_moved_between_equal_lines_is_found(self):
        same = ["{", "    a", "}"] * 9
        self.commit("crates/a/src/lib.rs", "\n".join(same))
        self.reviewed = self.commit("crates/a/src/lib.rs", "\n".join([*same[:4], "    b", *same[5:]]))
        self.receipt()
        self.assertEqual(checks.check_review(), [])
        self.commit("crates/a/src/lib.rs", "\n".join([*same[:16], "    b", *same[17:]]))
        self.assertEqual(self.later(), ["changed after the review: crates/a/src/lib.rs"])

    def test_another_file_in_the_folder_of_reviews_is_code(self):
        self.receipt()
        self.commit("reviews/8.json", "{}")
        self.assertEqual(self.later(), ["changed after the review: reviews/8.json"])

    def test_a_binary_file_changed_after_the_review_is_found(self):
        Path("a.png").write_bytes(b"\0\1\2")
        self.reviewed = self.commit("x.txt", "x")
        self.receipt(files_reviewed=["a.png", "crates/a/src/lib.rs", "x.txt"])
        self.assertEqual(checks.check_review(), [])
        Path("a.png").write_bytes(b"\0\1\3")
        self.commit("reviews/7.json", Path("reviews/7.json").read_text())
        self.assertEqual(self.later(), ["changed after the review: a.png"])

    def test_a_submodule_git_is_told_to_ignore_is_found(self):
        text = '[submodule "m"]\n\tpath = m\n\turl = ./m\n\tignore = all\n'
        Path(".gitmodules").write_text(text, encoding="utf-8")
        link = ["update-index", "--add", "--cacheinfo"]
        checks.git(*link, f"160000,{self.reviewed},m")
        checks.git("add", ".gitmodules")
        checks.git("commit", "-q", "-m", "x")
        self.reviewed = checks.git("rev-parse", "HEAD").strip()
        text = json.dumps({**GOOD, "reviewed_commit": self.reviewed})
        Path("reviews").mkdir()
        Path("reviews/7.json").write_text(text, encoding="utf-8")
        checks.git("add", "reviews")
        checks.git(*link, f"160000,{'1' * 40},m")
        checks.git("commit", "-q", "-m", "x")
        self.assertEqual(self.later(), ["changed after the review: m"])

    def main_goes_on(self, name="crates/a/src/lib.rs", line=0):
        checks.git("switch", "-q", "main")
        lines = [f"line {i}" for i in range(40)]
        lines[line] = "changed on main"
        self.commit(name, "\n".join(lines))
        checks.git("switch", "-q", "change")

    def test_main_merged_in_by_git_alone_needs_no_other_look(self):
        self.receipt()
        for line in (0, 15):
            self.main_goes_on(line=line)
            checks.git("merge", "-q", "--no-edit", "main")
            self.assertEqual(checks.check_review(), [])
        self.receipt(rounds=2)
        self.assertEqual(checks.check_review(), [])

    def test_a_conflict_needs_another_look_whatever_came_of_it(self):
        """Git leaves some conflicts without marks: of binary files, and of files one side removed."""

        def both_change(name, ours, theirs):
            self.setUp()
            checks.git("switch", "-q", "main")
            Path(name).write_bytes(b"\0 first")
            self.commit("x.txt", "x")
            checks.git("switch", "-q", "change")
            checks.git("merge", "-q", "--no-edit", "main")
            for branch, data in (("main", theirs), ("change", ours)):
                checks.git("switch", "-q", branch)
                Path(name).unlink() if data is None else Path(name).write_bytes(data)
                checks.git("add", "-A")
                checks.git("commit", "-q", "-m", "x")
            self.reviewed = checks.git("rev-parse", "HEAD").strip()
            self.receipt(files_reviewed=["crates/a/src/lib.rs", name])
            self.assertEqual(checks.check_review(), [])

        for ours, theirs in ((b"\0 ours", b"\0 theirs"), (b"\0 ours", None)):
            with self.subTest(theirs=theirs):
                both_change("a.bin", ours, theirs)
                merge = subprocess.run(["git", "merge", "main"], capture_output=True)
                self.assertEqual(merge.returncode, 1, "this has to be a conflict")
                Path("a.bin").write_bytes(ours)
                checks.git("add", "-A")
                checks.git("commit", "-q", "-m", "x")
                self.assertIn("in conflict", " ".join(checks.check_review()))
                self.reviewed = checks.git("rev-parse", "HEAD").strip()
                self.receipt(files_reviewed=["crates/a/src/lib.rs", "a.bin"])
                self.assertEqual(checks.check_review(), [])

    def test_a_reviewed_change_that_clean_merges_lost_needs_another_look(self):
        """Main makes the same change and takes it back: each merge is clean, and the change is gone."""
        self.receipt()
        checks.git("switch", "-q", "main")
        # In the same second, a commit with the same message would be the very same one.
        self.commit("crates/a/src/lib.rs", "\n".join(self.lines), message="the same on main")
        checks.git("switch", "-q", "change")
        checks.git("merge", "-q", "--no-edit", "main")
        self.assertEqual(checks.check_review(), [])
        checks.git("switch", "-q", "main")
        checks.git("revert", "--no-edit", "HEAD")
        checks.git("switch", "-q", "change")
        checks.git("merge", "-q", "--no-edit", "main")
        self.assertNotIn("changed", Path("crates/a/src/lib.rs").read_text(encoding="utf-8"))
        self.assertEqual(self.later(), ["changed after the review: crates/a/src/lib.rs"])

    def test_a_merge_with_several_common_ancestors_needs_another_look(self):
        """The change took in a topic and took it out again; then main takes the topic in."""
        checks.git("switch", "-q", "-c", "topic", "main")
        topic = self.commit("crates/a/src/guard.rs", "guard")
        checks.git("switch", "-q", "main")
        self.commit("new.md", "x")
        checks.git("switch", "-q", "change")
        checks.git("merge", "-q", "--no-edit", "topic")
        checks.git("revert", "--no-edit", topic)
        checks.git("merge", "-q", "--no-edit", "main")
        self.reviewed = checks.git("rev-parse", "HEAD").strip()
        self.receipt()
        self.assertEqual(checks.check_review(), [])
        checks.git("switch", "-q", "main")
        checks.git("merge", "-q", "--no-edit", "topic")
        checks.git("switch", "-q", "change")
        checks.git("merge", "-q", "--no-edit", "main")
        self.assertFalse(Path("crates/a/src/guard.rs").exists(), "a file of main is gone")
        self.assertIn("several common ancestors", " ".join(checks.check_review()))
        self.reviewed = checks.git("rev-parse", "HEAD").strip()
        self.receipt(files_reviewed=["crates/a/src/lib.rs"])
        self.assertIn("not reviewed: crates/a/src/guard.rs", checks.check_review())
        self.receipt(files_reviewed=["crates/a/src/lib.rs", "crates/a/src/guard.rs"])
        self.assertEqual(checks.check_review(), [])

    def test_a_receipt_is_an_ordinary_file(self):
        self.receipt()
        checks.git("update-index", "--chmod=+x", "reviews/7.json")
        checks.git("commit", "-q", "-m", "x")
        self.assertEqual(checks.check_review(), ["reviews/7.json is not an ordinary file"])

    def test_a_reviewed_file_main_moved_was_still_reviewed(self):
        self.receipt()
        checks.git("switch", "-q", "main")
        checks.git("mv", "crates/a/src/lib.rs", "crates/a/src/other.rs")
        checks.git("commit", "-q", "-m", "x")
        checks.git("switch", "-q", "change")
        checks.git("merge", "-q", "--no-edit", "main")
        self.assertIn("changed", Path("crates/a/src/other.rs").read_text(encoding="utf-8"))
        self.assertEqual(checks.check_review(), [])

    def test_something_added_to_a_clean_merge_needs_another_look(self):
        self.receipt()
        self.main_goes_on()
        checks.git("merge", "-q", "--no-commit", "--no-ff", "main")
        self.commit("extra.rs", "x")
        self.assertIn("extra.rs", self.later()[0])

    def test_a_branch_that_is_not_main_needs_another_look(self):
        self.receipt()
        checks.git("switch", "-q", "-c", "other", "main")
        self.commit("other.rs", "x")
        checks.git("switch", "-q", "change")
        checks.git("merge", "-q", "--no-edit", "other")
        self.assertEqual(self.later(), ["changed after the review: other.rs"])

    def test_a_merge_that_keeps_the_reviewed_files_needs_another_look(self):
        self.receipt()
        self.main_goes_on(line=30)
        checks.git("merge", "-q", "--no-edit", "main", "-s", "ours")
        self.assertIn("in conflict", " ".join(checks.check_review()))

    def test_an_empty_commit_needs_no_other_look(self):
        self.receipt()
        checks.git("commit", "-q", "--allow-empty", "-m", "again")
        self.assertEqual(checks.check_review(), [])

    def test_the_same_code_is_built_once_whatever_way_led_there(self):
        built = checks.code()
        self.receipt()
        self.commit("changelog.d/7.md", "x")
        self.commit("docs/rules.md", "x")
        self.assertEqual(checks.code(), built, "texts no build looks at")
        checks.git("switch", "-q", "main")
        self.assertNotEqual(checks.code(), built, "another content of one file")
        checks.git("merge", "-q", "--no-ff", "--no-edit", "change")
        self.assertEqual(checks.code(), built, "main after the merge")

    def test_what_was_built_is_the_change_put_together_with_main(self):
        self.main_goes_on(name="b.rs")
        checks.git("switch", "-q", "--detach", "change")
        checks.git("merge", "-q", "--no-edit", "main")
        trial = checks.git("rev-parse", "HEAD").strip()
        checks.git("switch", "-q", "change")
        self.assertNotEqual(checks.code(trial), checks.code())
        checks.git("merge", "-q", "--no-edit", "main")
        self.assertEqual(checks.code(trial), checks.code())

    def test_a_text_windows_cannot_store_is_built_there(self):
        """The checkout on Windows fails with these names. Linux can put them into a repository."""
        content = checks.git("rev-parse", "HEAD:crates/a/src/lib.rs").strip()

        def with_text(folder, name, mode="100644"):
            tree = checks.git("mktree", "-z", stdin=f"{mode} blob {content}\t{name}\0".encode()).strip()
            whole = checks.git("ls-tree", "-z", "HEAD", text=False) + f"040000 tree {tree}\t{folder}\0".encode()
            return checks.code(checks.git("mktree", "-z", stdin=whole).strip())

        for name in ["a-b_1.md", "a" * 60 + ".json"]:
            self.assertEqual(with_text("docs", name), checks.code(), name)
        for name in ["CON.md", "aux.json", "Lpt1.md", 'a"b.md', "a\nb.md", "a:b.md", "a .", "a.md ", "a.md\n", "a" * 61 + ".md"]:
            self.assertNotEqual(with_text("docs", name), checks.code(), name)
        self.assertNotEqual(with_text("Docs", "a.md"), checks.code())
        self.assertNotEqual(with_text("docs", "a.md", "120000"), checks.code(), "a link")

    def test_whatever_a_build_can_see_is_built_again(self):
        seen = {checks.code()}
        names = ["a.rs", "crates/a/docs/a.md", "docs.rs", "skills/a/SKILL.md", ".github/a.yml", "scripts/a.py"]
        for name in [*names, "docs/a.rs", "docs/a/b.md"]:
            self.commit(name, "x")
            self.assertNotIn(checks.code(), seen, name)
            seen.add(checks.code())
        for change in [
            ["mv", "a.rs", "b.rs"],
            ["update-index", "--chmod=+x", "b.rs"],
            ["update-index", "--add", "--cacheinfo", f"160000,{self.reviewed},m"],
            ["update-index", "--cacheinfo", f"160000,{'1' * 40},m"],
        ]:
            checks.git(*change)
            checks.git("commit", "-q", "-m", "x")
            self.assertNotIn(checks.code(), seen, change)
            seen.add(checks.code())

    def test_a_commit_beside_the_line_of_the_change_is_no_review_of_it(self):
        checks.git("switch", "-q", "-c", "side")
        side = self.commit("side.rs", "x")
        checks.git("switch", "-q", "change")
        self.commit("x.rs", "x")
        checks.git("merge", "-q", "--no-edit", "side")
        self.receipt(reviewed_commit=side)
        self.assertEqual(self.later(), ["changed after the review: x.rs"])

    def test_what_is_merged_counts_not_the_way_there(self):
        self.receipt()
        self.commit("x.rs", "x")
        self.assertEqual(self.later(), ["changed after the review: x.rs"])
        checks.git("revert", "--no-edit", "HEAD")
        self.assertEqual(checks.check_review(), [])

    def test_a_commit_from_elsewhere_is_no_review_of_this_change(self):
        first = checks.git("rev-parse", "main").strip()
        for commit in ["0" * 40, first, "main", "HEAD", self.reviewed[:12], [self.reviewed], None]:
            self.receipt(reviewed_commit=commit)
            self.assertIn("reviewed_commit is not", " ".join(checks.check_review()))

    def test_a_change_to_the_program_needs_its_changelog_entry(self):
        self.assertIn("changelog.d/7.md is missing", checks.check_changelog()[0])
        self.commit("changelog.d/7.md", "Results of HEC-RAS 5 are compared.")
        self.assertEqual(checks.check_changelog(), [])

    def test_private_text_is_found_in_files_messages_and_the_pull_request(self):
        self.assertEqual(checks.check_public(), [])
        private = "C:/" + "Users/janet/model"
        for change in (
            {"title": private, "body": None, "head": {"ref": "a"}},
            {"title": "a", "body": private, "head": {"ref": "a"}},
            {"title": "a", "body": "C:/" + "Users/User One  \r\nnext", "head": {"ref": "a"}},
            {"title": "a", "body": "", "head": {"ref": "janet" + "@firm.com"}},
        ):
            event = Path(".git/event.json")
            event.write_text(json.dumps({"pull_request": change}), encoding="utf-8")
            with mock.patch.dict(os.environ, {"GITHUB_EVENT_PATH": str(event)}):
                self.assertIn("the pull request", checks.check_public()[0])
        event.write_text('{"ref": "refs/heads/main"}', encoding="utf-8")
        with mock.patch.dict(os.environ, {"GITHUB_EVENT_PATH": str(event)}):
            self.assertEqual(checks.check_public(), [])
        self.commit("note.md", "x", message=private)
        self.assertIn("a commit message", checks.check_public()[0])
        self.commit("note.md", "first\n" + private)
        self.assertIn("note.md:2: a folder of a person", checks.check_public())

    def test_a_file_that_is_not_added_yet_is_looked_at_too(self):
        Path("new.md").write_text("C:/" + "Users/janet", encoding="utf-8")
        self.assertEqual(checks.check_public(), ["new.md:1: a folder of a person"])

    def test_a_private_file_a_later_commit_removed_is_found(self):
        self.commit("key.txt", "C:/" + "Users/janet")
        Path("key.txt").unlink()
        self.commit("x.txt", "x")
        self.assertEqual(checks.check_public(), ["in a commit: key.txt:1: a folder of a person"])

    def test_a_private_name_in_a_commit_is_found_whatever_the_file_holds(self):
        same = Path("crates/a/src/lib.rs").read_text(encoding="utf-8")
        for name, what in [
            ("janet" + "@firm.com.txt", "an e-mail address"),
            ("a\u2028janet" + "@firm.com.txt", "an e-mail address"),
            ("z.p01", "a model file outside tests/data"),
        ]:
            with self.subTest(what):
                self.commit(name, same)
                Path(name).unlink()
                self.commit("x.txt", name[-5:])
                found = checks.check_public()
                self.assertTrue(any(what in p for p in found), found)
                self.assertNotIn("janet", " ".join(found))
                checks.git("reset", "-q", "--hard", self.reviewed)

    def test_a_private_name_only_a_merge_brought_is_found(self):
        self.main_goes_on("b.txt")
        checks.git("merge", "-q", "--no-commit", "--no-ff", "main")
        self.commit("z.p01", "x")
        Path("z.p01").unlink()
        self.commit("x.txt", "x")
        found = checks.check_public()
        self.assertEqual(found, ["in a commit: z.p01: a model file outside tests/data"])


if __name__ == "__main__":
    unittest.main()

import subprocess
import unittest
from unittest import mock

import updates


class Newer(unittest.TestCase):
    def test_numbers_are_compared_as_numbers(self):
        self.assertEqual(updates.newer("v0.9.0", ["v0.8.0", "v0.10.0", "v0.9.0"]), "v0.10.0")

    def test_nothing_newer(self):
        self.assertIsNone(updates.newer("0.38.2", ["0.38.2", "0.37.9"]))

    def test_an_unfinished_version_is_not_offered(self):
        self.assertIsNone(updates.newer("0.7.0", ["v0.7.0", "v0.8.0-exp", "0.8.0rc1", "nightly"]))

    def test_nothing_that_can_be_read_is_not_nothing_new(self):
        for others in ([], ["nightly", "map-0.15.0"]):
            with self.assertRaises(ValueError):
                updates.newer("v0.14.0", others)

    def test_the_same_version_written_differently(self):
        self.assertIsNone(updates.newer("v1", ["v1.0.0"]))
        self.assertIsNone(updates.newer("0.12.2", ["0.12.2+build.1"]))
        self.assertEqual(updates.newer("0.12.1", ["0.12.2+build.1"]), "0.12.2+build.1")

    def test_ours_is_not_finished(self):
        self.assertIsNone(updates.newer("0.14.0-rc.1", ["0.13.9"]))
        self.assertEqual(updates.newer("0.14.0-rc.1", ["0.14.0"]), "0.14.0")


class Used(unittest.TestCase):
    def test_what_our_own_crates_ask_for_as_cargo_resolved_it(self):
        index = "registry+https://github.com/rust-lang/crates.io-index"
        map_source = "git+https://example.org/map?tag=v1#0123abc"
        packages = [
            ("ours", "0.1.0", None),
            ("app", "0.1.0", None),
            ("web", "0.12.2", index),
            ("web", "0.12.1", index),
            ("random", "0.3.4", index),
            # Brought by another library.
            ("random", "0.2.16", index),
            ("map", "1.0.0", map_source),
        ]
        needs = {"app 0.1.0": ["ours 0.1.0", "web 0.12.2", "map 1.0.0"], "ours 0.1.0": ["random 0.3.4", "web 0.12.1"]}
        needs["web 0.12.2"] = ["random 0.2.16"]
        crates, repositories = updates.used(
            {
                "packages": [{"id": f"{n} {v}", "name": n, "version": v, "source": s} for n, v, s in packages],
                "workspace_members": ["ours 0.1.0", "app 0.1.0"],
                "resolve": {"nodes": [{"id": k, "deps": [{"pkg": p} for p in v]} for k, v in needs.items()]},
            }
        )
        self.assertEqual(crates, {"web": "0.12.1", "random": "0.3.4"})
        self.assertEqual(repositories, {"https://example.org/map": "v1"})


class Sources(unittest.TestCase):
    def test_a_tag_of_a_part_is_not_one_of_the_whole(self):
        said = subprocess.CompletedProcess([], 0, "1\trefs/tags/v0.14.0\n2\trefs/tags/part/v9.0.0\n", "")
        with mock.patch.object(updates.subprocess, "run", return_value=said):
            self.assertEqual(updates.newer("v0.13.0", updates.tags("https://example.org/map")), "v0.14.0")

    def test_what_was_taken_back_is_not_offered(self):
        lines = '{"vers":"1.0.0","yanked":false}\n{"vers":"1.0.1","yanked":true}\n'
        with mock.patch.object(updates, "read", return_value=lines) as read:
            self.assertEqual(updates.on_crates_io("Inflector"), ["1.0.0"])
        read.assert_called_with("https://index.crates.io/in/fl/inflector")
        releases = '{"releases": {"1.0": [{"yanked": false}], "1.1": [{"yanked": true}], "1.2": []}}'
        with mock.patch.object(updates, "read", return_value=releases):
            self.assertEqual(updates.on_pypi("x"), ["1.0"])

    def test_no_answer_of_cargo_is_an_error(self):
        said = subprocess.CompletedProcess([], 1, "\n", "no network")
        with mock.patch.object(updates.subprocess, "run", return_value=said):
            with self.assertRaisesRegex(ValueError, "no network"):
                updates.cargo("audit", "--json")


class Report(unittest.TestCase):
    AUDIT = {
        "vulnerabilities": {
            "list": [
                {
                    "advisory": {"id": "RUSTSEC-2026-0729", "title": "a hole"},
                    "package": {"name": "tiny_http", "version": "0.12.0"},
                    "versions": {"patched": [">=0.12.2"]},
                }
            ]
        }
    }

    def test_a_hole_says_what_repairs_it(self):
        (line,) = updates.holes(self.AUDIT)
        self.assertIn("tiny_http 0.12.0", line)
        self.assertIn("Fixed in >=0.12.2", line)

    def test_a_hole_that_nothing_repairs(self):
        hole = {**self.AUDIT["vulnerabilities"]["list"][0], "versions": {"patched": []}}
        self.assertIn("Fixed in no version yet", updates.holes({"vulnerabilities": {"list": [hole]}})[0])

    def test_nothing_to_say_says_nothing(self):
        self.assertEqual(updates.report([], {"unsound": 5}, []), "")

    def test_notices_are_only_counted(self):
        self.assertIn("libraries: 2 unmaintained, 5 unsound.", updates.report(["- x"], {"unsound": 5, "unmaintained": 2}, []))


if __name__ == "__main__":
    unittest.main()

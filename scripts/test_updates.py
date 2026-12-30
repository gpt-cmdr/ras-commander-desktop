import unittest

import updates


class Newer(unittest.TestCase):
    def test_numbers_are_compared_as_numbers(self):
        self.assertEqual(updates.newer("v0.9.0", ["v0.8.0", "v0.10.0", "v0.9.0"]), "v0.10.0")

    def test_nothing_newer(self):
        self.assertIsNone(updates.newer("0.38.2", ["0.38.2", "0.37.9"]))

    def test_an_unfinished_version_is_not_offered(self):
        self.assertIsNone(updates.newer("0.7.0", ["v0.8.0-exp", "0.8.0rc1", "nightly"]))


class Declared(unittest.TestCase):
    LOCK = {
        "package": [
            {"name": "egui_kittest", "version": "0.38.1", "source": "registry+https://github.com/rust-lang/crates.io-index"},
            {"name": "getrandom", "version": "0.2.16", "source": "registry+https://github.com/rust-lang/crates.io-index"},
            {"name": "getrandom", "version": "0.3.4", "source": "registry+https://github.com/rust-lang/crates.io-index"},
            {"name": "getrandom", "version": "0.4.1", "source": "registry+https://github.com/rust-lang/crates.io-index"},
            {"name": "fast-hdf", "version": "0.5.3", "source": "registry+https://github.com/rust-lang/crates.io-index"},
            {"name": "ours", "version": "0.1.0"},
        ]
    }

    def test_every_kind_of_declaration_is_seen(self):
        manifests = [
            {"workspace": {"dependencies": {"fast-hdf": {"version": "=0.5.3"}, "map": {"git": "https://example.org/map", "tag": "v1"}}}},
            {
                "dependencies": {"ours": {"path": "../ours"}, "fast-hdf": {"workspace": True}},
                "dev-dependencies": {"egui_kittest": "0.38"},
                "target": {"cfg(windows)": {"dependencies": {"getrandom": "0.3"}}},
            },
        ]
        crates, repositories = updates.declared(manifests, self.LOCK)
        self.assertEqual(crates, {"fast-hdf": "0.5.3", "egui_kittest": "0.38.1", "getrandom": "0.3.4"})
        self.assertEqual(repositories, {"https://example.org/map": "v1"})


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

    def test_nothing_to_say_says_nothing(self):
        self.assertEqual(updates.report([], 5, []), "")

    def test_notices_are_only_counted(self):
        self.assertIn("5 more notices", updates.report(["- x"], 5, []))


if __name__ == "__main__":
    unittest.main()

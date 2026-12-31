import importlib.util
from pathlib import Path
import unittest

import table_sample


@unittest.skipUnless(importlib.util.find_spec("h5py"), "manual comparison needs h5py")
class Sample(unittest.TestCase):
    def test_swapped_index(self):
        import h5py
        with h5py.File(Path(__file__).parents[1] / "crates/core/tests/data/tables.hdf") as f:
            row = next(table_sample.sample(f))
            self.assertEqual(table_sample.line(*row),
                             "cell 0 2 Volume (ft³)\tElevation (ft)\tExtra (unit not recorded)\t"
                             "000000000000803f0000e04051069e3f0000803f00000080")

    def test_legacy_header_and_simple_placeholder(self):
        import h5py
        with h5py.File(Path(__file__).parents[1] / "crates/core/tests/data/legacy.hdf") as f:
            lines = [table_sample.line(*row) for row in table_sample.sample(f)]
            self.assertEqual(len(lines), 2)
            self.assertTrue(lines[0].startswith("cell "))
            self.assertIn("section 0 1", lines[1])
            self.assertIn("Custom (ft^2)", lines[1])
            self.assertNotIn("storage", " ".join(lines))

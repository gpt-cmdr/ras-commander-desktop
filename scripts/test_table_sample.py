import importlib.util
from pathlib import Path
import unittest

import table_sample


@unittest.skipUnless(importlib.util.find_spec("h5py"), "manual comparison needs h5py")
class Sample(unittest.TestCase):
    def test_swapped_index(self):
        import h5py
        with h5py.File(Path(__file__).parents[1] / "crates/core/tests/data/tables.hdf") as f:
            kind, index, values = next(table_sample.sample(f))
            self.assertEqual(table_sample.line(kind, index, values),
                             "cell 0 2 000000000000803f0000e04051069e3f0000803f00000080")

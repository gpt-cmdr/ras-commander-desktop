"""Writes ground.hdf and cover.hdf, a made-up terrain and land cover for the tests:
`python rasters.py`. The tests write the pictures that belong to them."""
import h5py
import numpy as np

text = np.bytes_

with h5py.File("ground.hdf", "w", libver="earliest") as h:
    ground = h.create_group("Terrain/ground")
    ground.attrs["File"] = text("ground.tif")
    ground.attrs["Priority"] = np.int32(0)

with h5py.File("cover.hdf", "w", libver="earliest") as h:
    names = [(i, f"Class {i}".encode()) for i in range(10)]
    h["Raster Map"] = np.array(names, np.dtype([("ID", "i4"), ("Name", "S16")]))

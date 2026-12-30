"""Writes mesh.hdf, a made-up results file for the tests: `python mesh.py mesh.hdf`.

A 2D flow area of three cells, of which one is dry, and two ghost cells, beside two cross sections."""
import sys

import h5py
import numpy as np

SUMMARY = "Results/Unsteady/Output/Output Blocks/Base Output/Summary Output"
text = np.bytes_

with h5py.File(sys.argv[1], "w", libver="earliest") as h:
    h.attrs["File Type"] = text("HEC-RAS Results")
    h.attrs["File Version"] = text("HEC-RAS 6.6 September 2024")
    h.attrs["Units System"] = text("US Customary")
    h.create_group("Plan Data/Plan Information").attrs["Plan ShortID"] = text("id 01")
    named = np.dtype([("Name", "S16"), ("Cell Count", "i4")])
    h["Geometry/2D Flow Areas/Attributes"] = np.array([(b"Area", 3)], named)
    area = h.create_group("Geometry/2D Flow Areas/Area")
    area["Cells Center Coordinate"] = np.array([[5.0, 5], [15, 5], [25, 5], [0, 5], [30, 5]])
    faces = [[0, 2], [2, 2], [4, 2], [6, 1], [7, 1]]
    area["Cells Face and Orientation Info"] = np.array(faces, "i4")
    area["Cells Minimum Elevation"] = np.array([1, 1, 1, np.nan, np.nan], "f4")
    area["Faces Cell Indexes"] = np.array([[3, 0], [0, 1], [1, 2], [2, 4]], "i4")
    area["Faces NormalUnitVector and Length"] = np.array([[1, 0, 10]] * 4, "f4")
    place = np.dtype([("River", "S16"), ("Reach", "S16"), ("RS", "S8")])
    sections = [(b"White", b"Upper", b"1000"), (b"White", b"Upper", b"900")]
    h["Geometry/Cross Sections/Attributes"] = np.array(sections, place)
    # A row of values, then one of their times.
    cells = np.array([[7, 6, np.nan, 5, 4], [1, 1, 1, 1, 1]], "f4")
    highest = h.create_dataset(f"{SUMMARY}/2D Flow Areas/Area/Maximum Water Surface", data=cells)
    highest.attrs["Rows Variables"] = np.array([b"WSEL", b"Time"], "S16")
    highest.attrs["Units"] = np.array([b"ft", b"days"], "S16")
    highest.attrs["Location"] = text("Cells")
    h[f"{SUMMARY}/Cross Sections/Maximum Water Surface"] = np.array([[8, 7.5], [1, 1]], "f4")

# Variants for 2D-only results and damaged cross-section geometry.
from pathlib import Path
import shutil

source = Path(sys.argv[1])
for name in ("mesh-2d-placeholder.hdf", "mesh-2d-no-xs.hdf", "mesh-broken-xs.hdf", "mesh-mismatched-xs.hdf", "mesh-1d-missing.hdf", "mesh-invalid-xs.hdf", "mesh-one-xs.hdf"):
    target = source.with_name(name)
    shutil.copyfile(source, target)
    with h5py.File(target, "r+") as h:
        h.create_group("Results/Unsteady/Summary")
        if name != "mesh-mismatched-xs.hdf":
            del h["Geometry/Cross Sections"]
        else:
            del h[f"{SUMMARY}/Cross Sections/Maximum Water Surface"]
            h[f"{SUMMARY}/Cross Sections/Maximum Water Surface"] = np.array([[8], [1]], "f4")
        if name == "mesh-1d-missing.hdf":
            del h["Geometry/2D Flow Areas"]
        if name in ("mesh-invalid-xs.hdf", "mesh-one-xs.hdf"):
            del h[f"{SUMMARY}/Cross Sections/Maximum Water Surface"]
            values = np.array([[b"bad"]], "S8") if name == "mesh-invalid-xs.hdf" else np.array([[8], [1]], "f4")
            h[f"{SUMMARY}/Cross Sections/Maximum Water Surface"] = values
        if name == "mesh-2d-placeholder.hdf":
            del h[f"{SUMMARY}/Cross Sections/Maximum Water Surface"]
            result = h.create_dataset(f"{SUMMARY}/Cross Sections/Maximum Water Surface", data=np.array([[1.5523725, 1.5423752], [100, 100], [1, 1]], "f4"))
            result.attrs["Variables"] = np.array([[b"Max WSEL", b"Feet"], [b"Flow at Max WSEL", b"cfs"], [b"Time at Max WSEL", b"Days"]], "S32")
        if name == "mesh-2d-no-xs.hdf":
            del h[f"{SUMMARY}/Cross Sections"]
        elif name == "mesh-broken-xs.hdf":
            h.create_group("Geometry/Cross Sections")

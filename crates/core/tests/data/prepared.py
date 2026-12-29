"""Writes prepared.hdf, what tells a finished plan HDF from another: `python prepared.py prepared.hdf`."""
import sys

import h5py
import numpy as np

text = np.bytes_

with h5py.File(sys.argv[1], "w", libver="earliest") as h:
    h.attrs["File Type"] = text("HEC-RAS Results")
    h.attrs["File Version"] = text("HEC-RAS 6.6 September 2024")
    h.create_group("Geometry/GeomPreprocess")
    h["Geometry"].attrs["Complete Geometry"] = text("True")
    h.create_group("Event Conditions").attrs["Completed Successfully"] = text("True")
    plan = h.create_group("Plan Data/Plan Information").attrs
    plan["Plan ShortID"] = text("id 00")
    plan["Simulation Start Time"] = text("01Jan2024 00:00:00")
    plan["Simulation End Time"] = text("02Jan2024 12:00:00")

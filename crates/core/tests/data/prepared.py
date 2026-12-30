"""Writes what tells a finished plan HDF from another, without 2D areas to prepared.hdf and with one to
prepared-2d.hdf: `python prepared.py`."""
import h5py
import numpy as np

text = np.bytes_


def write(name, areas):
    h = h5py.File(name, "w", libver="earliest")
    h.attrs["File Type"] = text("HEC-RAS Results")
    h.attrs["File Version"] = text("HEC-RAS 6.6 September 2024")
    h.create_group("Geometry/GeomPreprocess")
    h["Geometry"].attrs["Complete Geometry"] = text("True")
    h.create_group("Event Conditions").attrs["Completed Successfully"] = text("True")
    plan = h.create_group("Plan Data/Plan Information").attrs
    plan["Plan ShortID"] = text("id 00")
    plan["Simulation Start Time"] = text("01Jan2024 00:00:00")
    plan["Simulation End Time"] = text("02Jan2024 12:00:00")
    for area in areas:
        mesh = h.create_group(f"Geometry/2D Flow Areas/{area}")
        mesh["Cells Face and Orientation Info"] = np.zeros((1, 2), "i4")
        for table in ("Faces Area Elevation", "Cells Volume Elevation"):
            mesh[f"{table} Info"] = np.zeros((1, 2), "i4")
            mesh[f"{table} Values"] = np.zeros((1, 2), "f4")
    h.close()


write("prepared.hdf", [])
write("prepared-2d.hdf", ["Upper", "Lower"])

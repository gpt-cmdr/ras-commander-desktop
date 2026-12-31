"""Run here with h5py to rebuild the small geometry files."""
import h5py
import numpy as np


def dataset(group, name, columns, rows, dtype="f4", key="Column"):
    d = group.create_dataset(name, data=np.array(rows, dtype))
    d.attrs[key] = np.array(columns, "S24")
    return d


def write(name, sections, count, metric=False):
    with h5py.File(name, "w") as f:
        f.attrs["File Type"] = np.bytes_("HEC-RAS Results")
        f.attrs["File Version"] = np.bytes_("HEC-RAS 6.6")
        f.attrs["Units System"] = np.bytes_("SI" if metric else "US Customary")
        g = f.create_group("Geometry")
        a = g.create_group("2D Flow Areas/Pool")
        g["2D Flow Areas/Attributes"] = np.array([(b"Pool", 8)], [("Name", "S8"), ("Cell Count", "i4")])
        a.attrs["Property Tables Last Computed"] = np.bytes_("01Jan2026")
        a.attrs["Composite LC"] = np.uint8(1)
        a.attrs["Multiple Face Mann n"] = np.uint8(0)
        a.attrs["Face Profile Tolerance"] = np.float32(0.5)
        a.create_dataset("Faces Perimeter Info", shape=(1, 2), dtype="i4")
        index = ["Starting Index", "Count"]
        dataset(a, "Cells Volume Elevation Info", index[::-1],
                [[2, 0], [1, -1], [-1, 0], [2, 5], [1, 3], [2, 4], [0, 6], [1, 2], [0, 6]], "i4")
        dataset(a, "Cells Volume Elevation Values", ["Volume ", "Elevation", "Extra"],
                [[0, 1, 7], [1.2345678, 1, -0.0], [0, 2, 4], [0, np.nan, 9], [1, 5, 0], [2, 4, 0]])
        dataset(a, "Cells Center Manning's n", ["Index"], [0.04]*9)
        dataset(a, "Cells Minimum Elevation", ["Minimum Elevation"], [1]*9)
        dataset(a, "Cells Surface Area", ["Surface Area"], [8]*9)
        dataset(a, "Faces Area Elevation Info", index, [[0, 1]], "i4")
        dataset(a, "Faces Area Elevation Values", ["Z", "Area", "Wetted Perimeter", "Manning's n"],
                [[1, 0, 5, 0.03]])
        dataset(a, "Faces NormalUnitVector and Length", ["Face Length", "X Component", "Y Component"], [[9, 1, 0]])
        dataset(a, "Faces Cell Indexes", ["Cell 0", "Cell 1"], [[0, 8]], "i4")
        dataset(a, "Faces Minimum Elevation", ["Minimum Elevation"], [1])
        if not metric:
            a["Faces Area Elevation Values"].attrs["Units"] = np.array(["ft", "ft^2", "ft", "s/m^(1/3)"], "S16")
        if count == 1:
            a["Faces Area Elevation Values"].attrs["Column"] = np.array(["Z", "Area"], "S16")
        if sections:
            g["Cross Sections/Attributes"] = np.array([(b"A", b"B", str(i), b"Seasonal", 1, 0) for i in range(sections)],
                [("River", "S4"), ("Reach", "S4"), ("RS", "S4"), ("Friction Mode", "S16"),
                 ("Flow Roughness", "i4"), ("Seasonal Roughness", "i4")])
        g.create_group("Structures").attrs["Inline Structure Count"] = np.int32(1)
        xs = g.create_group("GeomPreprocess/Property Tables")
        dataset(xs, "XSEC Info", index, [[i, 1] for i in range(count)], "i4", "Column=")
        dataset(xs, "XSEC Value", [["Elevation ", "m" if metric else "ft"], ["Alpha", ""], ["Beta", ""]],
                [[i, 1, 1] for i in range(count)], key="Variables")
        sa = g.create_group("Storage Areas")
        sa["Attributes"] = np.array([(b"Lake", b"Elev Vol RC", 0, 0), (b"Pond", b"Simple Area", 5, 2)],
            [("Name", "S8"), ("Mode", "S16"), ("Avg Area", "f4"), ("Min Elev", "f4")])
        dataset(sa, "Volume Elevation Info", index, [[0, 1], [1, 0]][:1 if count == 4 else 2], "i4")
        dataset(sa, "Volume Elevation Values", ["Volume", "Elevation"], [[3, 2]])


write("tables.hdf", 2, 3)
write("metric.hdf", 0, 2, True)
write("short.hdf", 2, 1)
write("extra.hdf", 2, 4)

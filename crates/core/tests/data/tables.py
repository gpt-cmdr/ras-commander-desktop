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


def cell(g, name, columns=("Elevation", "Volume"), units=None):
    a = g.create_group("2D Flow Areas/" + name)
    dataset(a, "Cells Volume Elevation Info", ["Starting Index", "Count"], [[0, 1]], "i4")
    d = dataset(a, "Cells Volume Elevation Values", columns, [[10, 12]])
    if units is not None:
        d.attrs["Units"] = np.array(units, "S12")
    return a


def section(g, path, value=None):
    t = g.create_group(path)
    dataset(t, "XSEC Info", ["Starting Index", "Count"], [[0, 1]], "i4", "Column=")
    if value is not None:
        dataset(t, "XSEC Value", [["Custom", "ft^2"], ["Elevation", "ft"]],
                [[value, 8]], key="Variables")


def simple(g, fields, values):
    g["Storage Areas/Attributes"] = np.array([(b"Pond", b"Simple Area", *values)],
        [("Name", "S8"), ("Mode", "S16"), *fields])


with h5py.File("legacy.hdf", "w") as f:
    f.attrs["Units System"] = np.bytes_("us customary")
    g = f.create_group("Geometry")
    g["2D Flow Areas/Attributes"] = np.array([(b"Pool ", 0.02)],
        [("Name", "S8"), ("Face Conv Ratio", "f4")])
    a = cell(g, "Pool ")
    a.attrs["Cell Volume Tolerance"] = np.float32(0.01)
    a.attrs["Laminar Depth"] = np.float32(1)
    # HEC-RAS keeps these two as groups with their own datasets.
    a["Infiltration/Curve Number"] = a["Percent Impervious/Percent Impervious"] = [1]
    g["Cross Sections/Attributes"] = np.array([(b"A", b"B", b"1")],
        [("River", "S4"), ("Reach", "S4"), ("RS", "S4")])
    section(g, "GeomPreprocess/Property Tables")
    section(g, "Cross Sections/Hyd Property Tables", 2)
    g.create_group("Structures/Hyd Property Tables")
    simple(g, [("Avg Area", "f8"), ("Min Elev", "f8")], [1e40, 937.123456789])
    sa = g["Storage Areas"]
    dataset(sa, "Volume Elevation Info", ["Starting Index", "Count"], [[0, 1]], "i4")
    dataset(sa, "Volume Elevation Values", ["Volume", "Elevation"], [[0, np.finfo("f4").max]])

with h5py.File("conflict.hdf", "w") as f:
    f.attrs["Units System"] = np.bytes_("US Customary")
    g = f.create_group("Geometry")
    g.attrs["SI Units"] = np.bytes_("TRUE")
    cell(g, "Pool")
    section(g, "GeomPreprocess/Property Tables", 2)
    section(g, "GeomPreprocess/Hyd Property Tables", 3)
    simple(g, [("Avg Area", "i8")], [9007199254740993])

with h5py.File("guards.hdf", "w") as f:
    f.attrs["Units System"] = np.bytes_(" ")
    g = f.create_group("Geometry")
    g.attrs["SI Units"] = np.bytes_("false")
    cell(g, "Units", units=["ft"])
    cell(g, "Repeated", ["Elevation", "Elevation"])
    cell(g, "Blank", ["Elevation", " "])
    a = cell(g, "Short")
    dataset(a, "Cells Surface Area", ["Surface Area"], [1, 2])
    cell(g, "Wrong ", units=["M", "m^3"])
    cell(g, "Good")
    cell(g, "Numbered")["Cells Volume Elevation Values"].attrs["Units"] = [1, 2]
    cell(g, "Unstated")["Cells Volume Elevation Values"].attrs["Units"] = h5py.Empty("S1")
    g.create_group("Storage Areas")
    g.create_group("Percent Impervious")
    section(g, "GeomPreprocess/Hyd Property Tables", 2)
    section(g, "Cross Sections/Property Tables", 2)

with h5py.File("no-values.hdf", "w") as f:
    f.attrs["Units System"] = np.bytes_("si units")
    g = f.create_group("Geometry")
    cell(g, "Pool", units=["FT", "ft^3"])
    section(g, "GeomPreprocess/Property Tables")

with h5py.File("collision.hdf", "w") as f:
    g = f.create_group("Geometry")
    cell(g, "Pool")
    cell(g, "Pool ")

# The units a file states for the whole model, and one table that states feet.
for name, system, si in [("si-metric", "SI Metric", None), ("si-metric-conflict", "SI Metric", "False"),
                         ("unknown-units", "Fathoms", "False"), ("no-units", " ", None)]:
    with h5py.File(name + ".hdf", "w") as f:
        f.attrs["Units System"] = np.bytes_(system)
        g = f.create_group("Geometry")
        if si:
            g.attrs["SI Units"] = np.bytes_(si)
        cell(g, "Plain")
        cell(g, "Feet", units=["ft", "ft^3"])

with h5py.File("no-geometry.hdf", "w") as f:
    f.create_group("Terrain")


with h5py.File("precision.hdf", "w") as f:
    g = f.create_group("Geometry")
    for name, dtype, value in [("Wide", "f8", 937.123456789), ("Whole", "i8", 9007199254740993)]:
        a = cell(g, name)
        del a["Cells Volume Elevation Values"]
        dataset(a, "Cells Volume Elevation Values", ["Elevation", "Volume"], [[1, value]], dtype)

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


# Known places. "West" is a square (cell 0) and a pentagon (cell 2) that meet at a curved face (1); its cell 1
# has too few faces to be drawn. "East" has three squares with the same numbers. Cross section 900 crosses
# cell 0 of West, the storage area Basin covers cell 2 of East, and Lake and Pond lie below.
WEST = ([(0, 100), (100, 100), (200, 100), (200, 200), (100, 200), (0, 200), (250, 150)],
        [(0, 1), (1, 4), (4, 5), (5, 0), (1, 2), (2, 6), (6, 3), (3, 4)],
        {1: [(120, 130), (120, 170)]},
        [[0, 1, 2, 3], [2, 3], [4, 5, 6, 7, 1], [0], [7]], 3)
EAST = ([(x, y) for y in (100, 150) for x in (300, 350, 400, 450)],
        [(0, 1), (1, 2), (2, 3), (4, 5), (5, 6), (6, 7), (0, 4), (1, 5), (2, 6), (3, 7)], {},
        [[0, 7, 3, 6], [1, 8, 4, 7], [2, 9, 5, 8], [6]], 3)


def lines(group, kind, shapes, to_file, part=100):
    """Each shape has another part after so many points."""
    starts = np.cumsum([0] + [len(s) for s in shapes])
    parts = [[[i, min(part, len(s) - i)] for i in range(0, len(s), part)] for s in shapes]
    first = np.cumsum([0] + [len(p) for p in parts])
    dataset(group, kind + " Info", ["Point Starting Index", "Point Count", "Part Starting Index", "Part Count"],
            [[starts[i], len(s), first[i], len(parts[i])] for i, s in enumerate(shapes)], "i4")
    dataset(group, kind + " Parts", ["Point Starting Index", "Point Count"], sum(parts, []), "i4")
    dataset(group, kind + " Points", ["X", "Y"], [to_file(p) for s in shapes for p in s], "f8")


def mesh(g, name, first, to_file, points, faces, between, cells, real):
    index = ["Starting Index", "Count"]
    a = g.create_group("2D Flow Areas/" + name)
    dataset(a, "FacePoints Coordinate", ["X", "Y"], [to_file(p) for p in points], "f8")
    dataset(a, "Faces FacePoint Indexes", ["Face Point A", "Face Point B"], faces, "i4")
    curved = [between.get(i, []) for i in range(len(faces))]
    ends = np.cumsum([0] + [len(c) for c in curved])
    dataset(a, "Faces Perimeter Info", index, [[ends[i], len(c)] for i, c in enumerate(curved)], "i4")
    dataset(a, "Faces Perimeter Values", ["X", "Y"], [to_file(p) for c in curved for p in c] or np.empty((0, 2)), "f8")
    ends = np.cumsum([0] + [len(c) for c in cells])
    dataset(a, "Cells Face and Orientation Info", index, [[ends[i], len(c)] for i, c in enumerate(cells)], "i4")
    dataset(a, "Cells Face and Orientation Values", ["Face Index", "Orientation"], [[f, 1] for c in cells for f in c], "i4")
    beside = [[c for c, own in enumerate(cells) if i in own] + [-1] for i in range(len(faces))]
    dataset(a, "Faces Cell Indexes", ["Cell 0", "Cell 1"], [b[:2] for b in beside], "i4")
    # The volume of the second row is the area's first number plus the cell's or face's.
    n, m = len(cells), len(faces)
    dataset(a, "Cells Volume Elevation Info", index, [[2*i, 2] for i in range(real)] + [[0, 0]]*(n - real), "i4")
    dataset(a, "Cells Volume Elevation Values", ["Elevation", "Volume"],
            [row for i in range(real) for row in ([1, 0], [2, first + i])])
    dataset(a, "Cells Minimum Elevation", ["Minimum Elevation"], [1]*n)
    dataset(a, "Cells Surface Area", ["Surface Area"], [10000]*n)
    dataset(a, "Faces Area Elevation Info", index, [[2*i, 2] for i in range(m)], "i4")
    dataset(a, "Faces Area Elevation Values", ["Z", "Area", "Wetted Perimeter", "Manning's n"],
            [row for i in range(m) for row in ([1, 0, 0, 0.05], [2, first + i, 100, 0.035])])
    a.attrs["Composite LC"] = np.uint8(1)
    a.attrs["Multiple Face Mann n"] = np.uint8(0)
    for setting, value in [("Cell Volume Tolerance", 0.01), ("Cell Minimum Area Fraction", 0.01),
                           ("Face Profile Tolerance", 0.01), ("Face Area Elevation Tolerance", 0.01),
                           ("Face Area Conveyance Ratio", 0.02), ("Laminar Depth", 0.2)]:
        a.attrs[setting] = np.float32(value)
    # HEC-RAS writes this one with 64 bits, from a number with 32.
    a.attrs["Min Face Length Ratio"] = np.float64(np.float32(0.05))


def places(name, to_file, metric=False, projection=None, west=WEST, moved=0, several=False):
    # As HEC-RAS 5.0.7 does it, a space can be at the end of a name.
    text = lambda name: name + b" " * several
    more = [(40, -60), (60, -60), (60, -40), (40, -40), (300, -100), (400, -100), (400, 0), (300, 0)] if several else []
    with h5py.File(name, "w") as f:
        f.attrs["File Version"] = np.bytes_("HEC-RAS 6.6")
        f.attrs["Units System"] = np.bytes_("SI" if metric else "US Customary")
        if projection:
            f.attrs["Projection"] = np.bytes_(projection)
        g = f.create_group("Geometry")
        g.attrs["Property Tables Last Computed"] = np.bytes_("01Jan2026 10:00:00")
        mesh(g, text(b"West").decode(), 100, to_file, *west)
        mesh(g, "East", 200, to_file, *EAST)
        areas = g["2D Flow Areas"]
        areas["Attributes"] = np.array([(text(b"West"), 3), (b"East", 3)], [("Name", "S8"), ("Cell Count", "i4")])
        lines(areas, "Polygon", [[(0, 100), (200, 100), (250, 150), (200, 200), (0, 200)],
                                 [(300, 100), (450, 100), (450, 150), (300, 150)]], to_file)
        # It has no table.
        lines(g.create_group("2D Flow Area Break Lines"), "Polyline", [[(275, 110), (275, 200)]], to_file)
        xs = g.create_group("Cross Sections")
        xs["Attributes"] = np.array([(text(b"White"), text(b"Upper"), text(rs)) for rs in (b"1000", b"900")],
                                    [("River", "S8"), ("Reach", "S8"), ("RS", "S8")])
        there = lambda p: to_file((p[0] + moved, p[1]))
        cut = [(50, 60), *[(50, 140), (50, 160)] * several, (50, 240)]
        lines(xs, "Polyline", [[(-50, 250), (250, 250)], cut], there, 2)
        t = g.create_group("GeomPreprocess/Property Tables")
        dataset(t, "XSEC Info", ["Starting Index", "Count"], [[0, 2], [2, 2]], "i4", "Column=")
        dataset(t, "XSEC Value", [["Elevation", ""], ["Area Chan", ""], ["Conv Chan", ""]],
                [[1, 0, 0], [2, 301, 3300000.5], [1, 0, 0], [2, 302, 0.123456789]], key="Variables")
        sa = g.create_group("Storage Areas")
        sa["Attributes"] = np.array([(text(b"Lake"), b"Elev Vol RC", 0, 0), (b"Pond", b"Simple Area", 5, 2),
                                     (text(b"Basin"), b"Elev Vol RC", 0, 0)],
            [("Name", "S8"), ("Mode", "S16"), ("Avg Area", "f4"), ("Min Elev", "f4")])
        lines(sa, "Polygon", [[(0, -100), (100, -100), (100, 0), (0, 0), *more],
                              [(150, -100), (250, -100), (250, 0), (150, 0)],
                              [(400, 100), (450, 100), (450, 150), (400, 150), *[(410, 90), (420, 90)] * several]], there, 4)
        dataset(sa, "Volume Elevation Info", ["Starting Index", "Count"], [[0, 2], [0, 0], [2, 2]], "i4")
        dataset(sa, "Volume Elevation Values", ["Volume", "Elevation"], [[0, 1], [401, 2], [0, 1], [403, 2]])


def turned(degrees, x0, y0, size=1.0):
    c, s = np.cos(np.radians(degrees)) * size, np.sin(np.radians(degrees)) * size
    return lambda p: (x0 + c*p[0] - s*p[1], y0 + s*p[0] + c*p[1])


places("places.hdf", turned(30, 406000, 1800000), projection="EPSG:2965")
places("places-metric.hdf", turned(-50, 635000, 4450000), metric=True)
places("places-degrees.hdf", turned(0, -85.4, 40.2, 1e-5))
moved = (WEST[0][:6] + [(250, 160)], *WEST[1:])
places("places-moved.hdf", turned(30, 406000, 1800000), projection="EPSG:2965", west=moved, moved=500)
places("places-no-tables.hdf", turned(30, 406000, 1800000), projection="EPSG:2965")
with h5py.File("places-no-tables.hdf", "r+") as f:
    g = f["Geometry"]
    del g["GeomPreprocess"], g["Storage Areas/Volume Elevation Info"], g.attrs["Property Tables Last Computed"]
    for name in ("West", "East"):
        for table in ("Cells Volume", "Faces Area"):
            del g[f"2D Flow Areas/{name}/{table} Elevation Info"], g[f"2D Flow Areas/{name}/{table} Elevation Values"]


def exchange(group, names, a, b):
    for name in names:
        rows = group[name][()]
        rows[[a, b]] = rows[[b, a]]
        group[name][()] = rows


# Lake has an island and a second basin, Basin a part of two points, and cross section 900 a gap. In the other file
# the same places are under each other's number or name: faces 4 and 5 of West, both of cell 2, cells 0 and 1 of
# East, both cross sections, and the storage areas Lake and Basin.
for name in ("places-several.hdf", "places-exchanged.hdf"):
    places(name, turned(30, 406000, 1800000), projection="EPSG:2965", several=True)
with h5py.File("places-exchanged.hdf", "r+") as f:
    g = f["Geometry"]
    west, east = g["2D Flow Areas/West "], g["2D Flow Areas/East"]
    exchange(west, ["Faces FacePoint Indexes", "Faces Cell Indexes", "Faces Area Elevation Info"], 4, 5)
    exchange(east, ["Cells Face and Orientation Info", "Cells Volume Elevation Info"], 0, 1)
    for a, name, x, y in [(west, "Cells Face and Orientation Values", 4, 5), (east, "Faces Cell Indexes", 0, 1)]:
        rows = a[name][()]
        own = rows[:, :1] if a == west else rows
        own[:] = np.where(own == x, y, np.where(own == y, x, own))
        a[name][()] = rows
    exchange(g, ["Cross Sections/Attributes"], 0, 1)
    exchange(g, ["Storage Areas/Attributes"], 0, 2)

# Faces of cell 2 say that they are beside cell 0, beside none, beside one that isn't there, and
# beside cell 0 twice.
places("places-damaged.hdf", turned(30, 406000, 1800000), projection="EPSG:2965", west=moved, moved=500)
with h5py.File("places-damaged.hdf", "r+") as f:
    beside = f["Geometry/2D Flow Areas/West/Faces Cell Indexes"]
    for face, side, cell in [(5, 0, 0), (4, 0, -1), (6, 0, 99), (1, 1, 0)]:
        beside[face, side] = cell

# Cross section 900 has both ends at one place.
places("places-point.hdf", turned(30, 406000, 1800000), projection="EPSG:2965")
with h5py.File("places-point.hdf", "r+") as f:
    points = f["Geometry/Cross Sections/Polyline Points"]
    points[3] = points[2]

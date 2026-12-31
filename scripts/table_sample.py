"""Compare python scripts/table_sample.py MODEL.hdf with the table_sample example.

For the real-file check, keep both outputs outside the checkout. Each line
contains the stored names, expected units and little-endian bytes in file order.
"""
import sys


def text(raw):
    return raw.decode().strip(" \0")


def headings(data, kind, feet):
    if "Variables" in data.attrs:
        pairs = data.attrs["Variables"]
    else:
        names = data.attrs["Column"]
        pairs = zip(names, data.attrs.get("Units", [b""] * len(names)), strict=True)
    defaults = {"Elevation": "ft", "Z": "ft", "Area": "ft²", "Wetted Perimeter": "ft",
                "Volume": "acre-feet" if kind == "storage" else "ft³"}
    for raw_name, raw_unit in pairs:
        name, unit = text(raw_name), text(raw_unit)
        if name in ("Manning's n", "Alpha", "Beta") or name.startswith("Mann N "):
            yield name
        else:
            unit = unit or (defaults.get(name) if feet else None) or "unit not recorded"
            yield f"{name} ({unit})"


def sample(f):
    g = f["Geometry"]
    feet = text(f.attrs.get("Units System", b"")).lower() == "us customary"

    def tables(kind, data, limit, skip=()):
        index = data.parent[data.name.rsplit(" ", 1)[0] + " Info"]
        names = [text(x) for x in index.attrs.get("Column", index.attrs.get("Column="))]
        header = "\t".join(headings(data, kind, feet))
        for i, row in enumerate(index[:min(limit, 100)]):
            start = int(row[names.index("Starting Index")])
            count = int(row[names.index("Count")])
            if i in skip or count == 0:
                continue
            values = data[start:start+count]
            assert len(values) == count
            yield kind, i, values, header

    for a in g.get("2D Flow Areas", {}).values():
        if hasattr(a, "keys"):
            for kind, key in [("cell", "Cells Volume Elevation Values"),
                              ("face", "Faces Area Elevation Values")]:
                if key in a:
                    yield from tables(kind, a[key], 100)

    # Discover the dataset by its leaf name, independent of the parent spelling.
    sections = g.get("Cross Sections/Attributes")
    if sections is not None and len(sections):
        data = g.visititems(lambda path, obj: obj if path.endswith("/XSEC Value") else None)
        if data is not None:
            yield from tables("section", data, len(sections))

    sa = g.get("Storage Areas")
    if sa is not None and "Volume Elevation Values" in sa:
        simple = {i for i, mode in enumerate(sa["Attributes"]["Mode"]) if text(mode) == "Simple Area"}
        yield from tables("storage", sa["Volume Elevation Values"], 100, simple)


def line(kind, index, values, header):
    return f"{kind} {index} {len(values)} {header}\t" + values.tobytes().hex()


if __name__ == "__main__":
    import h5py
    with h5py.File(sys.argv[1], "r") as model:
        for table in sample(model):
            print(line(*table))

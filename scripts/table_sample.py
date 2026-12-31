"""python scripts/table_sample.py MODEL.hdf > reference.txt (requires h5py).

Compare with cargo run -q -p ras-gui-core --example table_sample -- MODEL.hdf
Keep the output outside the checkout. Each line is one table, in file order.
"""
import sys


def sample(f):
    g = f["Geometry"]

    def tables(kind, group, stem, limit, suffix="Values"):
        if stem + " Info" not in group:
            return
        index = group[stem + " Info"]
        names = [x.strip() for x in index.attrs.get("Column", index.attrs.get("Column="))]
        for i, row in enumerate(index[:min(limit, 100)]):
            start = int(row[names.index(b"Starting Index")])
            count = int(row[names.index(b"Count")])
            if count == 0:
                continue
            values = group[stem + " " + suffix][start:start+count]
            assert len(values) == count and values.dtype == "<f4"
            yield kind, i, values

    if "2D Flow Areas" in g:
        for name in sorted(g["2D Flow Areas"]):
            a = g["2D Flow Areas"][name]
            if hasattr(a, "keys"):
                yield from tables("cell", a, "Cells Volume Elevation", 100)
                yield from tables("face", a, "Faces Area Elevation", 100)
    for group in ["GeomPreprocess", "Cross Sections"]:
        path = group + "/Property Tables"
        if path in g and "XSEC Info" in g[path] and "Cross Sections/Attributes" in g:
            yield from tables("section", g[path], "XSEC", len(g["Cross Sections/Attributes"]), "Value")
            break
    if "Storage Areas" in g:
        yield from tables("storage", g["Storage Areas"], "Volume Elevation", 100)


def line(kind, index, values):
    return f"{kind} {index} {len(values)} " + values.tobytes().hex()


if __name__ == "__main__":
    import h5py
    with h5py.File(sys.argv[1], "r") as model:
        for table in sample(model):
            print(line(*table))

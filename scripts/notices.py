"""Desktop's Windows dependencies, following fast-unsteady's third-party-crates.py."""

import hashlib
import json
import subprocess
import sys
from functools import cache
from pathlib import Path
from urllib.request import urlopen

# These crates leave the licence at the root of their source repository.
UPSTREAM = {
    "alloc-stdlib": "c0c56f26d9c051cac4d200c34c84e7ae9aaa853e01a982a1df08b09931e518ae",
    "clipboard-win": "c9bff75738922193e67fa726fa225535870d2aa1059f91452c411736284ad566",
    "flatgeobuf": "82b5250889974b120ef38428a73982e1d1054ea778e2b54312d8721ead5bfd93",
    "i_key_sort": "47e00f18b265d350a2860d3899f17dd1c7689b966545e929df8ffa7033f5acdc",
    "zrip": "c401ab3834bcd60cfaf717b5977d9ba89199f86e111375e0e268878fbb1cb221",
}


@cache
def upstream(url, digest):
    with urlopen(url, timeout=60) as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"The licence at {url} has a different SHA-256.")
    return data.decode()


def linked(meta, root):
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    seen, stack = set(), [root]
    while stack:
        key = stack.pop()
        if key in seen:
            continue
        seen.add(key)
        for dep in nodes[key]["deps"]:
            if any(k["kind"] in (None, "normal") for k in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    return [p for p in meta["packages"] if p["id"] in seen and p["source"]]


def license_files(crate):
    name = crate["name"]
    base = Path(crate["manifest_path"]).parent
    if name.startswith("rustgis-"):
        root = base.parents[1]
        texts = [(root / "LICENSE").read_text(encoding="utf-8").strip()]
        if name in ("rustgis-map", "rustgis-tiles", "rustgis-data"):
            # RustGIS 0.14 generates one list, including borrowed code and data outside Cargo.
            combined = (root / "THIRD-PARTY-LICENSES.txt").read_text(encoding="utf-8")
            sources = list((root / "third-party").glob("*.txt"))
            flat = " ".join(combined.split())
            if len(sources) != 11 or "https://epsg.org/terms-of-use.html" not in flat:
                raise ValueError("The RustGIS third-party notices are incomplete.")
            for path in sources:
                terms = " ".join(path.read_text(encoding="utf-8").split())
                if not terms or terms not in flat:
                    raise ValueError(f"The RustGIS notices lack {path.name}.")
            texts.append(combined)
        return texts
    files = [p for p in base.rglob("*") if p.is_file() and (
        p.name.lower().startswith(("license", "licence", "copying", "copyright", "unlicense"))
        or p.name.lower() in ("notice", "notice.txt", "notice.md")
        or p.parent.name == "LICENSES"
    )]
    if name == "terrio-crs":
        files.append(base / "NOTICE")
    if name == "ras-commander-fast-hdf":
        files.append(base / "THIRD-PARTY-NOTICES.md")
    if crate["license_file"]:
        files.append(base / crate["license_file"])
    if name == "epaint_default_fonts":
        files.extend((base / "fonts").glob("*.txt"))
    texts = [p.read_text(encoding="utf-8").strip() for p in sorted(set(files))]
    key = "zrip" if name.startswith("zrip-") else name
    if key in UPSTREAM:
        revision = json.loads((base / ".cargo_vcs_info.json").read_bytes())["git"]["sha1"]
        repo = "/".join(crate["repository"].split("/")[3:5])
        texts.append(upstream(f"https://raw.githubusercontent.com/{repo}/{revision}/LICENSE", UPSTREAM[key]))
    if not any(texts):
        print(f"{name} {crate['version']} has no licence text in its crate.", file=sys.stderr)
        if "Apache-2.0" in (crate["license"] or "") and " AND " not in crate["license"]:
            return ["See the Apache 2.0 licence in RustGIS-LICENSE."]
        if (name, crate["version"]) == ("yore", "1.4.0"):
            author = crate["authors"][0].split("<")[0].strip()
            mit = (Path(__file__).resolve().parents[1] / "LICENSE").read_text(encoding="utf-8")
            return [f"MIT licence declared by {author}. No licence file supplied.\n\n" + mit[mit.index("Permission"):]]
        raise ValueError(f"No licence text was found for {name}.")
    return texts


def notices(folder):
    meta = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version", "1",
        "--filter-platform", "x86_64-pc-windows-msvc",
    ]))
    app = next(p for p in meta["packages"] if p["name"] == "ras-commander-desktop")
    crates = linked(meta, app["id"])
    table = ["Crate | Version | Licence | Texts"]
    index = {}
    for crate in sorted(crates, key=lambda p: (p["name"], p["version"])):
        texts = license_files(crate)
        if crate["name"] == "rustgis-engine":
            (folder / "RustGIS-LICENSE").write_text(texts[0], encoding="utf-8", newline="\n")
        ids = [str(index.setdefault(t, len(index) + 1)) for t in texts]
        table.append(f"{crate['name']} | {crate['version']} | {crate['license'] or 'see text'} | {', '.join(ids)}")
    table.extend(f"\n[{number}]\n{text}\n" for text, number in index.items())
    (folder / "Rust crates.txt").write_text("\n".join(table), encoding="utf-8", newline="\n")
    print(f"Included notices for {len(crates)} Windows dependencies.")
    return app["version"]

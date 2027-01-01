"""Check an interpreter without loading RAS Commander or starting another process."""
import importlib.util
import re
from importlib.metadata import PackageNotFoundError, version

if importlib.util.find_spec("ras_commander") and importlib.util.find_spec("psutil"):
    for package, name, minimum in (("ras-commander", "RAS Commander", "0.130.0"), ("shapely", "Shapely", "2")):
        try:
            found = version(package)
            release = re.fullmatch(r"(\d+(?:\.\d+)*)(?:\.post\d+|\+.+)?", found)
            if release and list(map(int, release[1].split("."))) >= list(map(int, minimum.split("."))):
                continue
            why = f"{found} is installed"
        except PackageNotFoundError:
            why = "it is not installed"
        print(f"Keeping the mesh needs {name} {minimum} or newer, {why}.")
    print("RAS_COMMANDER_FOUND")
else:
    print("RAS_COMMANDER_MISSING")

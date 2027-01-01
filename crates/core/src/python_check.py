"""Check an interpreter without loading RAS Commander or starting another process."""
import importlib.util
import re
from importlib.metadata import PackageNotFoundError, version

if importlib.util.find_spec("ras_commander") and importlib.util.find_spec("psutil"):
    for package, name, minimum in (("ras-commander", "RAS Commander", "0.130.0"), ("shapely", "Shapely", "2")):
        try:
            found = version(package)
            release = re.match(r"(\d+(?:\.\d+)*)(.*)", found)
            numbers = [int(n) for n in release[1].split(".")]
            need = [int(n) for n in minimum.split(".")]
            suffix = release[2].split("+")[0]
            if numbers > need or numbers == need and (not suffix or suffix.startswith(".post")):
                continue
            why = f"{found} is installed"
        except PackageNotFoundError:
            why = "its version could not be read" if package == "ras-commander" else "it is not installed"
        except Exception:
            why = "its version could not be read"
        print(f"Keeping the mesh needs {name} {minimum} or newer, {why}.")
    print("RAS_COMMANDER_FOUND")
else:
    print("RAS_COMMANDER_MISSING")

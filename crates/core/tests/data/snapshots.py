"""Make four small maps and independent colour and position checks for the phone pictures."""
import math
from pathlib import Path

import h5py
import numpy as np

root = Path(__file__).parent
for name in ["turned", "metric-grid", "two-areas", "shifted"]:
    metric = name == "metric-grid"
    double = name == "two-areas"
    points = []
    with h5py.File(root / (name + ".hdf"), "w") as h:
        h.attrs["Units System"] = np.bytes_("SI Units" if metric else "US Customary")
        h.attrs["File Type"] = np.bytes_("HEC-RAS Results")
        names = [("West",20),("East",20)] if double else [("West",20)]
        h["Geometry/2D Flow Areas/Attributes"] = np.array(names,dtype=[("Name","S16"),("Cell Count","i4")])
        for side in range(2 if double else 1):
            label = ("West", "East")[side]
            area = h.create_group("Geometry/2D Flow Areas/" + label)
            result = h.create_group("Results/Unsteady/Output/Output Blocks/Base Output/"
                                    "Summary Output/2D Flow Areas/" + label)
            xy, ends, levels = [], [], []
            for i in range(20):
                x, y = i % 5 + side * 6, i // 5
                def turn(x, y):
                    if name == "turned":
                        return (8*x - 6*y, 6*x + 8*y)
                    return (10*x, 10*y)
                xy.extend([turn(x,y), turn(x,y+1), turn(x+1,y+1), turn(x+1,y)])
                ends.extend([(4*i+k,4*i+(k+1)%4) for k in range(4)])
                j = 19-i if side or name == "shifted" else i
                depth = (0 if j in (0,1,4,9) else (j+1)*0.7+.013) / (3 if metric else 1)
                levels.append(10+depth)
                points.append((*turn(x+.5,y+.5),depth))
            area["Cells Center Coordinate"] = np.array([pt[:2] for pt in points[-20:]],"f8")
            area["FacePoints Coordinate"] = np.array(xy,"f8")
            area["Faces FacePoint Indexes"] = np.array(ends,"i4")
            area["Faces Perimeter Info"] = np.zeros((80,2),"i4")
            area["Faces Perimeter Values"] = np.zeros((1,2),"f8")
            area["Cells Face and Orientation Info"] = np.array([(4*i,4) for i in range(20)],"i4")
            area["Cells Face and Orientation Values"] = np.array([(i,-1) for i in range(80)],"i4")
            area["Cells Minimum Elevation"] = np.full(20,10.0)
            for key, row, unit in [("Water Surface",levels,"m" if metric else "ft"),
                                   ("Face Velocity",list(range(80)),"m/s" if metric else "ft/s")]:
                ds = result.create_dataset("Maximum "+key,data=np.array([row,[1]*len(row)],"f8"))
                ds.attrs["Rows Variables"] = np.array([b"WSEL" if key=="Water Surface" else b"Velocity",b"Time"],"S16")
                ds.attrs["Units"] = np.array([unit,"days"],"S16")
                ds.attrs["Location"] = np.bytes_("Cells" if key=="Water Surface" else "Faces")
    # Map panel centred at (400,620), leaving margins for outlines and area names.
    cx,cy,width,height = (8,31,64,62) if name=="turned" else (55,20,110,40) if double else (25,20,50,40)
    scale = min(704/width,(500 if double else 584)/height)
    with (root / (name+".csv")).open("w", newline="\n") as check:
        for x,y,d in points:
            t = (math.ceil(round(d*60/(5 if metric else 15),8))-.5)/60
            rgb = (0,round(255-255*t),round(255-116*t)) if d else (226,232,236)
            print(round(400+scale*(x-cx)),round(620-scale*(y-cy)),round(d,8),*rgb,sep=",",file=check)

with h5py.File(root / "sections.hdf", "w") as h:
    h.attrs["Units System"] = np.bytes_("US Customary")
    h.attrs["File Type"] = np.bytes_("HEC-RAS Results")
    cuts=h.create_group("Geometry/Cross Sections")
    cuts["Attributes"]=np.array([(b"River",b"Upper",b"200"),(b"River",b"Upper",b"100")],
                                dtype=[("River","S16"),("Reach","S16"),("RS","S8")])
    cuts["Polyline Info"]=np.array([[0,2,0,1],[2,2,1,1]],"i4")
    cuts["Polyline Parts"]=np.array([[0,2],[0,2]],"i4")
    cuts["Polyline Points"]=np.array([[0,20],[20,20],[0,10],[20,10]],"f8")
    h["Results/Unsteady/Output/Output Blocks/Base Output/Summary Output/Cross Sections/Maximum Water Surface"]=np.array([[8,7.5],[1,1]],"f4")

# Same grid with two missing levels, and two sections sharing a station.
from shutil import copyfile

copyfile(root / "turned.hdf", root / "missing.hdf")
with h5py.File(root / "missing.hdf", "r+") as h:
    h["Results/Unsteady/Output/Output Blocks/Base Output/Summary Output/2D Flow Areas/West/Maximum Water Surface"][0, 2:4] = np.nan
copyfile(root / "sections.hdf", root / "repeated.hdf")
with h5py.File(root / "repeated.hdf", "r+") as h:
    attr = h["Geometry/Cross Sections/Attributes"]
    attr[1] = attr[0]

# A narrow channel with two cells too small to own a pixel even in a local view.
copyfile(root / "two-areas.hdf", root / "narrow.hdf")
with h5py.File(root / "narrow.hdf", "r+") as h:
    x = [0, 100, 101, 101.001, 101.002, 200, 300, 400, 500, 600, 700, 20000]
    for label in ("West", "East"):
        area = h["Geometry/2D Flow Areas/" + label]
        xy = area["FacePoints Coordinate"][:]
        xy[:, 0] = np.take(x, (xy[:, 0]/10).astype(int))
        area["FacePoints Coordinate"][:] = xy
        area["Cells Center Coordinate"][:] = xy.reshape(-1,4,2).mean(axis=1)
    levels = h["Results/Unsteady/Output/Output Blocks/Base Output/Summary Output/2D Flow Areas/West/Maximum Water Surface"]
    levels[0, 2:4] = [35, np.nan]

"""Follow up independent replay failures using trial.py inputs."""
import csv
import json
import math
from pathlib import Path
import sys

from trial import R, check, finite, point


def transition(paths, shape, steps):
    # Blend one lap from the helix orbit into the first cutting loop.
    # Start cleanup tangent to the closing lap, retaining the full outline.
    helix, cut = finite(paths, shape, steps)
    pts = cut["p"]
    (_, lo), (_, hi), (near, _) = pts[-5:-2]
    a = (hi-lo)/2
    xc, yc = near+a, (hi+lo)/2
    orbit = pts[0][0]-xc
    pre = []
    for k in range(steps):
        t = k/steps
        w = t*t*(3-2*t)
        u, v = point(t, a, shape)
        pre.append([xc+w*u+(1-w)*orbit*math.cos(math.tau*t),
                    yc+w*v+(1-w)*orbit*math.sin(math.tau*t)])
    return [helix, dict(t=0, p=pre+pts[1:-5]+pts[-4:]+[pts[-6]])]


def seconds(paths, acceleration):
    # Constant feed ceiling, circumcircle curvature, full stops at sharp
    # joins. Forward and backward speed bounds. Planar diagnostic only.
    points = []
    for path in paths:
        assert path["t"] != 2
        for p in path["p"]:
            if not points or math.dist(points[-1], p) > 1e-7:
                points.append(p)
    lengths = [math.dist(a, b) for a, b in zip(points, points[1:])]
    speeds = [0.]
    for i, (a, b, c) in enumerate(zip(points, points[1:], points[2:])):
        u, v = lengths[i:i+2]
        chord = math.dist(a, c)
        cross = abs((b[0]-a[0])*(c[1]-b[1])-(c[0]-b[0])*(b[1]-a[1]))
        if chord*chord <= u*u+v*v+1e-9:
            speeds.append(0.)
        elif cross:
            speeds.append(min(10., math.sqrt(acceleration*u*v*chord/(2*cross))))
        else:
            speeds.append(10.)
    speeds.append(0.)
    for indices, step in [(range(len(lengths)), 1), (range(len(lengths), 0, -1), -1)]:
        for i in indices:
            j = i+step
            bound = speeds[i]**2 + 2*acceleration*lengths[min(i, j)]
            speeds[j] = min(speeds[j], math.sqrt(bound))
    total = 0.
    for d, u, v in zip(lengths, speeds, speeds[1:]):
        peak = min(10., math.sqrt(acceleration*d+(u*u+v*v)/2))
        plateau = max(0., d-(2*peak*peak-u*u-v*v)/(2*acceleration))
        total += (2*peak-u-v)/acceleration + plateau/peak
    return total


def report(name, paths, length):
    values = []
    for lo, hi in [(0, 4), (length/2-1, length/2+1), (length-4, length)]:
        m = check(paths, length, R, window=(lo, hi))
        values.extend([m["peak_deg"], m["peak_left_deg"]])
    print(name, *(round(seconds(paths, a), 2) for a in (200, 1000)), *values,
          sep=",", flush=True)


def main(root):
    print("name,s200,s1000,near,left_near,mid,left_mid,far,left_far")
    for room in (3.4, 2.6):
        for length in (80, 18):
            name = f"{room}-{length}"
            paths = json.loads((root/f"{name}-kernel.json").read_text())["paths"]
            report(name+"-kernel", paths, length)
            if room == 3.4:
                guided = json.loads((root/f"{name}-guided.json").read_text())["paths"]
                report(name+"-guided", guided, length)
            a = round((paths[1]["p"][-4][1]-paths[1]["p"][-5][1])/2, 6)
            for row in csv.DictReader((root/f"{a}.csv").read_text().splitlines()):
                if row["mode"] != "cubic":
                    continue
                if row["limit"] != "original":
                    # Sensitivity to a smaller advance after observing the
                    # polygonal path exceeded the smooth contact estimate.
                    row["pitch"] = float(row["pitch"])*0.9
                label = name+"-cubic-"+row["limit"]
                report(label, finite(paths, row, 64), length)
                report(label+"-blend", transition(paths, row, 64), length)


if __name__ == "__main__":
    main(Path(sys.argv[1]))

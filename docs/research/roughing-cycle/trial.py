"""Compare finite, closed-end planar slots at fixed feed. Run from repo root."""
import csv
import json
import math
import os
from pathlib import Path
import subprocess
import sys
from check import check

R = 3
W = 0.9


def baseline(root, length, room, name, loops=True, stock_start=0):
    a = room / 2

    def ring(tag, d):
        left = stock_start-d if tag == "M" else 0
        return f"{tag} 4 {left} {-a-d} {length+d} {-a-d} {length+d} {a+d} {left} {a+d}\n"

    level = root / (name + ".txt")
    level.write_text(f"{R} {W}\n" + ring("D", 0) + ring("M", R))
    env = dict(os.environ, ADAPTIVE_LINK_CLEARANCE="0.3625",
               ADAPTIVE_MIN_WIDTH="2.25", ADAPTIVE_TROCHOID_WIDTH="3.75" if loops else "0")
    return json.loads(subprocess.check_output(["target/release/adaptive-drv", level], env=env))["paths"]


def point(t, a, shape):
    u = t % 1
    right = u < 0.25 or u >= 0.75
    reach = float(shape["front" if right else "back"])
    h, vertical = float(shape["handle"]), float(shape["vertical"])
    if not h:
        return a * reach * math.cos(math.tau*u), a * math.sin(math.tau*u)
    v = 4 * abs(u - round(2*u)/2)
    w = 1 - v
    x = reach*w*w*(1+2*v) + 3*w*v*v*h
    y = v*v*(1+2*w) + 3*w*w*v*vertical
    return a * (x if right else -x), a * (y if u < 0.5 else -y)


def finite(paths, shape, steps):
    # Use the kernel's actual descent and rectangular cleanup. Take the
    # same number of closing turns. Keep the front inside the far wall.
    helix, cut = paths
    assert (helix["t"], cut["t"]) == (3, 0)
    outline = cut["p"][-5:]
    (far, lo), (_, hi), (near, _), _, _ = outline
    assert outline == [[far, lo], [far, hi], [near, hi], [near, lo], [far, lo]]
    a = (hi - lo)/2
    start = near + a
    run = far - start - float(shape["front"])*a
    turns = math.ceil(run/float(shape["pitch"]))
    points = [helix["p"][-1]]
    for k in range((turns+1)*steps+1):
        t = k/steps
        x, y = point(t, a, shape)
        x += start + min(t/turns, 1)*run
        y += (lo+hi)/2
        assert near-1e-8 <= x <= far+1e-8 and lo-1e-8 <= y <= hi+1e-8
        points.append([x, y])
    # Since a < R, sweeping the common outline alone covers the rectangle
    # and its entire radius-R offset. All other chords lie inside it.
    assert a < R
    return [helix, dict(t=0, p=points+outline)]


def summarize(root, name, paths, length):
    (root / (name+".json")).write_text(json.dumps(dict(paths=paths)))
    assert paths and not any(m["t"] == 2 for m in paths)
    total = sum(math.dist(a, b) for m in paths for a, b in zip(m["p"], m["p"][1:]))
    m = check(paths, length, R)
    print(name, round(total, 2), m["peak_deg"], m["active_length_p99_deg"],
          m["climb_violations"], m["link_peak_deg"], sep=",", flush=True)


def main(root):
    root.mkdir(parents=True, exist_ok=True)
    print("name,planar_mm,peak_deg,p99_deg,left_samples,link_deg")
    for room in (3.4, 2.6):
        for length in (80, 18):
            name = f"{room}-{length}"
            paths = baseline(root, length, room, name)
            summarize(root, name+"-kernel", paths, length)
            if room == 3.4:
                guided = baseline(root, length, room, name, False)
                summarize(root, name+"-guided", guided, length)
            outline = paths[1]["p"][-5:]
            a = round((outline[1][1]-outline[0][1])/2, 6)
            table = root / f"{a}.csv"
            if length == 80:
                with table.open("w") as out:
                    subprocess.run([root/"search", str(a), str(R), str(W), "59"],
                                   stdout=out, check=True)
            for row in csv.DictReader(table.read_text().splitlines()):
                if row["mode"] in ("circle", "cubic"):
                    label = f'{name}-{row["limit"]}-{row["mode"]}'
                    summarize(root, label, finite(paths, row, 64), length)


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())

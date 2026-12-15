"""Summarize a cut_quality --timeline replay for an offline paired trial.

Use the project trials shell. Counts describe simulated material removal and
tip geometry. A possible backtrack is a location to inspect, never a veto.
"""
import argparse
import json
import math
from collections import Counter
from pathlib import Path

import numpy as np

# Keep the time estimator independent of the reviewer's chosen turn angle.
WINDOW_BREAK_DEG = 60.


def intervals(mask):
    """Half-open intervals of consecutive positive samples."""
    edges = np.flatnonzero(np.diff(np.r_[False, mask, False]))
    return edges.reshape(-1, 2)


def positions(s, xyz, at):
    return np.column_stack([np.interp(at, s, c) for c in xyz.T])


def angles(p, q, r):
    u, v = q - p, r - q
    return np.degrees(np.arctan2(np.linalg.norm(np.cross(u, v), axis=1),
                                 np.einsum("ij,ij->i", u, v)))


def bends(s, xyz, diameter, threshold):
    """Find one peak per turning zone in the part frame.

    Compare two adjoining chords of D/8, then look again four times closer.
    A constant-curvature arc loses three quarters of the angle. A kink keeps
    it. Include actual vertices to catch even a short out-and-back.
    """
    h = diameter / 8
    # At either end use two equally short chords. Skip degenerate chords
    # when a loop closes exactly on itself.
    x = np.unique(np.r_[s[1:-1], np.arange(h / 4, s[-1], h / 4)])
    length = np.minimum(h, np.minimum(x, s[-1] - x))
    x, length = x[length > 1e-7], length[length > 1e-7]
    pivot = positions(s, xyz, x)

    def measure(width):
        before, after = positions(s, xyz, x - width), positions(s, xyz, x + width)
        # Heading is undefined on a chord spanning an entire closed loop.
        reach = np.minimum(np.linalg.norm(before - pivot, axis=1),
                           np.linalg.norm(after - pivot, axis=1)) / width
        return np.where(reach > 1e-6, angles(before, pivot, after), 0.), reach

    (wide, reach), (near, _) = measure(length), measure(length / 4)
    for i, j in intervals(wide >= threshold - 1e-7):
        # Among equal peaks prefer the most concentrated turn. Emit one
        # zone for a sustained bend even if it spans many program lines.
        # On a straight reversal an entire interval can measure 180°.
        # Only the tip of the reversal spans BOTH full chord lengths.
        k = i + np.lexsort((reach[i:j], near[i:j].round(6), wide[i:j].round(6)))[-1]
        kind = ("rounded" if near[k] < .65 * wide[k] else
                "reversal" if wide[k] >= 150 else "corner")
        yield float(x[k]), kind, float(wide[k]), float(near[k]), float(length[k])


def windows(s, times, volume, pitch, cuts):
    """Group the first-removal witnesses in physical windows, across NC seams."""
    n = max(1, math.ceil(s[-1] / pitch - 1e-10))
    edges = np.linspace(0, s[-1], n + 1)
    # Don't credit an empty return for the last incoming hit. Snap a turn
    # numerically coincident with a bin edge so it can't create a sliver.
    if len(cuts):
        falls_inside = np.abs(cuts - np.rint(cuts / edges[1]) * edges[1]) > 1e-9
        edges = np.unique(np.r_[edges, cuts[falls_inside]])
    # A native span is at most half a pitch long. Assign its material once,
    # to the window containing its midpoint. Never spread a hit down a line.
    sample = np.searchsorted(edges, (s[:-1] + s[1:]) / 2, side="right") - 1
    active = np.bincount(sample, volume, minlength=len(edges)-1) > 1e-10
    duration = np.diff(np.interp(edges, s, times))
    return edges, active, float(duration[active].sum())


def retrace(x, s, xyz, roles, diameter, pitch, amount):
    """A return along the same track can be the only way to reach a corner.

    Look for two near-coincident legs with no first-removal evidence on
    *either* leg. Keep one-sided cuts visible without calling them wasted.
    """
    h = min(diameter / 2, x, s[-1] - x)
    if h < max(pitch, diameter / 8):
        return {}
    delta = h * np.array([.25, .5, .75, 1.])
    gap = positions(s, xyz, x - delta) - positions(s, xyz, x + delta)
    separation = float(np.linalg.norm(gap, axis=1).max())
    if separation > .05 * diameter:
        return {}
    lo = np.searchsorted(s, x - h, side="right") - 1
    hi = np.searchsorted(s, x + h)
    if any(role != "cut" for role in roles[lo:hi]):
        return {}
    before, after = amount(x, h)
    return dict(leg_mm=float(h), separation_mm=separation,
                inbound_mm3=before, outbound_mm3=after,
                review_retrace=max(before, after) <= 1e-10)


def turn_context(kind, role_in, role_out, evidence):
    if kind == "rounded":
        return "distributed bend"
    if {role_in, role_out}.intersection({"ramp", "plunge", "lead"}):
        return "entry or exit"
    if role_in != "cut" or role_out != "cut":
        return "unclassified"
    if evidence.get("review_retrace"):
        return "dry return"
    if evidence:
        return "return with removal"
    return "cutting turn"


def continuous_runs(edges, active, cuts, s, times, gap):
    """Bridge at most 'gap' mm between hits, crediting only hit windows."""
    stops = cuts
    last = None
    for a, b in intervals(active):
        left, right = edges[a], edges[b]
        i, j = np.searchsorted(stops, left, "right"), np.searchsorted(stops, right)
        points = np.r_[left, stops[i:j], right]
        t = np.interp(points, s, times)
        for l, r, dist, seconds in zip(points, points[1:], np.diff(points), np.diff(t)):
            if dist <= 1e-9:
                continue
            if last is not None:
                # A turn inside an unsampled gap also breaks continuity.
                crossed = np.searchsorted(stops, last) < np.searchsorted(stops, l, "right")
                if l - last <= gap + 1e-9 and not crossed:
                    length += dist
                    duration += seconds
                    pieces += 1
                    last = r
                    continue
                yield float(length), float(duration), pieces
            length, duration, last, pieces = dist, seconds, r, 1
    if last is not None:
        yield float(length), float(duration), pieces


def stroke(start, rows, lines, roles, diameter, pitch, threshold, stats, turns, runs):
    """A contiguous stretch of cutting-capable motion with one tool and op."""
    data = np.array(rows)
    times = np.r_[start[0], data[:, 0]]
    xyz = np.vstack([start[1:], data[:, 1:4]])
    travel = np.linalg.norm(np.diff(xyz, axis=0), axis=1)
    volume = data[:, 4:].sum(axis=1)
    if (travel <= 1e-10).any():
        # A pure rotary pivot can remove material with zero tip travel. It
        # has no tip heading. Never join directions across such a pivot.
        moving = travel > 1e-10
        stats["unresolved_s"] += float(np.diff(times)[~moving].sum())
        for i, j in intervals(moving):
            stroke([times[i], *xyz[i]], rows[i:j], lines[i:j], roles[i:j],
                   diameter, pitch, threshold, stats, turns, runs)
        return
    s = np.r_[0., travel.cumsum()]
    stats["feed_mm"] += s[-1]
    stats["native_s"] += float(np.diff(times)[volume > 1e-10].sum())
    cuts = []
    witnesses = (s[:-1] + s[1:]) / 2
    total = np.r_[0., volume.cumsum()]

    def amount(x, width):
        # A single occupied window that straddles a pivot cannot establish
        # cutting on both legs. Assign each native span to exactly one leg.
        lo, mid, hi = np.searchsorted(witnesses, [x - width, x, x + width])
        return float(total[mid] - total[lo]), float(total[hi] - total[mid])

    for x, kind, angle, near, width in bends(s, xyz, diameter, threshold):
        before, after = amount(x, min(pitch, x, s[-1] - x))
        in_cut = min(before, after) > 1e-10
        k = int(np.searchsorted(s, x, side="left") - 1)
        other = min(len(roles)-1, np.searchsorted(s, x, "right")-1)
        evidence = retrace(x, s, xyz, roles, diameter, pitch, amount) if kind == "reversal" else {}
        context = turn_context(kind, roles[k], roles[other], evidence)
        if in_cut:
            stats["rounded_bends" if kind == "rounded" else kind + "s"] += 1
            if context == "entry or exit":
                stats["entry_exit_turns"] += 1
        if kind != "rounded":
            cuts.append(x)
        if evidence.get("review_retrace"):
            stats["retraces"] += 1
        if evidence:
            h = evidence["leg_mm"]
            evidence["both_legs_s"] = float(np.interp(x+h, s, times) - np.interp(x-h, s, times))
        if in_cut or evidence:
            t0, t, t1 = np.interp([x-width, x, x+width], s, times)
            turns.append(dict(line=int(lines[k]), seconds=float(t),
                              xyz=positions(s, xyz, [x])[0].tolist(), kind=kind,
                              degrees=angle, near_degrees=near, in_cut=in_cut,
                              turn_s=float(t1-t0), role_in=roles[k], role_out=roles[other],
                              context=context, **evidence))
    stops = np.array(cuts)
    breaks = stops if threshold == WINDOW_BREAK_DEG else np.array([
        x for x, kind, *_ in bends(s, xyz, diameter, WINDOW_BREAK_DEG) if kind != "rounded"])
    edges, active, engaged_s = windows(s, times, volume, pitch, breaks)
    stats["removing_s"] += engaged_s
    stats["coarse_s"] += windows(s, times, volume, pitch * 2, breaks)[2]
    stats["no_removal_s"] += float(times[-1] - times[0]) - engaged_s
    stats["removing_mm"] += float(np.diff(edges)[active].sum())
    for length, duration, pieces in continuous_runs(edges, active, stops, s, times, pitch):
        stats["strict_runs"] += pieces
        runs.append((length, duration))


def assess_setup(setup, threshold):
    if setup.get("skip"):
        return {"id": setup["id"], "skip": setup["skip"]}
    pitch = max(setup["pitch"])
    if (not all(math.isfinite(p) and p > 0 for p in setup["pitch"])
            or not setup.get("program")):
        raise ValueError("Missing stock pitch or posted identity")
    if not math.isfinite(setup["seconds"]) or setup["seconds"] <= 0:
        raise ValueError("Missing replay duration")
    by_op = []
    for op in [*setup["ops"], {"name":"Unassigned", "id":None}]:
        by_op.append((op, Counter(), [], []))
    clock = 0.
    # Even a very short explicit link ends a cut. A feed lead, ramp or
    # plunge can remove material. Its role alone cannot answer the question.
    current, previous, output = None, None, None
    rows, lines, roles = [], [], []

    def flush():
        if rows:
            stroke(origin, rows, lines, roles, diameter, pitch, threshold, *output)
            rows.clear()
            lines.clear()
            roles.clear()

    for m in setup["moves"]:
        t0, *xyz = m["start"]
        if m["op"] is not None and not 0 <= m["op"] < len(setup["ops"]):
            raise ValueError("Unknown operation index")
        if not m["spans"]:
            raise ValueError("Missing replay spans")
        t1 = m["spans"][-1][0]
        if (not (clock - 1e-7 <= t0 <= t1 <= setup["seconds"] + 1e-7)
                or any(not t0 <= row[0] <= t1 for row in m["spans"])
                or any(a[0] > b[0] for a, b in zip(m["spans"], m["spans"][1:]))):
            raise ValueError("Inconsistent motion clock")
        key = (m["op"], m["tool"], m["diameter"])
        rapid = m["rapid"] or m["role"] == "rapid"
        link = m["role"] in ("link", "retract")
        if (current != key or link or rapid or t0 > clock + 1e-7
                or previous is None or math.dist(previous, xyz) > 1e-6):
            flush()
        index = m["op"] if m["op"] is not None else len(by_op)-1
        _, stats, events, spans = by_op[index]
        stats["motion_s"] += t1 - t0
        volume = sum(sum(v[4:]) for v in m["spans"])
        stats["mm3"] += volume
        if rapid or link:
            if volume > 1e-8:
                raise ValueError("Removal on non-cutting motion")
            stats["rapid_s" if rapid else "link_s"] += t1 - t0
        elif (m["tool"] is None or not m["diameter"] or m["diameter"] <= 0
              or not math.isfinite(m["diameter"])):
            stats["unresolved_s"] += t1 - t0
        else:
            if not rows:
                origin = m["start"]
                diameter = m["diameter"]
                output = stats, events, spans
            rows.extend(m["spans"])
            lines.extend([m["line"]] * len(m["spans"]))
            roles.extend([m["role"]] * len(m["spans"]))
        clock = t1
        current = key
        previous = m["spans"][-1][1:4]
    flush()

    def summary(stats, spans, duration):
        time = stats["removing_s"]
        result = {k: float(stats[k]) for k in (
            "motion_s", "rapid_s", "link_s", "removing_s", "no_removal_s",
            "unresolved_s", "native_s", "coarse_s", "feed_mm", "removing_mm", "mm3")}
        result.update({k: int(stats[k]) for k in (
            "corners", "reversals", "rounded_bends", "retraces", "strict_runs", "entry_exit_turns")})
        result["removing_pct"] = time * 100 / duration if duration else None
        result["mm3_per_min"] = 60 * stats["mm3"] / duration if duration else None
        result["runs"] = len(spans)
        if spans:
            mm, seconds = np.array(spans).T
            if not math.isclose(sum(seconds), time, rel_tol=1e-8, abs_tol=1e-7):
                raise ValueError("Run durations do not partition time in cut")
            order = seconds.argsort()
            middle = order[np.searchsorted(seconds[order].cumsum(), seconds.sum() * .5)]
            result.update(median_run_mm=float(np.median(mm)), median_run_s=float(np.median(seconds)),
                          time_weighted_median_s=float(seconds[middle]), longest_run_s=float(max(seconds)))
        return result

    total = sum((r for _, r, _, _ in by_op), Counter())
    metrics = summary(total, [x for *_, spans in by_op for x in spans], setup["seconds"])
    return dict(id=setup["id"], pitch=pitch, clock=setup["timing"], program=setup["program"],
                seconds=setup["seconds"], other_s=setup["seconds"] - total["motion_s"],
                **metrics, operations=[
                    dict(id=op["id"], name=op["name"], **summary(stats, spans, stats["motion_s"]),
                         turns=events)
                    for op, stats, events, spans in by_op if stats["motion_s"]])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("timeline", type=Path)
    parser.add_argument("--turn", type=float, default=60., help="Fast turn threshold in degrees")
    parser.add_argument("--json", type=Path, help="Write all measures and turn locations")
    args = parser.parse_args()
    if not 0 < args.turn <= 150:
        parser.error("Use a turn threshold in (0, 150]")
    data = json.loads(args.timeline.read_text())
    result = dict(part=data["part"], sha256=data["sha256"], turn_deg=args.turn,
                  decisions=data["decisions"],
                  setups=[assess_setup(s, args.turn) for s in data["setups"]])
    if args.json:
        args.json.write_text(json.dumps(result, indent=2, allow_nan=False) + "\n")
    for decision in data["decisions"]:
        omitted = [op["id"] for op in decision["operations"] if op["requested"] and not op["emitted"]]
        if omitted:
            print(decision["setup"], "Requested operations missing from NC", *omitted)
    for s in result["setups"]:
        if s.get("skip"):
            print(s["id"], s["skip"])
            continue
        print(f"{s['id']}  {s['clock']} replay {s['seconds']:.1f} s   grid {s['pitch']:.3f} mm")
        print("                            removing   feed w/o  runs strict   p50 s  corner reverse rounded  entry* review")
        for op in [*s["operations"], {**s, "name":"Setup incl. pauses"}]:
            print(f"{op['name']:<26.26} {op['removing_pct']:6.1f}% {op['no_removal_s']:9.1f}s"
                  f" {op['runs']:5} {op['strict_runs']:6} {op.get('time_weighted_median_s', 0):7.2f}"
                  f" {op['corners']:7} {op['reversals']:7} {op['rounded_bends']:7}"
                  f" {op['entry_exit_turns']:7} {op['retraces']:6}")
        print("* Corners and reversals involving a lead, plunge or ramp. Run p50 weighted by cutting time.")
        print(f"Removal estimate (native / pitch / twice pitch)   {s['native_s']:.1f} /"
              f" {s['removing_s']:.1f} / {s['coarse_s']:.1f} s")
        print(f"Unresolved {s['unresolved_s']:.1f} s    Outside moves {s['other_s']:.1f} s"
              f"    Total removal {s['mm3']:.1f} mm³    {s['mm3_per_min']:.1f} mm³/min over setup")
        candidates = [(op["name"], t) for op in s["operations"] for t in op["turns"]
                      if t.get("review_retrace")]
        for name, t in sorted(candidates, key=lambda item: -item[1]["both_legs_s"])[:3]:
            point = ", ".join(f"{v:.3f}" for v in t["xyz"])
            print(f"Inspect {name} at {t['seconds']:.2f} s, NC line {t['line']}, model ({point})"
                  f" mm. Both legs took {t['both_legs_s']:.3f} s.")


if __name__ == "__main__":
    main()

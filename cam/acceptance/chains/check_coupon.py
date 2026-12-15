import argparse
import json
from pathlib import Path
import math
import sys
from time import monotonic, sleep
from urllib.error import HTTPError
from urllib.request import Request, urlopen

parser = argparse.ArgumentParser()
parser.add_argument("url")
parser.add_argument("evidence", type=Path)
parser.add_argument("--step", type=Path, default=Path(__file__).with_name("challenge.step"))
parser.add_argument("--chains", action="store_true")
parser.add_argument("--group", choices=("edge", "feature", "qualified", "all"), default="edge")
parser.add_argument("--skip-default", action="store_true",
                    help="Cancel the automatic proposal once its operation list is available")
parser.add_argument("--only", action="append", metavar="NAME",
                    help="Run the named operation recipe (repeat to select more than one)")
parser.add_argument(
    "--checker", type=Path, default=Path(__file__).resolve().parent.parent / "check_ngc.py",
    help="Path to the shared LinuxCNC checker (defaults to ../check_ngc.py)",
)
args = parser.parse_args()
args.evidence.mkdir(parents=True, exist_ok=True)
sys.path.insert(0, str(args.checker.resolve().parent))
from check_ngc import interpret

job_path = ""


def request(method, route, body=None, rev=None, *, raw=False):
    headers = {}
    if isinstance(body, bytes):
        headers["Content-Type"] = "multipart/form-data; boundary=chipwise-coupon"
    elif body is not None:
        headers["Content-Type"] = "application/json"
        body = json.dumps(body).encode()
    if rev is not None:
        headers["If-Match"] = f'"{rev}"'
    req = Request(args.url + route, data=body, headers=headers, method=method)
    try:
        with urlopen(req, timeout=90) as response:
            return response.read() if raw else json.load(response)
    except HTTPError as error:
        raise RuntimeError(f"{method} {route}: {error.code} {error.read().decode()}") from error


def save(name, payload):
    (args.evidence / f"{name}.json").write_text(json.dumps(payload, indent=2) + "\n")


def wait_for_plan(rev):
    limit = monotonic() + 240
    while monotonic() < limit:
        snapshot = request("GET", job_path)
        if (snapshot["rev"] == rev and not snapshot["planning"]
                and snapshot["readiness"]["state"] != "checking"):
            return snapshot
        sleep(0.25)
    raise TimeoutError(f"Job {job_path} did not settle at revision {rev}")


def post(name, snapshot):
    if snapshot["programEmpty"]:
        return None
    report = request("POST", job_path + "/post", {}, snapshot["rev"])
    save(name + "-post", report)
    for item in report["files"]:
        (args.evidence / (name + "-" + item["name"])).write_bytes(
            request("GET", item["url"], raw=True)
        )
    return report


# The geometric checks are expressed in the original CAD frame. The setup
# uses a pre-sized plate with work zero at min X, min Y, stock top.
TOLERANCE = 0.035
HOLES = ((24.0, 16.0), (51.0, 17.0))


def box_distance(x, y, width, height, radius):
    dx = abs(x) - width / 2 + radius
    dy = abs(y) - height / 2 + radius
    return math.hypot(max(dx, 0), max(dy, 0)) + min(max(dx, dy), 0) - radius


def pocket_distance(x, y):
    return box_distance(x - 30, y - 46, 38, 24, 5)


def recess_distance(x, y):
    return box_distance(x - 111, y - 16, 36, 16, 5)


def slot_distance(x, y):
    axis = math.radians(25)
    along = math.cos(axis) * (x - 75) + math.sin(axis) * (y - 48)
    across = -math.sin(axis) * (x - 75) + math.cos(axis) * (y - 48)
    return math.hypot(max(abs(along) - 11, 0), across) - 6


def point_segment_distance(point, start, end):
    delta = tuple(b - a for a, b in zip(start, end))
    denominator = sum(value ** 2 for value in delta)
    if denominator == 0:
        return math.dist(point, start)
    fraction = sum((p - a) * d for p, a, d in zip(point, start, delta)) / denominator
    along = min(1.0, max(0.0, fraction))
    return math.dist(point, tuple(a + along * d for a, d in zip(start, delta)))


def finish_depth_segments(feeds, depth):
    return [
        (a[:2], b[:2]) for motion in feeds for a, b in zip(motion.points, motion.points[1:])
        if None not in a and None not in b and abs(a[2] - depth) < 0.01
        and abs(b[2] - depth) < 0.01 and math.dist(a[:2], b[:2]) > 0.0001
    ]


def spans_radial_direction(center, ray, first, last):
    start = (first[0] - center[0], first[1] - center[1])
    end = (last[0] - center[0], last[1] - center[1])
    cross = start[0] * end[1] - start[1] * end[0]
    if abs(cross) < 1e-9:
        return False
    first_to_ray = start[0] * ray[1] - start[1] * ray[0]
    ray_to_last = ray[0] * end[1] - ray[1] * end[0]
    return cross * first_to_ray >= -1e-9 and cross * ray_to_last >= -1e-9


def bore_coverage(segments, center, radius):
    misses = []
    bins = 720
    for index in range(bins):
        angle = math.tau * (index + 0.5) / bins
        ray = (math.cos(angle), math.sin(angle))
        site = (center[0] + radius * ray[0], center[1] + radius * ray[1])
        distance = min(
            (point_segment_distance(site, start, stop) for start, stop in segments
             if spans_radial_direction(center, ray, start, stop)),
            default=math.inf,
        )
        if distance > 0.05:
            misses.append(index * 0.5 + 0.25)
    covered = bins - len(misses)
    return {"covered_half_degree_bins": covered, "total_half_degree_bins": bins,
            "covered_degrees": covered * 0.5, "first_uncovered_degrees": misses[:12]}


def pocket_chamfer_sites():
    # The 0.30 mm cone center offset runs inside the pocket's top rim.
    samples = {}
    for name, start, stop in (
        ("left", (11.3, 39), (11.3, 53)), ("right", (48.7, 39), (48.7, 53)),
        ("front", (16, 34.3), (44, 34.3)), ("back", (16, 57.7), (44, 57.7)),
    ):
        count = math.ceil(math.dist(start, stop) / 0.10)
        samples[name] = [
            tuple(a + (b - a) * i / count for a, b in zip(start, stop))
            for i in range(count + 1)
        ]
    for name, center, start in (
        ("front_right", (44, 39), 270), ("back_right", (44, 53), 0),
        ("back_left", (16, 53), 90), ("front_left", (16, 39), 180),
    ):
        samples[name] = [
            (center[0] + 4.7 * math.cos(math.radians(start + i * 0.5)),
             center[1] + 4.7 * math.sin(math.radians(start + i * 0.5)))
            for i in range(181)
        ]
    return samples


def pocket_chamfer_coverage(segments):
    report = {}
    for group, sites in pocket_chamfer_sites().items():
        misses = []
        for site in sites:
            if not any(
                min(a[0], b[0]) - 0.07 <= site[0] <= max(a[0], b[0]) + 0.07
                and min(a[1], b[1]) - 0.07 <= site[1] <= max(a[1], b[1]) + 0.07
                and point_segment_distance(site, a, b) <= 0.07
                for a, b in segments
            ):
                misses.append(site)
        report[group] = {"covered": len(sites) - len(misses), "total": len(sites),
                         "first_uncovered_xy": misses[:1]}
    return report


def motion_metrics(name, op, motions):
    kind = op["kind"]
    feeds = [m for m in motions if not m.rapid and all(
        math.isfinite(value) for point in m.points for value in point if value is not None
    )]
    points = [p for move in feeds for p in move.points if None not in p]
    if not points:
        return {"pass": False, "reason": "No resolved feed moves"}
    z_min = min(p[2] for p in points)
    if kind == "peck":
        # The 118 degree Ø6 drill requires over 1.8 mm of point breakthrough.
        # Keep repeated locations so a duplicate rim/feature pick cannot pass.
        tips = sorted(tuple(move.points[-1][:2]) for move in feeds
                      if move.points and None not in move.points[-1] and move.points[-1][2] < -17.8)
        expected = list(HOLES[:1] if name.startswith("one-bore") else HOLES)
        return {"pass": tips == expected and z_min < -17.8,
                "breakthrough_xy": tips, "minimum_z": z_min}
    if kind == "trace":
        flat = [m for m in feeds if len(m.points) > 1
                and all(p[2] is not None and abs(p[2] + 0.02) <= 0.001 for p in m.points)
                and math.dist(m.points[0][:2], m.points[-1][:2]) > 0.0001]
        trace = [p[:2] for move in flat for p in move.points if None not in p]
        if not trace:
            return {"pass": False, "reason": "No XY moves at the programmed trace depth"}
        signed_distance = recess_distance if name.startswith("recess") else slot_distance
        deviation = max(abs(signed_distance(*p)) for p in trace)
        chord_error = max(
            abs(signed_distance((a[0] + b[0]) / 2, (a[1] + b[1]) / 2))
            for move in flat for a, b in zip(move.points, move.points[1:])
        )
        length = sum(m.length or 0 for m in flat)
        if name == "slot-trace":
            target_length = 44 + 12 * math.pi
            direction_ok = math.dist(trace[0], trace[-1]) < 0.001
        else:
            start, stop = (110, 8), (110, 24)
            target_length = 30 + 5 * math.pi
            if name.endswith("partial"):
                target_length = 12 + 2.5 * math.pi
                stop = (93, 13)
            elif name.endswith("reversed"):
                start, stop = stop, start
            direction_ok = math.dist(trace[0], start) < 0.001 and math.dist(trace[-1], stop) < 0.001
        return {"pass": (direction_ok and deviation <= TOLERANCE
                         and chord_error < 0.15
                         and abs(z_min + 0.02) < 0.001 and abs(length - target_length) < 0.5),
                "start_xy": trace[0], "end_xy": trace[-1], "length_mm": length,
                "boundary_endpoint_error_mm": deviation, "mid_chord_error_mm": chord_error,
                "minimum_z": z_min}
    if kind == "chamfer":
        if name == "outer-chamfer-open":
            cutting = [p for p in points if p[2] < 0]
            if not cutting:
                return {"pass": False, "reason": "No chamfer feed below the top edge"}
            ys = [p[1] for p in cutting]
            width = max(abs(p[0]) for p in cutting)
            return {"pass": min(ys) < 10 and max(ys) > 62 and width < 5,
                    "y_span_mm": [min(ys), max(ys)], "max_distance_from_edge_mm": width,
                    "minimum_z": z_min}
        expected_tool = "cm4-long" if name.endswith("-cm4") else "cm6"
        segments = finish_depth_segments(feeds, z_min)
        if name.startswith("bore"):
            center = (24, 16)
            width = 0.5 if name.endswith("-wide") else 0.2
            # Ø6 bore, Ø0.5 chamfer tip and 0.05 mm tip offset.
            coverage = bore_coverage(segments, center, radius=2.7)
            return {"pass": (op["toolId"] == expected_tool
                             and op["params"]["chamferWidth"]["value"] == width
                             and -(width + 0.11) < z_min < -(width - 0.02)
                             and coverage["covered_half_degree_bins"] == coverage["total_half_degree_bins"]
                             and all(math.dist(p[:2], center) < 4 for p in points if p[2] < 0)),
                    **coverage, "minimum_z": z_min}
        coverage = pocket_chamfer_coverage(segments)
        cutting = [p for p in points if p[2] < 0]
        return {"pass": (op["toolId"] == expected_tool and op["params"]["chamferWidth"]["value"] == 0.2
                         and -0.45 < z_min < -0.18
                         and all(part["covered"] == part["total"] for part in coverage.values())
                         and all(abs(pocket_distance(*p[:2])) < 2 for p in cutting)),
                "rim_coverage": coverage, "minimum_z": z_min}
    if kind == "contour" and "contour" in name:
        final_xy = [p[:2] for p in points if abs(p[2] + 1) < 0.05]
        if not final_xy:
            return {"pass": False, "reason": "No feed at requested profile depth", "minimum_z": z_min}
        flat_segments = [
            (a[:2], b[:2]) for move in feeds for a, b in zip(move.points, move.points[1:])
            if None not in a and None not in b and abs(a[2] + 1) < 0.01 and abs(b[2] + 1) < 0.01
        ]
        if name == "open-contour-wall":
            sites = [(-3, 8), (-3, 36), (-3, 64)]
            misses = [min((point_segment_distance(site, *segment) for segment in flat_segments),
                          default=math.inf) for site in sites]
            on_wall_side = all(-10 < p[0] <= -2.95 for p in final_xy)
            # Count only travel along the selected wall span. A collinear
            # move beyond an end can enter clear of the stock. A return along
            # the finished guide would double the length inside the span.
            finish_length = 0.0
            for a, b in flat_segments:
                if abs(a[0] + 3) < 0.01 and abs(b[0] + 3) < 0.01:
                    low, high = sorted((a[1], b[1]))
                    finish_length += max(0.0, min(72, high) - max(0, low))
            return {"pass": (abs(z_min + 1) < 0.001 and max(misses) < 0.05
                             and on_wall_side and 65 <= finish_length <= 73),
                    "finish_witness_error_mm": misses, "finish_length_mm": finish_length,
                    "all_final_depth_motion_on_selected_side": on_wall_side,
                    "minimum_z": z_min}
        sites = [(-3, 36), (55, -3), (55, 75), (113, 48)]
        misses = [min((point_segment_distance(site, *segment) for segment in flat_segments),
                      default=math.inf) for site in sites]
        return {"pass": abs(z_min + 1) < 0.001 and max(misses) < 0.05,
                "finish_witness_error_mm": misses, "minimum_z": z_min,
                "recess_witness_error_mm": min(
                    (point_segment_distance((96, 16), *segment) for segment in flat_segments),
                    default=math.inf
                )}

    signed_distance, floor = (
        (recess_distance, -4) if name.startswith("recess") else
        (slot_distance, -8) if name.startswith("slot") else
        (pocket_distance, -5)
    )
    deep = [p for p in points if p[2] < floor + 0.31]
    if not deep:
        return {"pass": False, "reason": "No feed near the intended floor", "minimum_z": z_min}
    if name.startswith("recess"):
        deep = [p for p in deep if p[0] < 107]
    radius = {"em4": 2, "em6": 3}[op["toolId"]]
    boundary = max((signed_distance(*p[:2]) for p in deep), default=math.inf) + radius
    permitted_bottom = floor + 0.15 if kind == "adaptive" else floor
    qualifies_chamfer_wall = name.startswith("pocket-chamfer") and kind == "contour"
    depth_tolerance = 0.085 if kind == "contour" and not qualifies_chamfer_wall else TOLERANCE
    result = {"pass": abs(z_min - permitted_bottom) <= depth_tolerance and boundary <= 0.05,
              "minimum_z": z_min, "expected_minimum_z": permitted_bottom,
              "max_deep_radial_overcut_mm": max(boundary, 0), "deep_points": len(deep)}
    if qualifies_chamfer_wall:
        # At finished floor depth the Ø6 end mill must reach each straight
        # wall with its 3 mm radius, with zero authored stock allowance.
        wall_segments = [
            (a[:2], b[:2]) for move in feeds for a, b in zip(move.points, move.points[1:])
            if None not in a and None not in b and abs(a[2] - floor) <= TOLERANCE
            and abs(b[2] - floor) <= TOLERANCE
        ]
        wall_centers = [(14, 46), (46, 46), (30, 37), (30, 55)]
        misses = [min((point_segment_distance(site, *segment) for segment in wall_segments),
                      default=math.inf) for site in wall_centers]
        finish_allowances = [op["params"][key]["value"] for key in ("leaveWalls", "leaveFloors")]
        result["wall_finish_witness_error_mm"] = misses
        result["wall_and_floor_allowances_mm"] = finish_allowances
        result["pass"] = (result["pass"] and max(misses) <= TOLERANCE
                          and finish_allowances == [0, 0])
    return result


def check_posted_motion(name, op, posted):
    base = {"op": op["kind"], "state": op["status"], "export": posted["export"]["state"]}
    sections = [section for section in posted["sections"] if section["op"] == op["id"]]
    if not sections:
        return {**base, "pass": False, "reason": op.get("reason") or "No posted operation section"}
    motions = []
    for section in sections:
        program = interpret((args.evidence / (name + "-" + section["file"])).read_text())
        if program.errors:
            return {**base, "pass": False, "interpreter_errors": program.errors}
        motions.extend(move for move in program.motions
                       if section["startLine"] <= move.line <= section["endLine"])
    result = {**base, **motion_metrics(name, op, motions)}
    if op["kind"] == "chamfer" and name != "outer-chamfer-open":
        # A qualified closed-rim pass must also be free of reported sampling
        # or selection gaps smaller than the geometric witness spacing.
        rim_limits = [note for note in op.get("edgeNotes", [])
                      if note.get("status") in ("limited", "deferred")]
        result["rim_limits"] = rim_limits
        result["pass"] = result["pass"] and not rim_limits
    return result


def wait_for_proposal():
    limit = monotonic() + 60
    while monotonic() < limit:
        snapshot = request("GET", job_path)
        if any(setup["ops"] for setup in snapshot["setups"]):
            return snapshot
        sleep(0.25)
    raise TimeoutError(f"Job {job_path} did not recognize the coupon")


def operation(kind, targets, tool, **params):
    return {"kind": kind, "setup": "top", "targets": targets, "toolId": tool, "params": params}


def edges(ids, closed, reversed=False):
    ids = [f"edge-{index}" for index in ids]
    if args.chains:
        return {"chains": [{"edges": ids, "closed": closed, "reversed": reversed}]}
    return {"edges": ids[::-1] if reversed else ids}


def faces(*ids):
    return {"faces": [f"face-{idx}" for idx in ids]}


def features(*ids):
    return {"features": list(ids)}


drill_pair = operation("peck", features("holes:11", "holes:12"), "drill6")
drill_face = operation("peck", faces(11), "drill6")
open_edges = [9, 10, 11, 12, 13]
slot_edges = [25, 26, 27, 28]
pocket_edges = list(range(17, 25))
outline_edges = [5, 8, 9, 10, 11, 12, 13, 14, 7, 3]
pocket_floor_edges = [46, 49, 53, 57, 61, 59, 55, 51]
recess_floor_edges = [35, 37, 39, 41, 45, 43]
slot_floor_edges = [62, 65, 69, 67]
edge_cases = {
    "recess-trace": [operation("trace", edges(open_edges, False), "em2", traceDepth=0.02)],
    "recess-trace-partial": [operation("trace", edges(open_edges, False), "em2", traceDepth=0.02)],
    "recess-trace-reversed": [
        operation("trace", edges(open_edges, False, reversed=True), "em2", traceDepth=0.02)
    ],
    "slot-trace": [operation("trace", edges(slot_edges, True), "em2", traceDepth=0.02)],
    "outer-chamfer-open": [operation("chamfer", edges([3], False), "cm6", chamferWidth=0.3)],
    "bore-chamfer-single": [drill_pair, operation("chamfer", edges([15], True), "cm6",
                                                chamferWidth=0.2)],
    "bore-chamfer-single-wide": [drill_pair, operation("chamfer", edges([15], True), "cm6",
                                                     chamferWidth=0.5)],
    "bore-chamfer-single-cm4": [drill_pair, operation("chamfer", edges([15], True), "cm4-long",
                                                    chamferWidth=0.2)],
    "outline-contour-faces": [operation("contour", faces(0, 1, 3, 5), "em6", floorZ=-1,
                                        leadInType="none", leadOutType="none")],
    "outline-contour-edges": [operation("contour", edges(outline_edges, True), "em6",
                                        floorZ=-1, side="outside", leadInType="none", leadOutType="none")],
    "open-contour-wall": [operation("contour", edges([3], False), "em6", floorZ=-1,
                                   side="inside", leadInType="none", leadOutType="none")],
    "incomplete-closed-contour-rejected": [
        operation("contour", edges(outline_edges[:-1], True), "em6", floorZ=-1, side="outside")
    ],
}


def pocket_recipe(pocket_select, wall_select=None, *, finish_for_chamfer=False):
    finish = {"leaveWalls": 0.0, "leaveFloors": 0.0} if finish_for_chamfer else {}
    return [
        operation("adaptive", pocket_select, "em6", leaveWalls=0.2, leaveFloors=0.15),
        operation("flatFinish", pocket_select, "em6", **finish),
        operation("contour", wall_select or faces(*range(13, 21)), "em6", **finish),
    ]


def recess_recipe(floor_select, wall_select, rougher="em6"):
    return [
        operation("adaptive", floor_select, rougher, leaveWalls=0.2, leaveFloors=0.15),
        operation("flatFinish", floor_select, "em6"),
        operation("contour", wall_select, "em6"),
    ]


recess_wall_faces = faces(*range(6, 11))
recess_rim = edges(recess_floor_edges, True)
recess_wall_chain = edges(open_edges, False)


feature_cases = {
    "two-bores-feature": [drill_pair],
    "one-bore-face": [drill_face],
    "one-bore-rim": [operation("peck", edges([15], True), "drill6")],
    "two-bores-rim-with-duplicate-feature": [operation(
        "peck", {**edges([15], True), **features("holes:11", "holes:12")}, "drill6"
    )],
    "pocket-feature": pocket_recipe(features("pockets:13.16.17.20")),
    "pocket-floor": pocket_recipe(faces(26)),
    "pocket-floor-rim": pocket_recipe(edges(pocket_floor_edges, True), edges(pocket_edges, True)),
    "pocket-chamfer": pocket_recipe(faces(26), finish_for_chamfer=True) + [
        operation("chamfer", edges(pocket_edges, True), "cm6", chamferWidth=0.2),
    ],
    "pocket-chamfer-cm4": pocket_recipe(faces(26), finish_for_chamfer=True) + [
        operation("chamfer", edges(pocket_edges, True), "cm4-long", chamferWidth=0.2),
    ],
    "recess-floor": recess_recipe(faces(25), recess_wall_faces),
    "recess-floor-rim": recess_recipe(recess_rim, recess_wall_chain),
    "recess-floor-em4": recess_recipe(faces(25), recess_wall_faces, rougher="em4"),
    "recess-floor-rim-em4": recess_recipe(recess_rim, recess_wall_chain, rougher="em4"),
    "slot-floor": [operation("slot", faces(27), "em6", leaveWalls=0, leaveFloors=0)],
    "slot-floor-rim": [operation("slot", edges(slot_floor_edges, True), "em6",
                                 leaveWalls=0, leaveFloors=0)],
    "slot-alternate": [
        operation("adaptive", faces(27), "em4", leaveWalls=0.2, leaveFloors=0.15),
        operation("flatFinish", faces(27), "em4"),
        operation("contour", faces(*range(21, 25)), "em6"),
    ],
}

all_cases = {**edge_cases, **feature_cases}
qualified_names = (
    "recess-trace",
    "recess-trace-partial",
    "recess-trace-reversed",
    "slot-trace",
    "outer-chamfer-open",
    "bore-chamfer-single",
    "outline-contour-faces",
    "outline-contour-edges",
    "open-contour-wall",
    "incomplete-closed-contour-rejected",
    "two-bores-feature",
    "one-bore-face",
    "one-bore-rim",
    "two-bores-rim-with-duplicate-feature",
    "pocket-feature",
    "pocket-floor",
    "pocket-floor-rim",
    "pocket-chamfer",
    "recess-floor-em4",
    "recess-floor-rim-em4",
    "slot-floor",
    "slot-floor-rim",
)
cases = {
    "edge": edge_cases,
    "feature": feature_cases,
    "qualified": {name: all_cases[name] for name in qualified_names},
    "all": all_cases,
}[args.group]
selected = list(dict.fromkeys(args.only)) if args.only else list(cases)
unknown = [name for name in selected if name not in cases]
if unknown:
    parser.error(f"unknown recipes in group {args.group!r}: {', '.join(unknown)}")

body = (b'--chipwise-coupon\r\nContent-Disposition: form-data; name="file"; filename="challenge.step"'
        b'\r\nContent-Type: application/step\r\n\r\n' + args.step.read_bytes()
        + b'\r\n--chipwise-coupon--\r\n')
created = request("POST", "/api/jobs", body)
job_path = "/api/jobs/" + created["jobId"]

initial = wait_for_proposal() if args.skip_default else wait_for_plan(created["rev"])
save("initial", initial)
if not args.skip_default:
    post("initial", initial)
commands = [
    {"action": "settings", "body": {
        "stock": {"mode": "offset", "sides": 0, "top": 0, "bottom": 0},
        "workholding": "none",
    }},
    *[
        {"action": "edit", "target": op["id"], "body": {"enabled": False}}
        for setup in initial["setups"] for op in setup["ops"] if op["enabled"]
    ],
]

current = request("POST", job_path + "/commands", {"commands": commands}, initial["rev"])
current = wait_for_plan(current["rev"])
save("features", request("GET", job_path + "/features"))
save("operation-kinds", request("GET", "/api/operation-kinds"))
failed = []
for name in selected:
    recipe = cases[name]
    active = []
    contour_case = "contour" in name
    if contour_case:
        current = request("POST", job_path + "/commands", {"commands": [
            {"action": "settings", "body": {"stock": {"sides": 2}}},
            {"action": "setupSettings", "target": "top", "body": {
                "origin": {"ref": "part", "x": "min", "y": "min", "z": "partTop"},
            }},
        ]}, current["rev"])
        current = wait_for_plan(current["rev"])
    try:
        for body in recipe:
            data = request("POST", job_path + "/ops", body, current["rev"])
            active.append(data["op"]["id"])
            current = wait_for_plan(data["rev"])
        if name == "recess-trace-partial":
            edited = request("PATCH", job_path + "/ops/" + active[-1], {
                "targets": edges([9, 10], False),
            }, current["rev"])
            current = wait_for_plan(edited["rev"])
        active_ops = [
            op for setup in current["setups"] for op in setup["ops"] if op["id"] in active
        ]
        save(name + "-ops", active_ops)
        save(name + "-verify", request("GET", job_path + "/verify"))
        try:
            posted = post(name, current)
            checks = []
            if posted is not None:
                for op in active_ops:
                    checks.append(check_posted_motion(name, op, posted))
            else:
                checks = [{"op": op["kind"], "pass": False, "reason": "No posted files"}
                          for op in active_ops]
            save(name + "-motion", checks)
            if not all(check["pass"] for check in checks):
                failed.append(name)
            for check in checks:
                print(f"{name}: {check}", flush=True)
        except RuntimeError as error:
            failed.append(name)
            print(f"{name}: {error}", flush=True)
        if name == "incomplete-closed-contour-rejected":
            failed.append(name)
        for op in active_ops:
            print(f"{name} {op['kind']}: {op['status']} {op.get('reason')}", flush=True)
    except RuntimeError as error:
        save(name + "-error", str(error))
        if name != "incomplete-closed-contour-rejected" or ": 422 " not in str(error):
            failed.append(name)
        print(f"{name}: {error}", flush=True)
    finally:
        if active or contour_case:
            commands = [
                {"action": "edit", "target": op, "body": {"enabled": False}} for op in active
            ]
            if contour_case:
                commands.append({"action": "settings", "body": {"stock": {"sides": 0}}})
            current = request("POST", job_path + "/commands", {"commands": commands}, current["rev"])

save("summary", {"failed": sorted(set(failed))})
raise SystemExit(bool(failed))

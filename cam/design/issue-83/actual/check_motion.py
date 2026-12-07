"""Check full and half native toolpath JSON for the L-pocket with island STEP."""
import argparse
import base64
import json
import math
from pathlib import Path
import struct
from time import monotonic, sleep
from urllib.request import Request, urlopen


def capture(url, full_path, half_path):
    def request(route, method="GET", body=None, rev=None):
        headers = {}
        if isinstance(body, bytes):
            headers["Content-Type"] = "multipart/form-data; boundary=chipwise-l-pocket"
        elif body is not None:
            headers["Content-Type"] = "application/json"
            body = json.dumps(body).encode()
        if rev is not None:
            headers["If-Match"] = f'"{rev}"'
        with urlopen(Request(url.rstrip("/") + route, data=body, method=method, headers=headers),
                     timeout=180) as response:
            return json.load(response)

    step = Path(__file__).with_name("L-pocket with island.step")
    body = (b'--chipwise-l-pocket\r\nContent-Disposition: form-data; name="file"; '
            b'filename="L-pocket with island.step"\r\nContent-Type: application/step\r\n\r\n'
            + step.read_bytes() + b"\r\n--chipwise-l-pocket--\r\n")
    created = request("/api/jobs", "POST", body)
    job = "/api/jobs/" + created["jobId"]

    def settled(rev):
        deadline = monotonic() + 300
        while monotonic() < deadline:
            snapshot = request(job)
            if (snapshot["rev"] == rev and not snapshot["planning"]
                    and snapshot["readiness"]["state"] != "checking"):
                return snapshot
            sleep(0.25)
        raise TimeoutError(f"{job} revision {rev} did not finish planning")

    initial = settled(created["rev"])
    commands = [
        {"action": "settings", "body": {
            "workholding": "none", "stock": {"mode": "offset", "sides": 2, "top": 1, "bottom": 1},
        }},
        {"action": "setupSettings", "target": "top", "body": {
            "origin": {"ref": "stock", "x": "min", "y": "min", "z": "stockTop"},
        }},
    ]
    commands.extend({"action": "edit", "target": op["id"], "body": {"enabled": False}}
                    for setup in initial["setups"] for op in setup["ops"] if op["enabled"])
    commands.append({"action": "add", "body": {
        "kind": "adaptive", "setup": "top", "toolId": "em6", "targets": {"faces": ["face-12"]},
    }})
    result = request(job + "/commands", "POST", {"commands": commands}, initial["rev"])
    full = settled(result["rev"])

    def save(snapshot, path):
        op, = [op for setup in snapshot["setups"] for op in setup["ops"] if op["enabled"]]
        if op["status"] != "generated":
            raise ValueError(f"{op['name']}: {op['status']} {op.get('reason')}")
        toolpaths = request(f"{job}/toolpaths?setup=top&rev={snapshot['rev']}")
        path.write_text(json.dumps(toolpaths))
        return op["id"]

    op_id = save(full, full_path)
    limit = {"minX": 7, "maxX": 44, "minY": 7, "maxY": 67}
    result = request(f"{job}/ops/{op_id}", "PATCH", {"params": {"containment": limit}}, full["rev"])
    save(settled(result["rev"]), half_path)


def measure(path):
    operation, = json.loads(path.read_text())["ops"]
    segments = struct.iter_unpack("<6f", base64.b64decode(operation["segments"], validate=True))
    furthest_x = furthest_y = -math.inf
    deepest_z = math.inf
    island_clearance = math.inf
    count = 0
    for (x, y, z, end_x, end_y, end_z), kind in zip(segments, operation["kinds"], strict=True):
        if kind not in {"lead", "cut", "ramp", "plunge"} or min(z, end_z) >= -1:
            continue
        dx, dy = end_x - x, end_y - y
        squared_length = dx * dx + dy * dy
        # Closest centre station anywhere along this chord to the island axis.
        t = ((28 - x) * dx + (40 - y) * dy) / squared_length if squared_length else 0
        t = max(0, min(1, t))
        clearance = math.hypot(x + t * dx - 28, y + t * dy - 40) - 8 - 3
        island_clearance = min(island_clearance, clearance)
        furthest_x = max(furthest_x, x, end_x)
        furthest_y = max(furthest_y, y, end_y)
        deepest_z = min(deepest_z, z, end_z)
        count += 1
    if not count or island_clearance < -0.001:
        raise ValueError(f"{path}: {count} engaged segments, island clearance {island_clearance} mm")
    if furthest_y <= 60 or deepest_z > -6.65:
        raise ValueError(f"{path}: upper arm or floor not reached (Y={furthest_y}, Z={deepest_z})")
    return {"engaged_segments": count, "max_center_x": furthest_x, "max_center_y": furthest_y,
            "deepest_z": deepest_z, "island_clearance": island_clearance}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("full", type=Path)
    parser.add_argument("half", type=Path)
    parser.add_argument("--capture", metavar="URL",
                        help="Upload the bundled STEP to a workbench and write both readbacks")
    args = parser.parse_args()
    if args.capture:
        capture(args.capture, args.full, args.half)
    full, half = measure(args.full), measure(args.half)
    # Six millimetres of cutter diameter are included in these checks. The
    # full pass reaches the right-hand arm. The half pass approaches the
    # X47 stock split from the left with a 3 mm cutter radius.
    if full["max_center_x"] < 80 or not 43 < half["max_center_x"] <= 44.001:
        raise SystemExit(f"Unexpected L-pocket cutting extents: full={full}, half={half}")
    print(json.dumps({"full": full, "half": half}, indent=2))

"""Capture the public Workbench API and literal posted bytes."""
from contextlib import contextmanager
from hashlib import sha256
import json
import os
from pathlib import Path
import socket
from struct import unpack_from
from subprocess import Popen, TimeoutExpired
from time import monotonic, sleep
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

import numpy as np

from geometry import bounds, floor_height, profile_distance, rotate_x, sector_distance, top_height


def save(path, value):
    path.write_text(json.dumps(value, sort_keys=True, indent=2, allow_nan=False) + "\n")


def digest(path):
    with path.open("rb") as source:
        return sha256(source.read()).hexdigest()


class Failure(Exception):
    def __init__(self, state, reason):
        self.state = state
        super().__init__(reason)


class ApiError(Exception):
    def __init__(self, code, method, path, body):
        self.code = code
        self.body = body.decode(errors="replace")
        super().__init__(f"{method} {path} returned HTTP {code}: {self.body[:300]}")


class Api:
    def __init__(self, base, timeout):
        self.base = base
        self.timeout = timeout

    def call(self, method, path, payload=None, rev=None, raw=False):
        headers = {}
        if isinstance(payload, bytes):
            headers["Content-Type"] = "multipart/form-data; boundary=chipwise-reliability"
        elif payload is not None:
            headers["Content-Type"] = "application/json"
            payload = json.dumps(payload).encode()
        if rev is not None:
            headers["If-Match"] = f'"{rev}"'
        request = Request(self.base + path, method=method, headers=headers, data=payload)
        try:
            with urlopen(request, timeout=self.timeout) as response:
                return response.read() if raw else json.load(response)
        except HTTPError as error:
            raise ApiError(error.code, method, path, error.read()) from error

    def poll(self, path, condition):
        end = monotonic() + self.timeout
        first = True
        while first or monotonic() < end:
            first = False
            record = self.call("GET", path)
            if condition(record):
                return record
            if record.get("planError"):
                raise Failure("kernel_error", str(record["planError"]))
            sleep(.05)
        raise TimeoutError(f"{path} did not settle in {self.timeout}s")


@contextmanager
def server(binary, folder, timeout):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    api = Api(f"http://127.0.0.1:{port}", timeout)
    env = {**os.environ, "RAYON_NUM_THREADS": "2", "TOKIO_WORKER_THREADS": "2",
           "CHIPWISE_STOCK_CACHE_MB": "256"}
    with (folder / "server.log").open("w") as log:
        process = Popen([str(binary), "serve", "--port", str(port), "--workspace",
                         str(folder / "workspace"), "--event-log-dir", "off"],
                        env=env, cwd=folder, stdout=log, stderr=log)
        try:
            end = monotonic() + 20
            while monotonic() < end:
                if process.poll() is not None:
                    raise Failure("server_error", f"Server exited {process.returncode}")
                try:
                    api.call("GET", "/api/operation-kinds")
                    break
                except URLError:
                    sleep(.1)
            else:
                raise TimeoutError("Server startup")
            yield api
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(5)
                except TimeoutExpired:
                    process.kill()
                    process.wait()


def mesh_faces(raw):
    """Gather triangle vertices in Workbench coordinates by public face ID."""
    magic, version, total, count, kind = unpack_from("<4s4I", raw)
    if (magic, version, total, kind) != (b"glTF", 2, len(raw), 0x4e4f534a):
        raise Failure("unsupported_mesh", "Unexpected GLB header")
    document = json.loads(raw[20:20+count])
    size, tag = unpack_from("<2I", raw, 20+count)
    if tag != 0x004e4942 or size != len(raw) - (28 + count):
        raise Failure("unsupported_mesh", "Unexpected GLB binary chunk")
    if any(set(node) & {"rotation", "scale", "matrix", "translation"} for node in document["nodes"]):
        raise Failure("unknown_frame", "GLB transform must be established before selecting a face")

    def view(index, columns, expected, types):
        accessor = document["accessors"][index]
        buffer = document["bufferViews"][accessor["bufferView"]]
        offset = buffer.get("byteOffset", 0) + accessor.get("byteOffset", 0) + 28 + count
        if accessor["type"] != expected or accessor["componentType"] not in types or buffer["buffer"] != 0:
            raise Failure("unsupported_mesh", "Unexpected GLB accessor")
        dtype = np.dtype(types[accessor["componentType"]])
        step = buffer.get("byteStride", columns * dtype.itemsize)
        return np.ndarray((accessor["count"], columns), dtype=dtype, buffer=raw,
                          offset=offset, strides=(step, dtype.itemsize))

    found = {}
    for mesh in document["meshes"]:
        for primitive in mesh["primitives"]:
            face_ids = primitive.get("extras", {}).get("faceIds")
            if not face_ids:
                continue
            if primitive.get("mode", 4) != 4:
                raise Failure("unsupported_mesh", "Part primitive is not triangles")
            xyz = view(primitive["attributes"]["POSITION"], 3, "VEC3", {5126: "<f4"})
            indices = view(primitive["indices"], 1, "SCALAR", {5125: "<u4", 5123: "<u2"}).reshape(-1, 3)
            if len(face_ids) != len(indices):
                raise Failure("unsupported_mesh", "Part face IDs do not map one-to-one to triangles")
            ids = np.asarray(face_ids)
            for face in sorted(set(face_ids)):
                triangles = xyz[indices[ids == face]].reshape(-1, 3)
                found.setdefault(face, []).append(triangles)
    if not found:
        raise Failure("unsupported_mesh", "Part GLB has no face IDs")
    return {face: np.concatenate(groups) for face, groups in found.items()}


def model_points(work, frame):
    rotation, origin = np.array(frame["rotation"]), np.array(frame["originModel"])
    return work @ rotation + origin


def pick_faces(case, part, frame):
    """Measure a known design surface on the STEP tessellation, with no strategy inference."""
    model = {face: model_points(points, frame) for face, points in part.items()}
    extent = np.concatenate(list(model.values()))
    lohi = [extent.min(axis=0), extent.max(axis=0)]
    if not np.allclose(lohi, bounds(case), atol=.12, rtol=0):
        raise Failure("unknown_frame", f"Part mesh bounds {np.round(lohi, 3).tolist()} disagree with drawing")
    result = {}
    for feature in case["features"]:
        matches = []
        for face, points in model.items():
            shape = feature["shape"]
            if shape == "sector":
                residual = np.linalg.norm(points[:, 1:], axis=1) - feature["floor"]
                inside = sector_distance(feature, points)
            else:
                chart = rotate_x(points, feature.get("index", 0))
                xy, z = chart[:, :2], chart[:, 2]
                distance = profile_distance(feature, xy)
                if shape == "bore":
                    residual = distance
                    inside = np.maximum(feature["floor"] - z, z - top_height(case, feature))
                    if np.ptp(z) < .1:
                        continue
                else:
                    residual = z - floor_height(feature, xy)
                    inside = distance
            # A radial side plane or duplicated trim edge cannot establish a floor.
            if np.max(abs(residual)) <= .018 and np.max(inside) <= .035:
                distances = np.linalg.norm(points[1::3] - points[::3], axis=1)
                cross = np.linalg.norm(np.cross(points[1::3] - points[::3],
                                                 points[2::3] - points[::3]), axis=1)
                if np.max(cross) > 1e-4 and np.max(distances) > .05:
                    matches.append((face, points.mean(axis=0).tolist()))
        if not matches:
            raise Failure("selection_unavailable", f"No tessellated face matches {feature['name']}")
        result[feature["name"]] = dict(faces=[face for face, _ in matches],
                                        centroids_model=[xyz for _, xyz in matches])
    return result


def author(case, picks, setup):
    commands = []
    for spec in case["operations"]:
        faces = sorted({face for name in spec["features"] for face in picks[name]["faces"]})
        targets = {"faces": faces}
        if spec["kind"] == "drilling":
            features = [feature for feature in case["features"] if feature["name"] in spec["features"]]
            diameters = {feature["size"][0] for feature in features}
            if len(diameters) != 1:
                raise ValueError("A drilling operation needs a single declared diameter")
            diameter = diameters.pop()
            targets = {"axial": {"mode": "diameterRange",
                                 "range": {"min": diameter - .01, "max": diameter + .01},
                                 "order": "x"}}
        fields = dict(kind=spec["kind"], setup=setup, toolId=spec["tool"],
                      targets=targets, params=spec["params"])
        if spec["index"] is not None:
            fields["orientation"] = {"kind": "rotary", "a": spec["index"]}
        commands.append(dict(action="add", body=fields))
    return commands


def expected_setup(case):
    rotary = case["family"] in {"wrapped", "indexed"}
    machine = "xyza-table" if rotary else "generic-mill"
    if case["family"] == "wrapped":
        diameter, length = 2 * case["blank"][1], case["blank"][0]
        stock = dict(mode="cylinder", axis="x", diameter=diameter, height=length,
                     axialPlacement={"anchor": "plus", "offset": 0})
    else:
        stock = dict(mode="offset", sides=0, top=0, bottom=0)
    settings = dict(machine={"profileId": machine}, stock=stock, workholding="none",
                    material="aluminum", coolant="off", post="linuxcnc")
    setup = dict(origin={"custom": case.get("origin", [0, 0, 0])}, wcs=case.get("wcs", "G54"))
    if rotary:
        setup["rotaryAxis"] = {"point": [0, 0, 0], "direction": [1, 0, 0]}
    return settings, setup


def stage(api, job, rev, *, verify):
    return api.poll(job, lambda snap: snap["rev"] == rev and not snap["planning"]
                    and (not verify or snap["readiness"]["state"] != "checking"))


def capture(api, case, model, folder, metrics):
    payload = (b'--chipwise-reliability\r\nContent-Disposition: form-data; name="file"; filename="'
               + model.name.encode("ascii") + b'"\r\nContent-Type: application/step\r\n\r\n'
               + model.read_bytes() + b'\r\n--chipwise-reliability--\r\n')
    try:
        start = monotonic()
        created = api.call("POST", "/api/jobs", payload)
        job = "/api/jobs/" + created["jobId"]
        initial = stage(api, job, created["rev"], verify=False)
        metrics["import_ms"] = round((monotonic() - start) * 1000, 2)
    except ApiError as error:
        save(folder / "import-error.json", error.body)
        raise Failure("import_rejected", str(error)) from error
    save(folder / "initial.json", initial)
    if initial.get("file", {}).get("sha256") != digest(model):
        raise Failure("import_unbound", "Imported source fingerprint did not match uploaded STEP")
    settings, setup_settings = expected_setup(case)
    start = monotonic()
    metrics["stage"] = "setup"
    changed = api.call("PATCH", job + "/settings", settings, initial["rev"])
    initial = stage(api, job, changed["rev"], verify=False)
    if not initial["setups"]:
        created = api.call("POST", job + "/setups", {"side": "top"}, initial["rev"])
        initial = stage(api, job, created["rev"], verify=False)
    setup = initial["setups"][0]["id"]
    commands = [{"action": "setupSettings", "target": setup, "body": setup_settings}]
    commands += [{"action": "edit", "target": op["id"], "body": {"enabled": False}}
                 for item in initial["setups"] for op in item["ops"] if op["enabled"]]
    changed = api.call("POST", job + "/commands", {"commands": commands}, initial["rev"])
    snapshot = stage(api, job, changed["rev"], verify=False)
    save(folder / "setup.json", snapshot)
    mesh = api.call("GET", job + f"/mesh?what=part&setup={setup}&rev={snapshot['rev']}", raw=True)
    (folder / "part.glb").write_bytes(mesh)
    frame = snapshot["setups"][0].get("frame")
    if not frame:
        raise Failure("unknown_frame", "Setup snapshot lacks a model-to-work frame")
    picks = pick_faces(case, mesh_faces(mesh), frame)
    save(folder / "picks.json", picks)
    metrics["setup_pick_ms"] = round((monotonic() - start) * 1000, 2)

    commands = author(case, picks, setup)
    save(folder / "commands.json", commands)
    start = monotonic()
    metrics["stage"] = "author"
    changed = api.call("POST", job + "/commands", {"commands": commands}, snapshot["rev"])
    metrics["stage"] = "plan"
    planned = stage(api, job, changed["rev"], verify=False)
    metrics["plan_ms"] = round((monotonic() - start) * 1000, 2)
    metrics["stage"] = "verify"
    final = stage(api, job, planned["rev"], verify=True)
    metrics["plan_verify_ms"] = round((monotonic() - start) * 1000, 2)
    save(folder / "final.json", final)
    save(folder / "saved.json", api.call("GET", job + "/file"))
    save(folder / "verify.json", api.call("GET", job + "/verify"))
    if final.get("programEmpty"):
        return
    start = monotonic()
    metrics["stage"] = "post"
    try:
        posted = api.call("POST", job + "/post", {}, final["rev"])
    except ApiError as error:
        save(folder / "post-error.json", {"http": error.code, "body": error.body})
        return
    save(folder / "post.json", posted)
    files = []
    for i, descriptor in enumerate(posted["files"]):
        name = f"program-{i + 1}.ngc"
        path = folder / name
        path.write_bytes(api.call("GET", descriptor["url"], raw=True))
        files.append({"file": name, "sha256": digest(path)})
    save(folder / "programs.json", files)
    metrics["post_download_ms"] = round((monotonic() - start) * 1000, 2)

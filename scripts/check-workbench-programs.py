#!/usr/bin/env python3
"""Compare the workbench's native programs and posted files across two builds.

Build chipwise-cam-server with --profile ci at each revision, then run:
  python3 scripts/check-workbench-programs.py capture BEFORE_BIN /tmp/programs-before
  python3 scripts/check-workbench-programs.py capture AFTER_BIN /tmp/programs-after
  python3 scripts/check-workbench-programs.py compare /tmp/programs-before /tmp/programs-after
"""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time
from urllib.request import ProxyHandler, Request, build_opener


SAMPLES = ("mold", "bracket", "manifold")
CANONICAL = "programs.json"


def canonical_programs(path):
    # A checked plan starts with SHA-256(file name + JSON payload).
    entry = path.read_bytes()
    digest, payload = entry[:32], entry[32:]
    if digest != hashlib.sha256(path.name.encode() + payload).digest():
        raise RuntimeError(f"Invalid checked plan checksum: {path}")

    # Walk the compact JSON object to copy the programs exactly as Rust wrote them.
    # Re-encoding a parsed object could mask changes in the numeric representation.
    text = payload.decode()
    decoder = json.JSONDecoder()
    offset = 1
    while offset < len(text) - 1:
        key, colon = decoder.raw_decode(text, offset)
        start = colon + 1
        value, end = decoder.raw_decode(text, start)
        if key == "programs":
            if not any(setup["toolpaths"] for setup in value):
                raise RuntimeError(f"Checked plan has no toolpaths: {path}")
            return text[start:end].encode()
        offset = end + 1
    raise RuntimeError(f"Checked plan has no programs field: {path}")


def capture(binary, destination):
    destination.mkdir(parents=True)
    opener = build_opener(ProxyHandler({}))
    with tempfile.TemporaryDirectory(prefix="chipwise-programs-") as workspace:
        with subprocess.Popen(
            [binary.resolve(), "serve", "--port", "0", "--workspace", workspace],
            stdout=subprocess.PIPE,
            text=True,
        ) as server:
            try:
                address = server.stdout.readline().strip().removeprefix("Chipwise CAM at ")
                if not address.startswith("http://127.0.0.1:"):
                    raise RuntimeError(f"Could not start workbench server: {address!r}")

                def fetch(route, body=None):
                    data = None if body is None else json.dumps(body).encode()
                    request = Request(address + route, data, {"Content-Type": "application/json"})
                    with opener.open(request, timeout=300) as response:
                        return response.read()

                posts = {post["id"]: post for post in json.loads(fetch("/api/posts"))}
                cache = Path(workspace) / ".chipwise-cache/plans-v2"
                for sample in SAMPLES:
                    capture_sample(sample, destination, cache, posts, fetch)
            finally:
                server.terminate()


def capture_sample(sample, destination, cache, posts, fetch):
    previous = set(cache.glob("*.plan"))
    started = time.monotonic()
    created = json.loads(fetch("/api/jobs", {"sample": sample}))
    job = f"/api/jobs/{created['jobId']}"
    planned = False
    while True:
        snapshot = json.loads(fetch(job))
        verification = snapshot["verification"]
        if verification.get("error") or (not snapshot["planning"] and snapshot["planRevision"] is None):
            raise RuntimeError(f"{sample} failed: {snapshot['readiness']}")
        if not planned and snapshot["planRevision"] == created["rev"]:
            planned = True
            print(f"{sample} plan ready after {time.monotonic() - started:.3f} s", flush=True)
        if verification["current"]:
            break
        time.sleep(0.25)

    entries = set(cache.glob("*.plan")) - previous
    if len(entries) != 1:
        raise RuntimeError(f"{sample} expected one fresh checked plan, found {len(entries)}")
    programs = canonical_programs(entries.pop())
    output = destination / sample
    output.mkdir()
    (output / CANONICAL).write_bytes(programs)

    # Match the initial Post panel settings in cam/web-next/workbench.js.
    post_id = snapshot["settings"]["post"]
    schema = posts[post_id]["optionsSchema"]["properties"]
    request = {
        "rev": created["rev"],
        "post": post_id,
        "programNumber": "O1001",
        "fileName": sample,
        "split": "perSetup",
        "options": {name: item["default"] for name, item in schema.items() if "default" in item},
    }
    post = json.loads(fetch(job + "/post", request))
    if not post["files"] or any(check["status"] != "pass" for check in post["checks"]):
        raise RuntimeError(f"{sample} post failed: {post['checks']}")
    for program in post["files"]:
        name = program["name"]
        if Path(name).name != name or not name.endswith(".ngc"):
            raise RuntimeError(f"{sample} unexpected posted filename: {name!r}")
        (output / name).write_bytes(fetch(program["url"]))


def compare(before, after):
    for sample in SAMPLES:
        baseline = before / sample
        candidate = after / sample
        names = {path.name for path in baseline.iterdir()}
        if CANONICAL not in names or not any(name.endswith(".ngc") for name in names):
            raise RuntimeError(f"{sample} baseline is incomplete")
        if names != {path.name for path in candidate.iterdir()}:
            raise RuntimeError(f"{sample} emitted a different set of program files")
        for name in sorted(names):
            expected = (baseline / name).read_bytes()
            if expected != (candidate / name).read_bytes():
                raise RuntimeError(f"{sample}/{name} differs")
            print(f"{sample}/{name} {len(expected)} bytes {hashlib.sha256(expected).hexdigest()}")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    capture_parser = commands.add_parser("capture", help="capture a build's programs")
    capture_parser.add_argument("binary", type=Path)
    capture_parser.add_argument("destination", type=Path)
    compare_parser = commands.add_parser("compare", help="compare two captures byte for byte")
    compare_parser.add_argument("before", type=Path)
    compare_parser.add_argument("after", type=Path)
    args = parser.parse_args()
    if args.command == "capture":
        capture(args.binary, args.destination)
    else:
        compare(args.before, args.after)


if __name__ == "__main__":
    main()

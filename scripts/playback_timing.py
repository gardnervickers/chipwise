#!/usr/bin/env python3
"""Measure one setup's own edit-to-stock time, including a feed revert.

Run scripts/playback_timing.py BIN bracket for the second setup, or add
--setup 1 --kind adaptive --restore-displayed for the incpipe roughing
scenario. A disposable server and workspace isolate the run from open jobs.
"""
import argparse
import hashlib
import json
import os
import subprocess
import tempfile
import time
import urllib.error
import urllib.request


def request(url, **kwargs):
    with urllib.request.urlopen(urllib.request.Request(url, **kwargs), timeout=180) as response:
        return response.read()


def document(url, method="GET", body=None, **headers):
    data = json.dumps(body).encode() if body is not None else None
    return json.loads(request(url, method=method, data=data,
                              headers={"Content-Type": "application/json", **headers}))


def verified(url):
    deadline = time.monotonic() + 300
    while time.monotonic() < deadline:
        job = document(url)
        if job.get("planError"):
            raise RuntimeError(job["planError"])
        if (job.get("verification") or {}).get("current"):
            return job
        time.sleep(0.05)
    raise TimeoutError("verification did not finish")


def announce(events, revision, setup):
    deadline = time.monotonic() + 300
    for line in events:
        if time.monotonic() >= deadline:
            break
        if not line.startswith(b"data:"):
            continue
        event = json.loads(line[5:])
        if event.get("rev") != revision:
            continue
        if event.get("state") == "error":
            raise RuntimeError(event)
        if event.get("type") == "playback" and event["setup"] == setup:
            return
    raise TimeoutError("the edited setup was not announced")


def measure(args, root):
    url = root + "/api/jobs"
    opened = document(url, "POST", {"sample": args.sample})
    url += "/" + opened["jobId"]
    job = verified(url)
    setup = job["setups"][args.setup - 1]
    selected = setup["id"]
    eligible = [o for o in setup["ops"] if o.get("enabled", True)
                and o.get("params", {}).get("feed", {}).get("value")]
    op = next((o for o in eligible if args.kind is None or o["kind"] == args.kind), None)
    if op is None:
        kinds = sorted({o["kind"] for o in eligible})
        raise ValueError(f"No matching operation in {selected}. Available feed kinds are {kinds}")
    setting = op["params"]["feed"]
    initial = setting["value"]
    # The snapshot rounds calculated rates for display. Reset restores
    # the original calculation, including its unrounded native value.
    restore = ({"params": {"feed": initial}} if args.restore_displayed or setting.get("source") == "override"
               else {"reset": ["feed"]})

    def manifest(rev):
        value = document(f"{url}/sim?rev={rev}&setup={selected}")
        assert (value["rev"], value["setup"]) == (rev, selected)
        return value

    def geometry(value):
        keys = ["from", "to", "arc", "spline", "tool", "kind", "op", "interp", "move"]
        data = [value["segments"].get(k) for k in keys]
        return hashlib.sha256(json.dumps(data, sort_keys=True).encode()).hexdigest()

    first = manifest(job["rev"])
    last = first["volume"]
    request(root + last["url"])
    for label, edit in [("edit", {"params": {"feed": initial * args.factor}}), ("revert", restore)]:
        with urllib.request.urlopen(url + "/events", timeout=180) as events:
            start = time.monotonic()
            changed = document(url + "/ops/" + op["id"], "PATCH", edit,
                               **{"If-Match": str(job["rev"]), "Prefer": "respond-async"})
            rev = changed["rev"]
            announce(events, rev, selected)
            announced = time.monotonic() - start
            current = manifest(rev)
            volume = current["volume"]
            transferred = 0
            if not volume.get("key") or last.get("key") != volume["key"]:
                transferred = len(request(root + volume["url"]))
            ready = time.monotonic() - start
        print(json.dumps(dict(sample=args.sample, setup=selected, op=op["id"], event=label,
                              patch=edit, announced_s=announced, playable_s=ready,
                              volume_bytes=transferred, playback_s=current["total"],
                              initial_playback_s=first["total"],
                              remaining_mm3=current["summary"]["remainingMm3"],
                              initial_remaining_mm3=first["summary"]["remainingMm3"],
                              geometry_changed=geometry(first) != geometry(current))), flush=True)
        if label == "revert":
            assert geometry(first) == geometry(current)
            if not args.restore_displayed:
                assert first["total"] == current["total"]
        job = verified(url)
        last = volume


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("sample")
    parser.add_argument("--setup", type=int, default=2, help="one-based setup position")
    parser.add_argument("--kind")
    parser.add_argument("--restore-displayed", action="store_true",
                        help="re-enter the rounded display value, as in incpipe s6b")
    parser.add_argument("--factor", type=float, default=0.9)
    parser.add_argument("--port", type=int, default=18937)
    args = parser.parse_args()
    root = f"http://127.0.0.1:{args.port}"
    with tempfile.TemporaryDirectory() as workspace:
        server = subprocess.Popen([args.binary, "serve", "--port", str(args.port),
                                   "--workspace", workspace, "--event-log-dir", "off"],
                                  env=dict(os.environ, CHIPWISE_CAM_TIMINGS="1"))
        try:
            for _ in range(100):
                if server.poll() is not None:
                    raise RuntimeError("server exited during startup")
                try:
                    request(root + "/api/manifest")
                    break
                except urllib.error.URLError:
                    time.sleep(0.1)
            else:
                raise TimeoutError("server did not start")
            measure(args, root)
        finally:
            server.terminate()
            server.wait(timeout=10)


if __name__ == "__main__":
    main()

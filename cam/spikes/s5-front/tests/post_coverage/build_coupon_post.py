#!/usr/bin/env python3
"""Build the coupon verifier from the exact libraries in the cached camcheck."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess

REQUIRED = {"chipwise_camcheck", "chipwise_geom", "chipwise_sim", "chipwise_toolpath",
            "chipwise_tools", "serde", "serde_json"}
CAMCHECK_SHA = "c99bad6e1c81651cb0cb7380291df26b5cbfc17d5bc22b53d4a624125ff6acc3"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("camcheck", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--local-build", action="store_true",
                        help="use the matching libraries of a local Cargo release test executable")
    args = parser.parse_args()
    if not args.local_build and hashlib.sha256(args.camcheck.read_bytes()).hexdigest() != CAMCHECK_SHA:
        parser.error("pinned production camcheck SHA-256 mismatch")
    release = args.camcheck.parent.parent
    fingerprint = release / ".fingerprint"
    crate = args.camcheck.name.removeprefix("chipwise_cam-")
    receipt = fingerprint / f"chipwise-cam-{crate}/test-lib-chipwise_cam.json"
    if not args.camcheck.is_file() or not receipt.is_file():
        parser.error("expected the Cargo test executable under release/deps with its build metadata")
    dependencies = json.loads(receipt.read_bytes())["deps"]
    matched = {}
    for _, name, _, stamp in dependencies:
        if name not in REQUIRED:
            continue
        digest = stamp.to_bytes(8, "little").hex()
        for candidate in fingerprint.glob(f"*/lib-{name}"):
            if candidate.read_text() == digest:
                suffix = candidate.parent.name.rsplit("-", 1)[1]
                matched[name] = release / "deps" / f"lib{name}-{suffix}.rlib"
                break
    if REQUIRED - matched.keys():
        parser.error(f"missing matching libraries {sorted(REQUIRED - matched.keys())}")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    lto = "thin" if args.local_build else "fat"
    cmd = ["rustc", "--edition=2024", str(Path(__file__).with_name("coupon_post.rs")),
           "-L", f"dependency={release / 'deps'}", "-C", "opt-level=2",
           "-C", f"lto={lto}", "-C", "embed-bitcode=yes", "-o", str(args.output)]
    if subprocess.check_output(["uname", "-s"], text=True).strip() == "Darwin":
        sdk = subprocess.check_output(["xcrun", "--show-sdk-path"], text=True).strip()
        cmd.extend(["-C", "linker=/usr/bin/clang", "-C", "link-arg=-isysroot", "-C", f"link-arg={sdk}"])
    for name, library in sorted(matched.items()):
        cmd.extend(["--extern", f"{name}={library}"])
    subprocess.run(cmd, check=True)


if __name__ == "__main__":
    main()

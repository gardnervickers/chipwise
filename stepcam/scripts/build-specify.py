#!/usr/bin/env python3
"""Build the distinct conservative STEP-unit extractor in the project Nix shell.

Usage: nix develop -c python scripts/build-specify.py [--output DIRECTORY]
This never overwrites the upstream downloadable Specify release or any web site.
"""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
POLICY = "uniform-file-units-v1"
SOURCES = {
    "specify-core": {
        "repository": "https://github.com/pzfreo/specify-core",
        "commit": "70f0496286b3a7c5c4cd435588a5490bd1b97a75",
        "archive_sha256": "692df559d1e1e569e55f35faded8e69c187c82320f6c3c9f7bd5481cf92c331c",
        "patch": "patches/specify-uniform-units-v1.patch",
    },
    "quiddity": {
        "repository": "https://github.com/pzfreo/quiddity",
        "commit": "dcba9d38c2b769d416b9d3cc086401b008dfe8fd",
        "archive_sha256": "9a8f7b93eeb3a6d4693bcaffc5d3f13d89d5ef5aaf7f41ec550700c8269c2369",
        "patch": "patches/haecceity-uniform-units-v1.patch",
    },
}
LOCK = "patches/specify-uniform-units-v1.Cargo.lock"

def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()

def output(command: list[str]) -> str:
    return subprocess.check_output(command, text=True).strip()

def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    compiler = output(["rustc", "-Vv"])
    if not compiler.startswith("rustc 1.91.1 "):
        raise SystemExit("Use the project default Nix shell (Rust 1.91.1).")
    sources = {name: {**value, "patch_sha256": sha(ROOT / value["patch"])} for name, value in SOURCES.items()}
    identity = {"policy": POLICY, "sources": sources, "lock_sha256": sha(ROOT / LOCK),
                "build_script_sha256": sha(Path(__file__)), "compiler": compiler,
                "wasm_pack": output(["wasm-pack", "--version"]), "target": "wasm32-unknown-unknown",
                "profile": "release", "wasm_opt": False}
    cohort = hashlib.sha256(json.dumps(identity, sort_keys=True).encode()).hexdigest()
    candidate = ROOT / ".cache/specify-unit-candidates" / cohort
    destination = (args.output or candidate / "artifact").resolve()
    if destination.exists():
        raise SystemExit(f"Refusing to overwrite existing artifact directory: {destination}")
    cache = ROOT / ".cache/upstream"
    cache.mkdir(parents=True, exist_ok=True)
    candidate.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="build-", dir=candidate) as temporary:
        work = Path(temporary)
        for name, info in sources.items():
            archive = cache / f"{name}-{info['commit']}.tar.gz"
            if not archive.exists():
                url = f"https://codeload.github.com/pzfreo/{name}/tar.gz/{info['commit']}"
                with urllib.request.urlopen(url) as response, archive.with_suffix(".download").open("wb") as stream:
                    shutil.copyfileobj(response, stream)
                os.replace(archive.with_suffix(".download"), archive)
            if sha(archive) != info["archive_sha256"]:
                raise SystemExit(f"Source archive hash mismatch: {archive}")
            with tarfile.open(archive) as tar:
                tar.extractall(work, filter="data")
            tree = work / f"{name}-{info['commit']}"
            subprocess.run(["patch", "--batch", "-p1", "-i", str(ROOT / info["patch"])], cwd=tree, check=True)
        specify = work / f"specify-core-{sources['specify-core']['commit']}"
        shutil.copy2(ROOT / LOCK, specify / "Cargo.lock")
        source_manifest = {str(p.relative_to(work)): sha(p) for p in sorted(work.rglob("*")) if p.is_file()}
        (candidate / "source-files.json").write_text(json.dumps(source_manifest, sort_keys=True, indent=2) + "\n")
        env = os.environ.copy()
        if env.get("RUSTFLAGS") or env.get("CARGO_ENCODED_RUSTFLAGS"):
            raise SystemExit("Unset RUSTFLAGS and CARGO_ENCODED_RUSTFLAGS; this candidate pins its complete compiler flags.")
        env["RUSTFLAGS"] = f"--remap-path-prefix={work}=/chipwise-specify-sources"
        env["CARGO_TARGET_DIR"] = str(candidate / "target")
        command = ["wasm-pack", "build", str(specify / "crates/specify-core-wasm"), "--release", "--target", "web",
                   "--no-typescript", "--no-pack", "--no-opt", "--out-dir", str(destination), "--", "--locked"]
        subprocess.run(command, env=env, check=True)
        (destination / "package.json").write_text('{"type":"module"}\n')
        files = {p.name: sha(p) for p in sorted(destination.iterdir()) if p.is_file()}
        manifest = {"schemaVersion": 1, "policy": POLICY, "sourceCohortSha256": cohort,
                    "provenance": identity, "source_files_sha256": sha(candidate / "source-files.json"),
                    "command": ["nix", "develop", "-c", "python", "scripts/build-specify.py"],
                    "native_build_command": command, "rustflags": ["--remap-path-prefix=<build-source>=/chipwise-specify-sources"],
                    "files": files, "qualification": "unreviewed-built-candidate",
                    "reproducibility": "source-and-toolchain-pinned; no independent byte-reproduction claim"}
        (destination / "artifact-manifest.json").write_text(json.dumps(manifest, sort_keys=True, indent=2) + "\n")
    print(json.dumps({"artifact": str(destination), "manifest_sha256": sha(destination / "artifact-manifest.json"),
                      "sourceCohortSha256": cohort, "files": files}, indent=2))

if __name__ == "__main__":
    main()

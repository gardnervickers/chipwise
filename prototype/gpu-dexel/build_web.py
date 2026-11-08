#!/usr/bin/env python3
"""Build an immutable, isolated WASM/WebGPU proof site; no product UI activation."""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
PROTOTYPE = Path(__file__).resolve().parent
EXCLUDED = {"target", ".cache", "__pycache__", ".DS_Store"}

def files(root: Path) -> dict[str, str]:
    return {str(path.relative_to(root)): hashlib.sha256(path.read_bytes()).hexdigest()
            for path in sorted(root.rglob("*")) if path.is_file()
            and not (set(path.relative_to(root).parts) & EXCLUDED)}

def fingerprint(manifest: dict[str, str]) -> str:
    return hashlib.sha256(json.dumps(manifest, sort_keys=True).encode()).hexdigest()

def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="new isolated output directory; existing outputs are never replaced")
    args = parser.parse_args()
    source_files = files(PROTOTYPE)
    for required in ["Cargo.toml", "Cargo.lock", "core/src/lib.rs", "core/src/dexel.wgsl",
                     "web-crate/src/lib.rs", "oracle/oracle.mjs", "oracle/fixtures.json", "web/index.html"]:
        if required not in source_files:
            raise SystemExit(f"Prototype source is incomplete: {required}")
    cohort = fingerprint(source_files)
    destination = (args.output or ROOT / ".cache/prototype-builds/gpu-dexel" / cohort / "site").resolve()
    if destination.exists():
        raise SystemExit(f"Refusing to replace an existing proof artifact: {destination}")
    snapshots = ROOT / ".cache/prototype-source-snapshots"
    snapshots.mkdir(parents=True, exist_ok=True)
    snapshot = snapshots / f"gpu-dexel-{cohort}"
    if not snapshot.exists():
        with tempfile.TemporaryDirectory(prefix="gpu-source-", dir=snapshots) as temporary:
            staged = Path(temporary) / "source"
            for relative in source_files:
                target = staged / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(PROTOTYPE / relative, target)
            if files(staged) != source_files or files(PROTOTYPE) != source_files:
                raise SystemExit("Prototype changed during source capture; retry after its handoff")
            os.rename(staged, snapshot)
    if files(snapshot) != source_files:
        raise SystemExit("Retained prototype source snapshot was changed")
    compiler = subprocess.check_output(["rustc", "-Vv"], text=True).strip()
    wasm_pack = subprocess.check_output(["wasm-pack", "--version"], text=True).strip()
    environment = os.environ.copy()
    if environment.get("RUSTFLAGS") or environment.get("CARGO_ENCODED_RUSTFLAGS"):
        raise SystemExit("Unset ambient Rust flags for this identified prototype build")
    environment["CARGO_TARGET_DIR"] = str(ROOT / ".cache/gpu-dexel-target-wasm")
    environment["CARGO_HOME"] = str(ROOT / ".cache/gpu-dexel-cargo-home")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="gpu-site-", dir=destination.parent) as temporary:
        site = Path(temporary) / "site"
        site.mkdir()
        command = ["wasm-pack", "build", str(snapshot / "web-crate"), "--release", "--target", "web",
                   "--no-typescript", "--no-pack", "--no-opt", "--out-name", "gpu_dexel_web",
                   "--out-dir", str(site / "wasm"), "--", "--locked"]
        subprocess.run(command, env=environment, check=True)
        for name in ["web", "oracle"]:
            shutil.copytree(snapshot / name, site / name)
        artifacts = files(site)
        manifest = {"schemaVersion": 1, "scope": "Experimental sampled-ray tri-dexel actual WebGPU proof; no product UI or machining acceptance",
                    "sourceRoot": str(snapshot), "sourceCohortSha256": cohort, "sourceFiles": source_files,
                    "artifactRoot": str(destination), "artifactFiles": artifacts,
                    "shaderSha256": source_files["core/src/dexel.wgsl"],
                    "fixturesSha256": source_files["oracle/fixtures.json"],
                    "oracleSha256": source_files["oracle/oracle.mjs"],
                    "cargoLockSha256": source_files["Cargo.lock"], "compiler": compiler,
                    "wasmPack": wasm_pack, "command": command,
                    "actualGpuExecution": "not established by this build; requires native and browser receipts"}
        (site / "build-info.json").write_text(json.dumps(manifest, sort_keys=True, indent=2) + "\n")
        if files(snapshot) != source_files:
            raise SystemExit("Immutable prototype source changed during compilation")
        os.rename(site, destination)
    print(json.dumps({"artifact": str(destination), "source": str(snapshot), "cohort": cohort,
                      "shaderSha256": source_files["core/src/dexel.wgsl"],
                      "buildInfoSha256": hashlib.sha256((destination / "build-info.json").read_bytes()).hexdigest()}, indent=2))

if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Build and check Chipwise through its native and Fusion entry points."""
from pathlib import Path
import json
import subprocess
import tarfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]


def run(*command):
    subprocess.run(command, cwd=ROOT, check=True)


def check_distributions():
    """Keep native build inputs in the sdist and runtime state out of packages."""
    version = tomllib.loads((ROOT / "pyproject.toml").read_text())["project"]["version"]
    source = ROOT / "dist" / f"chipwise-{version}.tar.gz"
    wheel = ROOT / "dist" / f"chipwise-{version}-py3-none-any.whl"
    with tarfile.open(source) as archive:
        names = {str(Path(name).relative_to(f"chipwise-{version}"))
                 for name in archive.getnames()}
    required = {"Cargo.toml", "Cargo.lock", "crates/chipwise-feeds/Cargo.toml",
                "crates/chipwise-feeds/build.rs",
                "crates/chipwise-feeds/src/bin/chipwise-feeds-native.rs",
                "mymill_feeds/native_backend.py", "mymill_feeds/native_calculations.py",
                "fusion_addins/MymillCuttingData/dashboard.js",
                "scripts/install_fusion_addins.py",
                "cam/scripts/fetch_camlib.py", "cam/upstream-sources.json",
                "cam/web-next/index.html", "cam/web-next/vendor/three.module.min.js",
                "cam/web-next/vendor/LICENSE",
                "cam/web-fable/index.html", "cam/web-fable/styles.css",
                "cam/tools/default-library.json",
                "crates/chipwise-cam/Cargo.toml", "crates/chipwise-post/Cargo.toml",
                "crates/chipwise-cam-server/Cargo.toml",
                "crates/chipwise-engagement/Cargo.toml", "crates/chipwise-engagement/src/lib.rs",
                "crates/chipwise-engagement/src/main.rs", "crates/chipwise-engagement/src/swept_stock.rs"}
    pins = json.loads((ROOT / "cam/upstream-sources.json").read_text())
    required.update(str(Path("cam") / patch["path"])
                    for dependency in pins.values() for patch in dependency["patches"])
    required.update(str(path.relative_to(ROOT)) for path in (ROOT / "cam/web-fable/js").glob("*.js"))
    for crate in ("chipwise-feeds", "chipwise-engagement"):
        required.update(str(path.relative_to(ROOT)) for path in
                        (ROOT / "crates" / crate / "src").rglob("*") if path.is_file())
    missing = required - names
    if missing:
        raise SystemExit(f"Source distribution is missing required inputs: {sorted(missing)}")
    with zipfile.ZipFile(wheel) as archive:
        wheel_names = set(archive.namelist())
    for name in names | wheel_names:
        parts = Path(name).parts
        if ("runtime.json" in parts or ".mymill-feeds-session.yaml" in parts
                or "archive" in parts or "stepcam" in parts
                or "target" in parts or "node_modules" in parts or ".cache" in parts or parts[:2] == ("cam", "vendor")):
            raise SystemExit(f"Distribution contains excluded runtime/archive content: {name}")


def main():
    run("python", "cam/scripts/fetch_camlib.py")
    run("cargo", "build", "--locked", "--release", "-p", "chipwise-feeds",
        "--bin", "chipwise-feeds-native")
    run("cargo", "build", "--locked", "--release", "-p", "chipwise-engagement", "-p", "chipwise-gcode")
    run("cargo", "test", "--workspace", "--locked", "--release")
    run("python", "-m", "pytest", "-q")
    run("python", "-m", "pytest", "-q", "cam/acceptance/test_force_limited_raster.py",
        "cam/acceptance/test_cutter_challenges.py", "cam/acceptance/test_measured_side_force.py")
    dashboards = sorted(str(path) for path in (ROOT / "tests").glob("dashboard_*.test.cjs"))
    if not dashboards:
        raise SystemExit("No Fusion dashboard tests were found")
    run("node", "--test", *dashboards)
    run("node", "--test", *sorted(str(path) for path in (ROOT / "cam/web-fable/tests").glob("*.test.mjs")))
    run("python", "scripts/generate-rust-feeds-fixtures.py", "--check")
    run("python", "-m", "build", "--no-isolation")
    check_distributions()


if __name__ == "__main__":
    main()

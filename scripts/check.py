#!/usr/bin/env python3
"""Build and check Chipwise through its native and Fusion entry points."""
import argparse
from dataclasses import dataclass
import json
import os
from pathlib import Path, PurePosixPath
import shlex
import subprocess
import sys
import tarfile
import time
import tomllib
from typing import Callable
import zipfile

ROOT = Path(__file__).resolve().parents[1]
FEEDS = "chipwise-feeds"
CAMCHECK = "chipwise-camcheck"
CAM_SERVER = "chipwise-cam-server"


@dataclass(frozen=True)
class Step:
    name: str
    action: tuple[str, ...] | Callable[[], None]
    reason: str = ""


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
                "cam/tools/default-library.json",
                "crates/chipwise-cam/Cargo.toml", "crates/chipwise-post/Cargo.toml",
                "crates/chipwise-cam-server/Cargo.toml"}
    required.update(str(path.relative_to(ROOT)) for path in
                    (ROOT / "crates/chipwise-feeds/src").rglob("*") if path.is_file())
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


def dashboard_command():
    dashboards = sorted(str(path.relative_to(ROOT)) for path in (ROOT / "tests").glob("dashboard_*.test.cjs"))
    if not dashboards:
        raise SystemExit("No Fusion dashboard tests were found")
    return ("node", "--test", *dashboards)


FETCH = ("python", "cam/scripts/fetch_camlib.py")
FEEDS_BIN = ("cargo", "build", "--locked", "--release", "-p", FEEDS,
             "--bin", "chipwise-feeds-native")
RUST_TEST = ("cargo", "test", "--locked", "--release")
PYTEST = ("python", "-m", "pytest", "-q")
FEEDS_FIXTURES = ("python", "scripts/generate-rust-feeds-fixtures.py", "--check")
BUILD_DISTRIBUTIONS = ("python", "-m", "build", "--no-isolation")


def check_cam_fast():
    for command in ("run", "diff"):
        subprocess.run(("python", "scripts/acceptance.py", command, "--tier", "fast"),
                       cwd=ROOT, check=True)


CAM_FAST_STEP = "CAM acceptance fast run and baseline diff"


def full_plan():
    return [
        Step("Verify pinned CAM dependencies", FETCH),
        Step("Build native feeds executable", FEEDS_BIN),
        Step("Rust tests", (*RUST_TEST, "--workspace")),
        Step("Python tests", PYTEST),
        Step("Fusion dashboard tests", dashboard_command()),
        Step("Check frozen feeds fixtures", FEEDS_FIXTURES),
        Step("Build Python distributions", BUILD_DISTRIBUTIONS),
        Step("Check Python distributions", check_distributions),
        Step(CAM_FAST_STEP, check_cam_fast),
    ]


def capture(*command):
    return subprocess.check_output(command, cwd=ROOT)


def changed_files(since=None):
    base_command = ("git", "rev-parse", "--verify", "--end-of-options", f"{since}^{{commit}}") if since else (
        "git", "merge-base", "HEAD", "origin/main")
    base = os.fsdecode(capture(*base_command)).strip()
    diff = ("git", "diff", "--name-only", "--no-renames", "-z")
    outputs = (
        capture(*diff, base, "HEAD", "--"),
        capture(*diff, "--cached", "HEAD", "--"),
        capture(*diff, "--"),
        capture("git", "ls-files", "--others", "--exclude-standard", "-z"),
    )
    return base, {os.fsdecode(path) for output in outputs for path in output.split(b"\0") if path}


def vendoring_input(path):
    return path in {"cam/scripts/fetch_camlib.py", "cam/upstream-sources.json"} or (
        path.startswith("cam/patches/") and path.endswith(".patch"))


def packaging_input(path):
    return path.startswith("MANIFEST") or path in {
        "pyproject.toml", "setup.py", "setup.cfg", "scripts/install_fusion_addins.py",
    }


def rust_workspace_input(path):
    return path.startswith(".cargo/") or path in {
        "Cargo.toml", "Cargo.lock", "rust-toolchain", "rust-toolchain.toml", "flake.nix", "flake.lock",
    }


# Files and directories read outside the consuming crate. Trailing slashes
# match directories, while the other entries match exact paths.
RUST_ASSETS = (
    ("tests/fixtures/rust-feeds/", (FEEDS,)),
    ("tests/fixtures/mill-config/", ("chipwise-tools",)),
    ("tests/fixtures/native-face-apply-normalization.json", ("chipwise-cutter", "chipwise-tools")),
    ("crates/chipwise-tools/tests/fixtures/fusion-shop-library.json", ("chipwise-cutter",)),
    ("crates/chipwise-geom/tests/fixtures/mesh/mold.json.gz", ("chipwise-contact",)),
    ("crates/chipwise-feeds/src/tables/builtin_profiles.json", ("chipwise-cam",)),
    ("mymill_feeds/profiles/machines/", ("chipwise-tools",)),
    ("cam/tools/", ("chipwise-tools", "chipwise-cutter", "chipwise-cam")),
    ("cam/tools/default-library.json", ("chipwise-part-insight",)),
    ("cam/samples/", ("chipwise-cam", CAM_SERVER, "chipwise-part-insight")),
    ("cam/fixtures/", ("chipwise-cam", CAM_SERVER)),
    ("cam/acceptance/check_ngc.py", ("chipwise-cam", CAM_SERVER)),
    ("cam/acceptance/challenges.json", ("chipwise-cam", CAM_SERVER)),
    ("cam/gcode-fixtures/", ("chipwise-gcode", "chipwise-gcode-cli")),
    ("cam/report/", ("chipwise-report",)),
    ("cam/web-next/", (CAM_SERVER,)),
    ("cam/vendor/camlib/fixtures/operations/parallel.json", ("chipwise-cam",)),
    ("cam/vendor/camlib/fixtures/operations/roughing-adaptive.json", ("chipwise-cam",)),
)


def server_fingerprint_input(path):
    # The server hashes each package's manifests, build script, sources and
    # schema for its plan cache, plus the pinned vendor and catalog inputs.
    # See crates/chipwise-cam-server/src/build_fingerprint.rs.
    parts = path.split("/")
    return (
        path.startswith(("cam/vendor/", "mymill_feeds/profiles/", "mymill_feeds/data/"))
        or path in {"cam/tools/default-library.json", "cam/upstream-sources.json"}
        or (len(parts) >= 3 and parts[0] == "crates"
            and (parts[2] in {"src", "schema"}
                 or (len(parts) == 3 and parts[2] in {"Cargo.toml", "build.rs"})))
    )


def rust_asset_packages(path):
    packages = {
        name
        for asset, names in RUST_ASSETS
        if path == asset or (asset.endswith("/") and path.startswith(asset))
        for name in names
    }
    if server_fingerprint_input(path):
        packages.add(CAM_SERVER)
    return packages


def docs_file(path):
    # The G-code contract is read by a Rust test.
    return (path.endswith(".md") and path != "crates/chipwise-gcode/CONTRACT.md"
            and not server_fingerprint_input(path))


def rust_input(path):
    return (rust_workspace_input(path) or vendoring_input(path)
            or path in {".rustfmt.toml", "rustfmt.toml"}
            or (path.startswith("crates/") and path != "crates/layers.toml")
            or bool(rust_asset_packages(path)))


def workspace_packages(metadata):
    members = set(metadata["workspace_members"])
    return {package["name"]: package for package in metadata["packages"] if package["id"] in members}


def crate_changes(files, metadata):
    packages = workspace_packages(metadata)
    root = Path(metadata["workspace_root"])
    roots = {name: Path(package["manifest_path"]).parent.relative_to(root)
             for name, package in packages.items()}
    changed = set(packages) if any(map(rust_workspace_input, files)) else set()
    affected = set()
    for path in files:
        changed.update(name for name, directory in roots.items()
                       if PurePosixPath(path).is_relative_to(directory))
        affected.update(rust_asset_packages(path) & packages.keys())
    affected.update(changed)
    if any(map(vendoring_input, files)):
        for name, package in packages.items():
            if any(dependency.get("path") and Path(dependency["path"]).is_relative_to(root / "cam/vendor")
                   for dependency in package["dependencies"]):
                affected.add(name)

    reverse = {name: set() for name in packages}
    for name, package in packages.items():
        for dependency in package["dependencies"]:
            if dependency["name"] in reverse and dependency.get("source") is None:
                reverse[dependency["name"]].add(name)
    tests = set(affected)
    pending = list(affected)
    while pending:
        for dependent in reverse[pending.pop()] - tests:
            tests.add(dependent)
            pending.append(dependent)

    # A dev dependency is relevant for cargo test but not for the camcheck binary.
    runtime = set()
    pending = [CAMCHECK] if CAMCHECK in packages else []
    while pending:
        name = pending.pop()
        if name not in runtime:
            runtime.add(name)
            pending.extend(dep["name"] for dep in packages[name]["dependencies"]
                           if dep.get("kind") != "dev" and dep.get("source") is None
                           and dep["name"] in packages)
    return changed, tests, affected & runtime


def rust_packages(names):
    return tuple(arg for name in sorted(names) for arg in ("-p", name))


def fast_plan(changes, metadata, all_checks=False):
    files = {path for path in changes if not docs_file(path)}
    changed, tests, camcheck_inputs = crate_changes(files, metadata) if metadata else (set(), set(), set())
    camcheck_inputs.update(path for path in files if path == "scripts/acceptance.py"
                           or path.startswith("cam/acceptance/metrics/"))
    fetch = all_checks or any(map(vendoring_input, files))
    dist = fetch or any(map(packaging_input, files))
    fixtures = all_checks or FEEDS in changed or any(
        path.startswith(("mymill_feeds/", "tests/fixtures/mill-config/", "tests/fixtures/rust-feeds/"))
        or path == "scripts/generate-rust-feeds-fixtures.py" for path in files)
    pytest = fixtures or FEEDS in tests or any(
        path.endswith(".py") or path.startswith(("cam/acceptance/", "tests/fixtures/", "mymill_feeds/"))
        or path in {"pytest.ini", "pyproject.toml", "crates/layers.toml"} for path in files)
    dashboards = all_checks or any(
        path.startswith("fusion_addins/") or PurePosixPath(path).match("tests/dashboard_*.test.cjs")
        for path in files)

    plan = [Step("Check crate layers", ("python", "scripts/check_crate_layers.py"), "always")]
    if fetch:
        plan.append(Step("Verify pinned CAM dependencies", FETCH, "vendoring inputs"))
    if all_checks or files.intersection({".rustfmt.toml", "rustfmt.toml"}):
        plan.append(Step("Rust formatting", ("cargo", "fmt", "--all", "--check"), "workspace-wide"))
    elif changed:
        plan.append(Step("Rust formatting", ("cargo", "fmt", "--check", *rust_packages(changed)),
                         "changed workspace crates"))
    if pytest:
        plan.append(Step("Build native feeds executable", FEEDS_BIN, "required by Python tests"))
    if all_checks:
        plan.append(Step("Rust tests", (*RUST_TEST, "--workspace"), "workspace-wide"))
    elif tests:
        plan.append(Step("Rust tests", (*RUST_TEST, *rust_packages(tests)),
                         "changed workspace crates and reverse dependents"))
    if all_checks or camcheck_inputs:
        reason = "all inputs" if all_checks else "changed CAM acceptance inputs " + ", ".join(sorted(camcheck_inputs))
        plan.append(Step(CAM_FAST_STEP, check_cam_fast, reason))
    if pytest:
        plan.append(Step("Python tests", PYTEST, "Python tests or their inputs changed"))
    if dashboards:
        plan.append(Step("Fusion dashboard tests", dashboard_command(), "Fusion or dashboard test inputs changed"))
    if fixtures:
        plan.append(Step("Check frozen feeds fixtures", FEEDS_FIXTURES, "feeds or fixture inputs changed"))
    if dist:
        plan.extend([Step("Build Python distributions", BUILD_DISTRIBUTIONS, "distribution inputs changed"),
                     Step("Check Python distributions", check_distributions, "distribution inputs changed")])
    return plan


def execute_plan(plan):
    timings = []
    try:
        for step in plan:
            print(f"\n{step.name}", flush=True)
            start = time.monotonic()
            try:
                if callable(step.action):
                    step.action()
                else:
                    subprocess.run(step.action, cwd=ROOT, check=True)
            finally:
                timings.append((step.name, time.monotonic() - start))
    finally:
        print("\nCheck timings (seconds)")
        for name, seconds in timings:
            print(f"  {name:<40} {seconds:9.2f}")
        print(f"  {'Step total':<40} {sum(seconds for _, seconds in timings):9.2f}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fast", action="store_true", help="check only affected inputs")
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--all", action="store_true", help="select every fast-tier check")
    selection.add_argument("--since", metavar="REF", help="compare against REF instead of the origin/main merge base")
    parser.add_argument("--dry-run", action="store_true", help="print the plan and exit")
    args = parser.parse_args()
    if not args.fast and (args.all or args.since):
        parser.error("--all and --since require --fast")

    if "CARGO_BUILD_JOBS" in os.environ:
        jobs_reason = "from the environment"
    else:
        cpus = os.cpu_count() or 1
        os.environ["CARGO_BUILD_JOBS"] = str(max(1, cpus // 2))
        jobs_reason = f"half of {cpus} logical CPUs, minimum one"
    print(f"CARGO_BUILD_JOBS={os.environ['CARGO_BUILD_JOBS']} ({jobs_reason})", flush=True)

    try:
        if args.fast:
            if args.all:
                paths = set()
                print("Fast checks for all inputs (--all)")
            else:
                base, paths = changed_files(args.since)
                print(f"Fast checks for changes since {base}, including staged and unstaged files")
                for path in sorted(paths):
                    print(f"  {path}")
            metadata = None
            if any(rust_input(path) for path in paths if not docs_file(path)):
                metadata = json.loads(capture("cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"))
            plan = fast_plan(paths, metadata, args.all)
        else:
            plan = full_plan()

        print("Check plan")
        for step in plan:
            reason = f" ({step.reason})" if step.reason else ""
            print(f"  {step.name}{reason}")
            if not callable(step.action):
                print(f"    {shlex.join(step.action)}")
        if not args.dry_run:
            execute_plan(plan)
    except (OSError, subprocess.CalledProcessError) as error:
        print(f"Check failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

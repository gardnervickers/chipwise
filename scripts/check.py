#!/usr/bin/env python3
"""Build and check Chipwise through its native and Python entry points."""
import argparse
from dataclasses import dataclass
import json
import os
from pathlib import Path, PurePosixPath
from runpy import run_path
import shlex
import subprocess
import sys
import tempfile
import tarfile
import threading
import time
import tomllib
from typing import Callable
import zipfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import suite_rules  # noqa: E402
FEEDS = "chipwise-feeds"
CAMCHECK = "chipwise-camcheck"
CAM_SERVER = "chipwise-cam-server"


@dataclass(frozen=True)
class Step:
    name: str
    action: tuple[str, ...] | Callable[[], None]
    reason: str = ""
    # Steps run in plan order within a lane, and lanes run side by side.
    # Steps without a lane run first, one at a time.
    lane: str = ""
    # Run even after an earlier step in the same lane failed.
    always: bool = False


def check_distributions():
    """Keep native build inputs in the sdist and runtime state out of packages."""
    version = tomllib.loads((ROOT / "pyproject.toml").read_text())["project"]["version"]
    source = ROOT / "dist" / f"chipwise-{version}.tar.gz"
    wheel = ROOT / "dist" / f"chipwise-{version}-py3-none-any.whl"
    with tarfile.open(source) as archive:
        names = {str(Path(name).relative_to(f"chipwise-{version}"))
                 for name in archive.getnames()}
    # The Python command suite ships only its native calculator and inputs.
    # Requiring a partial CAM checkout here used to hide missing library sources.
    required = {"setup.py", "Cargo.toml", "Cargo.lock", "nix/feeds.nix",
                "flake.nix", "flake.lock", "crates/chipwise-feeds/build.rs",
                "mymill_feeds/native_backend.py", "mymill_feeds/native_calculations.py"}
    native = {"chipwise-feeds", "chipwise-trig"}
    for crate in native:
        required.add(f"crates/{crate}/Cargo.toml")
        required.update(str(path.relative_to(ROOT)) for path in
                        (ROOT / "crates" / crate / "src").rglob("*") if path.is_file())
    missing = required - names
    if missing:
        raise SystemExit(f"Source distribution is missing required inputs: {sorted(missing)}")
    with zipfile.ZipFile(wheel) as archive:
        wheel_names = set(archive.namelist())
        pin = "mymill_feeds/_native.sha256"
        digest = run_path(str(ROOT / "mymill_feeds/native_backend.py"))["source_digest"]()
        if pin not in wheel_names or archive.read(pin).decode("ascii").strip() != digest:
            raise SystemExit("Wheel is missing its calculator source digest or contains a stale one")
    for name in names | wheel_names:
        path = Path(name)
        parts = path.parts
        if (parts[:1] == ("cam",) or parts[:2] == ("docs", "research")
                or (len(parts) > 1 and parts[0] == "crates" and parts[1] not in native)):
            raise SystemExit(f"Calculator distribution contains CAM inputs: {name}")
        if {"runtime.json", ".mymill-feeds-session.yaml", "archive", "stepcam",
                "target", "node_modules", ".cache"} & set(parts):
            raise SystemExit(f"Distribution contains excluded runtime/archive content: {name}")


WORKBENCH_DIRS = ("cam/lab/", "cam/workbench/")
WORKBENCH_TESTS = tuple(f"{d}tests/*.test.mjs" for d in WORKBENCH_DIRS)


def workbench_command():
    tests = sorted(str(path.relative_to(ROOT)) for pattern in WORKBENCH_TESTS for path in ROOT.glob(pattern))
    if not tests:
        raise SystemExit("No Workbench unit tests were found")
    return ("node", "--test", *tests)


# The workbench is TypeScript; the bundle the server builds does not typecheck it.
WORKBENCH_TYPECHECK = ("tsc", "-p", "cam/workbench")


FETCH = ("python", "cam/scripts/fetch_camlib.py")
FEEDS_BIN = ("cargo", "build", "--locked", "--release", "-p", FEEDS,
             "--bin", "chipwise-feeds-native")
RUST_TEST = ("python", "scripts/rust_tests.py")
PYTEST = ("python", "-m", "pytest", "-q")
# Python tests that read the Rust sources: the slow list and release oracles
# must name real tests, and preflight's contract-test scan must still find the
# tests it names. A Rust change can break them without touching a .py file.
RUST_INVENTORY_TESTS = (*PYTEST, "tests/test_rust_tests.py", "tests/test_preflight.py")
BUILD_DISTRIBUTIONS = ("python", "-m", "build", "--no-isolation")


def acceptance_command(environ=os.environ):
    """The fast acceptance run and its baseline diff, with a thread count of its own.

    The run is one process that should plan on every core. RAYON_NUM_THREADS in
    the caller's environment is the pool each Rust test gets (2 under
    chipwise-build). With it this lane took 317 s where it takes about 100 s,
    so the step drops it. CHIPWISE_ACCEPTANCE_THREADS sets a limit when one is
    wanted.
    """
    threads = environ.get("CHIPWISE_ACCEPTANCE_THREADS")
    pool = ("env", f"RAYON_NUM_THREADS={threads}") if threads else ("env", "-u", "RAYON_NUM_THREADS")
    return (*pool, "sh", "-c", "python scripts/acceptance.py run --tier fast"
                               " && python scripts/acceptance.py diff --tier fast")


CHECK_CAM_FAST = acceptance_command()


CAM_FAST_STEP = "CAM acceptance fast run and baseline diff"
CAM_QUALITY_STEP = "Advisory posted toolpath quality comparison"


# Report Rust build time separately from the suite budget.
BUILD_RUST_STEP = "Build Rust tests"
BUILD_RUST = ("cargo", "nextest", "list", "--locked", "--cargo-profile", "ci", "--workspace",
              "--list-type", "binaries-only", "--message-format", "json")


def build_rust_tests(metadata):
    # Keep nextest's binaries and matching Cargo graph local to this check.
    # The Rust lane can start the tests while the CAM lane builds its binary.
    for name, command in [
        ("cargo.json", ("cargo", "metadata", "--locked", "--format-version", "1")),
        ("binaries.json", BUILD_RUST),
    ]:
        print(f"+ {shlex.join(command)}", flush=True)
        with (metadata / name).open("wb") as output:
            subprocess.run(command, cwd=ROOT, stdout=output, check=True)


def full_plan(metadata):
    return [
        Step("Verify pinned CAM dependencies", FETCH),
        Step(BUILD_RUST_STEP, lambda: build_rust_tests(metadata)),
        Step("Rust tests", (*RUST_TEST, "--build-metadata", str(metadata), "--workspace"), lane="rust"),
        Step("Build native feeds executable", FEEDS_BIN, lane="python"),
        Step("Python tests", PYTEST, lane="python"),
        Step("Build Python distributions", BUILD_DISTRIBUTIONS, lane="python"),
        Step("Check Python distributions", check_distributions, lane="python"),
        Step("Workbench unit tests", workbench_command(), lane="node"),
        Step("Workbench typecheck", WORKBENCH_TYPECHECK, lane="node"),
        Step(CAM_FAST_STEP, CHECK_CAM_FAST, lane="cam"),
        Step(CAM_QUALITY_STEP, ("python", "scripts/quality_bench.py", "check"), lane="cam"),
    ]


def slow_plan():
    return [Step("Rust slow tier", (*RUST_TEST, "--tier", "slow", "--workspace")),
            Step("Slow plan budgets", ("scripts/timing.sh", "--tier", "slow"), always=True)]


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
        "pyproject.toml", "setup.py", "setup.cfg",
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
    ("cam/samples/", ("chipwise-cam", CAM_SERVER)),
    ("cam/fixtures/", ("chipwise-cam", CAM_SERVER)),
    ("cam/acceptance/check_ngc.py", ("chipwise-cam", CAM_SERVER)),
    ("cam/acceptance/challenges.json", ("chipwise-cam", CAM_SERVER)),
    ("cam/gcode-fixtures/", ("chipwise-gcode", "chipwise-gcode-cli")),
    ("cam/report/", ("chipwise-report",)),
    ("cam/lab/", (CAM_SERVER,)),
    ("cam/workbench/", (CAM_SERVER,)),
)


def rust_asset_packages(path):
    return {
        name
        for asset, names in RUST_ASSETS
        if path == asset or (asset.endswith("/") and path.startswith(asset))
        for name in names
    }


def docs_file(path):
    # The G-code contract is read by a Rust test.
    return path.endswith(".md") and path != "crates/chipwise-gcode/CONTRACT.md"


def rust_input(path):
    return (rust_workspace_input(path) or vendoring_input(path)
            or path in {".rustfmt.toml", "rustfmt.toml"}
            or (path.startswith("crates/") and path != "crates/layers.toml")
            or bool(rust_asset_packages(path)))


def rust_inventory_input(path):
    return (path.startswith("crates/") and path.endswith(".rs")) or path in {
        "scripts/slow-tests.txt", "scripts/release-oracles.txt"}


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
    pytest = all_checks or FEEDS in changed or FEEDS in tests or any(
        path.endswith(".py") or path.startswith(("cam/acceptance/", "tests/fixtures/", "mymill_feeds/"))
        or path in {"pytest.ini", "pyproject.toml", "crates/layers.toml"} for path in files)

    plan = [Step("Check crate layers", ("python", "scripts/check_crate_layers.py"), "always")]
    if fetch:
        plan.append(Step("Verify pinned CAM dependencies", FETCH, "vendoring inputs"))
    if all_checks or files.intersection({".rustfmt.toml", "rustfmt.toml"}):
        plan.append(Step("Rust formatting", ("cargo", "fmt", "--all", "--check"), "workspace-wide"))
    elif changed:
        plan.append(Step("Rust formatting",
                         ("python", "scripts/fmt_changed.py", *rust_packages(changed), "--",
                          *sorted(path for path in files if path.endswith(".rs"))),
                         "changed Rust files; other diffs in changed crates are advisory"))
    if pytest:
        plan.append(Step("Build native feeds executable", FEEDS_BIN, "required by Python tests", "python"))
    if all_checks:
        plan.append(Step("Rust tests", (*RUST_TEST, "--workspace"), "workspace-wide", "rust"))
    elif tests:
        plan.append(Step("Rust tests", (*RUST_TEST, *rust_packages(tests)),
                         "changed workspace crates and reverse dependents", "rust"))
    if all_checks or camcheck_inputs:
        reason = "all inputs" if all_checks else "changed CAM acceptance inputs " + ", ".join(sorted(camcheck_inputs))
        plan.append(Step(CAM_FAST_STEP, CHECK_CAM_FAST, reason, "cam"))
    if pytest:
        plan.append(Step("Python tests", PYTEST, "Python tests or their inputs changed", "python"))
    elif any(map(rust_inventory_input, files)):
        plan.append(Step("Rust test inventories", RUST_INVENTORY_TESTS, "Rust sources or test lists changed"))
    if all_checks or any(path.startswith(WORKBENCH_DIRS) for path in changes):
        plan.append(Step("Workbench unit tests", workbench_command(), "workbench inputs", "node"))
        plan.append(Step("Workbench typecheck", WORKBENCH_TYPECHECK, "workbench inputs", "node"))
    if dist:
        plan.extend([Step("Build Python distributions", BUILD_DISTRIBUTIONS, "distribution inputs changed", "python"),
                     Step("Check Python distributions", check_distributions, "distribution inputs changed",
                          "python")])
    return plan


OUTPUT = threading.Lock()


def emit(prefix, text):
    with OUTPUT:
        for line in text.splitlines():
            print(f"{prefix}{line}", flush=True)


def run_step(step, prefix):
    """Run one step, prefixing its output when lanes share the terminal."""
    emit(prefix, f"== {step.name}")
    if callable(step.action):
        step.action()
        return
    with subprocess.Popen(step.action, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          text=True, errors="replace", bufsize=1) as process:
        for line in process.stdout:
            emit(prefix, line.rstrip("\n"))
    if process.returncode:
        raise subprocess.CalledProcessError(process.returncode, step.action)


def run_lane(steps, prefix, timings, failures):
    failed = False
    for step in steps:
        if failed and not step.always:
            continue
        start = time.monotonic()
        try:
            run_step(step, prefix)
        except (OSError, subprocess.CalledProcessError, SystemExit) as error:
            failures.append((step.name, error))
            emit(prefix, f"!! {step.name} failed: {error}")
            failed = True
        finally:
            timings.append((step.name, time.monotonic() - start))


def execute_plan(plan):
    """Run lane-less steps in order, then every lane side by side.

    A failed step stops its own lane; the other lanes finish so one run reports
    every red area. Raises CalledProcessError when anything failed.
    """
    timings, failures = [], []
    started = time.monotonic()
    lanes = {}
    for step in plan:
        if step.lane:
            lanes.setdefault(step.lane, []).append(step)
    try:
        run_lane([step for step in plan if not step.lane], "", timings, failures)
        if not failures and lanes:
            width = max(map(len, lanes))
            threads = [threading.Thread(target=run_lane, args=(steps, f"[{lane:<{width}}] ", timings, failures))
                       for lane, steps in lanes.items()]
            for thread in threads:
                thread.start()
            for thread in threads:
                thread.join()
    finally:
        print("\nCheck timings (seconds)")
        for name, seconds in timings:
            print(f"  {name:<40} {seconds:9.2f}")
        wall = time.monotonic() - started
        print(f"  {'Step total':<40} {sum(seconds for _, seconds in timings):9.2f}")
        print(f"  {'Wall clock':<40} {wall:9.2f}", flush=True)
    if failures:
        for name, error in failures:
            print(f"Failed: {name}: {error}", file=sys.stderr)
        raise subprocess.CalledProcessError(1, [name for name, _ in failures])
    return wall, dict(timings)


def check_suite_time(wall, timings):
    """Report a full check's wall time less its Rust build against the suite cap, with the build
    beside it. Raises when the cap is enforced and broken."""
    build = timings.get(BUILD_RUST_STEP, 0.0)
    slow = len(suite_rules.parse_slow_list(suite_rules.SLOW_LIST.read_text()))
    line, passed = suite_rules.suite_time_verdict(wall - build, slow, *suite_rules.host_load(),
                                                 suite_rules.suite_cap_enforced(), build=build)
    print("\n" + line, flush=True)
    if not passed:
        raise subprocess.CalledProcessError(1, ["suite time"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fast", action="store_true", help="check only affected inputs")
    parser.add_argument("--slow", action="store_true",
                        help="run the slow Rust tests, release oracles and slow planning budgets")
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--all", action="store_true", help="select every fast-tier check")
    selection.add_argument("--since", metavar="REF", help="compare against REF instead of the origin/main merge base")
    parser.add_argument("--dry-run", action="store_true", help="print the plan and exit")
    args = parser.parse_args()
    if not args.fast and (args.all or args.since):
        parser.error("--all and --since require --fast")
    if args.fast and args.slow:
        parser.error("--fast and --slow are separate tiers")

    # Several lanes share each host. Cap build and test parallelism at eight
    # unless the caller chose otherwise.
    for name in ("CARGO_BUILD_JOBS", "RUST_TEST_THREADS"):
        reason = "from the environment" if name in os.environ else "lane default"
        os.environ.setdefault(name, "8")
        print(f"{name}={os.environ[name]} ({reason})", flush=True)

    metadata_dir = None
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
        elif args.slow:
            plan = slow_plan()
        else:
            metadata_dir = tempfile.TemporaryDirectory(prefix="chipwise-nextest-")
            plan = full_plan(Path(metadata_dir.name))

        print("Check plan")
        for step in plan:
            reason = f" ({step.reason})" if step.reason else ""
            lane = f" [{step.lane}]" if step.lane else ""
            print(f"  {step.name}{lane}{reason}")
            if not callable(step.action):
                print(f"    {shlex.join(step.action)}")
        if not args.dry_run:
            wall, timings = execute_plan(plan)
            if not args.fast and not args.slow:
                check_suite_time(wall, timings)
    except (OSError, subprocess.CalledProcessError) as error:
        print(f"Check failed: {error}", file=sys.stderr)
        return 1
    finally:
        if metadata_dir is not None:
            metadata_dir.cleanup()
    return 0


if __name__ == "__main__":
    sys.exit(main())

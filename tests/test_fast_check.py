"""Exercise fast check planning without calling Cargo or building Rust."""

import pytest

from scripts.check import CAM_FAST_STEP, RUST_INVENTORY_TESTS, acceptance_command, fast_plan, rust_input


@pytest.fixture
def metadata():
    dependencies = {
        "chipwise-geom": [],
        "chipwise-sim": ["chipwise-geom"],
        "chipwise-camcheck": ["chipwise-sim"],
        "chipwise-ops-test": ["chipwise-camcheck"],
        "chipwise-feeds": [],
        "chipwise-tools": [],
        "chipwise-cutter": ["chipwise-tools"],
        "chipwise-contact": [],
        "chipwise-report": [],
        "chipwise-part-insight": [],
        "chipwise-cam": ["chipwise-feeds"],
        "chipwise-cam-server": ["chipwise-cam", "chipwise-report"],
    }
    root = "/chipwise"
    return {
        "workspace_root": root,
        "workspace_members": list(dependencies),
        "packages": [
            {"name": name, "id": name, "manifest_path": f"{root}/crates/{name}/Cargo.toml",
             "dependencies": [{"name": dep, "source": None} for dep in deps]}
            for name, deps in dependencies.items()
        ],
    }


def plan_for(path, metadata):
    return {step.name: step.action for step in fast_plan({path}, metadata)}


def test_sim_change_selects_transitive_reverse_dependents_and_camcheck(metadata):
    plan = plan_for("crates/chipwise-sim/src/lib.rs", metadata)
    assert plan["Rust formatting"] == ("python", "scripts/fmt_changed.py", "-p", "chipwise-sim",
                                       "--", "crates/chipwise-sim/src/lib.rs")
    assert plan["Rust tests"] == (
        "python", "scripts/rust_tests.py", "-p", "chipwise-camcheck",
        "-p", "chipwise-ops-test", "-p", "chipwise-sim",
    )
    assert CAM_FAST_STEP in plan
    assert "Python tests" not in plan
    assert "Build Python distributions" not in plan
    assert "Verify pinned CAM dependencies" not in plan


def test_camcheck_change_selects_only_its_tests_reverse_dependents_and_acceptance(metadata):
    plan = plan_for("crates/chipwise-camcheck/src/bin/chipwise-camcheck.rs", metadata)
    assert plan["Rust tests"] == (
        "python", "scripts/rust_tests.py", "-p", "chipwise-camcheck", "-p", "chipwise-ops-test",
    )
    assert CAM_FAST_STEP in plan


@pytest.mark.parametrize("path", [
    "docs/planner.md",
    "crates/chipwise-camcheck/README.md",
    "cam/acceptance/README.md",
    "cam/acceptance/metrics/README.md",
])
def test_documentation_only_selects_only_layer_check(path, metadata):
    assert plan_for(path, metadata) == {"Check crate layers": ("python", "scripts/check_crate_layers.py")}


@pytest.mark.parametrize("path", [
    "cam/acceptance/metrics/reference/coupon/pocket-box/flat6.fast.json",
    "cam/acceptance/metrics/reference/coupon/pocket-box/flat6.full.json",
    "cam/acceptance/metrics/bands.json",
    "cam/acceptance/metrics/strategies.json",
    "scripts/acceptance.py",
])
def test_acceptance_input_change_selects_baseline_diff_without_cargo_metadata(path):
    plan = plan_for(path, None)
    assert CAM_FAST_STEP in plan
    assert "Rust tests" not in plan


@pytest.mark.parametrize("path", ["cam/acceptance/check_ngc.py", "cam/acceptance/challenges.json"])
def test_posted_program_checker_inputs_select_cam_tests(path, metadata):
    assert rust_input(path)
    plan = plan_for(path, metadata)
    assert plan["Rust tests"] == (
        "python", "scripts/rust_tests.py", "-p", "chipwise-cam", "-p", "chipwise-cam-server",
    )
    assert "Rust formatting" not in plan
    assert CAM_FAST_STEP not in plan


@pytest.mark.parametrize(("path", "reader"), [
    ("cam/tools/default-library.json", "chipwise-part-insight"),
    ("tests/fixtures/native-face-apply-normalization.json", "chipwise-tools"),
    ("tests/fixtures/native-face-apply-normalization.json", "chipwise-cutter"),
    ("crates/chipwise-tools/tests/fixtures/fusion-shop-library.json", "chipwise-cutter"),
    ("crates/chipwise-geom/tests/fixtures/mesh/mold.json.gz", "chipwise-contact"),
    ("crates/chipwise-feeds/src/tables/builtin_profiles.json", "chipwise-cam"),
    ("crates/chipwise-report/tests/fixtures/manifold/job.json", "chipwise-report"),
    ("crates/chipwise-report/tests/fixtures/not-ready/verify.json", "chipwise-report"),
])
def test_asset_change_selects_reader_tests(path, reader, metadata):
    assert rust_input(path)
    assert reader in plan_for(path, metadata)["Rust tests"]


def test_unrelated_feeds_change_selects_rust_and_python_with_native_prerequisite(metadata):
    plan = plan_for("crates/chipwise-feeds/src/lib.rs", metadata)
    assert {"Python tests", "Build native feeds executable", "Rust tests"} <= plan.keys()
    assert CAM_FAST_STEP not in plan


@pytest.mark.parametrize("path", [
    "crates/chipwise-cam/tests/spec_capabilities.rs",
    "crates/chipwise-cam-server/src/next/tests/wrapped.rs",
    "scripts/release-oracles.txt",
    "scripts/slow-tests.txt",
])
def test_rust_sources_and_test_lists_select_the_inventory_tests(path, metadata):
    # A renamed or re-marked Rust test can leave a list naming a test that is gone.
    plan = plan_for(path, metadata)
    assert plan["Rust test inventories"] == RUST_INVENTORY_TESTS
    assert "Python tests" not in plan


@pytest.mark.parametrize("path", [
    "crates/chipwise-report/tests/fixtures/manifold/job.json",
    "crates/chipwise-camcheck/README.md",
])
def test_rust_inputs_that_hold_no_tests_leave_the_inventories_alone(path, metadata):
    assert "Rust test inventories" not in plan_for(path, metadata)


def test_the_full_python_tests_include_the_inventories(metadata):
    plan = plan_for("scripts/rust_tests.py", metadata)
    assert "Python tests" in plan and "Rust test inventories" not in plan


def test_packaging_and_dependency_inputs_select_their_own_checks(metadata):
    package = plan_for("MANIFEST.in", metadata)
    assert {"Build Python distributions", "Check Python distributions"} <= package.keys()
    assert "Verify pinned CAM dependencies" not in package
    pin = plan_for("cam/upstream-sources.json", metadata)
    assert {"Verify pinned CAM dependencies", "Build Python distributions", "Check Python distributions"} <= pin.keys()


def test_the_acceptance_step_does_not_inherit_the_rust_tests_thread_pool():
    # RAYON_NUM_THREADS is the pool per Rust test; the acceptance run plans on every core.
    command = acceptance_command({"RAYON_NUM_THREADS": "2"})
    assert command[:3] == ("env", "-u", "RAYON_NUM_THREADS")
    assert command[3:5] == ("sh", "-c") and "acceptance.py run --tier fast" in command[5]
    limited = acceptance_command({"RAYON_NUM_THREADS": "2", "CHIPWISE_ACCEPTANCE_THREADS": "8"})
    assert limited[:2] == ("env", "RAYON_NUM_THREADS=8")

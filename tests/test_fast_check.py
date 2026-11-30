"""Exercise fast check planning without calling Cargo or building Rust."""

import pytest

from scripts.check import CAM_FAST_STEP, fast_plan


@pytest.fixture
def metadata():
    dependencies = {
        "chipwise-geom": [],
        "chipwise-sim": ["chipwise-geom"],
        "chipwise-camcheck": ["chipwise-sim"],
        "chipwise-ops-test": ["chipwise-camcheck"],
        "chipwise-feeds": [],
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
    assert plan["Rust formatting"] == ("cargo", "fmt", "--check", "-p", "chipwise-sim")
    assert plan["Rust tests"] == (
        "cargo", "test", "--locked", "--release", "-p", "chipwise-camcheck",
        "-p", "chipwise-ops-test", "-p", "chipwise-sim",
    )
    assert CAM_FAST_STEP in plan
    assert "Python tests" not in plan
    assert "Build Python distributions" not in plan
    assert "Verify pinned CAM dependencies" not in plan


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


def test_unrelated_feeds_change_selects_fixtures_and_python_with_native_prerequisite(metadata):
    plan = plan_for("crates/chipwise-feeds/src/lib.rs", metadata)
    assert {"Python tests", "Build native feeds executable", "Check frozen feeds fixtures"} <= plan.keys()
    assert CAM_FAST_STEP not in plan
    assert "Fusion dashboard tests" not in plan


def test_fusion_and_packaging_inputs_select_their_own_checks(metadata):
    fusion = plan_for("fusion_addins/MymillCuttingData/dashboard.js", metadata)
    assert "Fusion dashboard tests" in fusion
    assert "Build Python distributions" not in fusion
    package = plan_for("MANIFEST.in", metadata)
    assert {"Build Python distributions", "Check Python distributions"} <= package.keys()
    assert "Verify pinned CAM dependencies" not in package
    pin = plan_for("cam/upstream-sources.json", metadata)
    assert {"Verify pinned CAM dependencies", "Build Python distributions", "Check Python distributions"} <= pin.keys()

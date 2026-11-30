"""Exercise the crate-layer check through its command-line entry point."""

from pathlib import Path
import subprocess
import sys

import pytest

ROOT = Path(__file__).resolve().parents[1]
CHECKER = ROOT / "scripts/check_crate_layers.py"
LAYERS = (ROOT / "crates/layers.toml").read_text()


def run_checker(root):
    return subprocess.run(
        [sys.executable, str(CHECKER), str(root)],
        capture_output=True,
        text=True,
        check=False,
    )


def write_crate(root, name, dependencies=""):
    path = root / "crates" / name / "Cargo.toml"
    path.parent.mkdir()
    path.write_text(f'[package]\nname = "{name}"\n{dependencies}\n')


@pytest.fixture
def workspace(tmp_path):
    (tmp_path / "crates").mkdir()
    (tmp_path / "crates/layers.toml").write_text(LAYERS)
    (tmp_path / "Cargo.toml").write_text('[workspace]\nmembers = ["crates/chipwise-*"]\n')
    return tmp_path


def test_real_workspace_passes():
    result = run_checker(ROOT)
    assert result.returncode == 0, result.stderr


@pytest.mark.parametrize(
    "crate, section, dependency, declaration, rule",
    [
        (
            "chipwise-ops-surface", "dependencies", "chipwise-ops-prismatic",
            'chipwise-ops-prismatic = "*"',
            "strategy crates cannot depend on strategy crates",
        ),
        (
            "chipwise-ops-surface", "dev-dependencies", "chipwise-ops-prismatic",
            'chipwise-ops-prismatic = "*"',
            "strategy crates cannot depend on strategy crates",
        ),
        (
            "chipwise-geom", "dependencies", "chipwise-camcore",
            'chipwise-camcore = "*"',
            "cannot depend on higher rank",
        ),
        (
            "chipwise-camcheck", "dependencies", "chipwise-ops-rotary",
            'chipwise-ops-rotary = "*"',
            "chipwise-camcheck cannot depend on strategy or app crates",
        ),
        (
            "chipwise-geom", "build-dependencies", "chipwise-camcore",
            'hidden = { package = "chipwise-camcore", version = "*" }',
            "cannot depend on higher rank",
        ),
        (
            "chipwise-ops-rotary", "dependencies", "chipwise-camcheck",
            'chipwise-camcheck = "*"',
            "cannot depend on higher rank",
        ),
    ],
)
def test_invalid_edges(workspace, crate, section, dependency, declaration, rule):
    write_crate(workspace, dependency)
    write_crate(workspace, crate, f"[{section}]\n{declaration}")
    result = run_checker(workspace)
    assert result.returncode == 1
    assert f"{crate} [{section}] -> {dependency}" in result.stderr
    assert rule in result.stderr


def test_target_dependencies_resolve_workspace_renames_and_report_all_errors(workspace):
    with (workspace / "Cargo.toml").open("a") as manifest:
        manifest.write(
            '\n[workspace.dependencies]\n'
            'hidden = { package = "chipwise-ops-prismatic", version = "*" }\n'
        )
    write_crate(workspace, "chipwise-ops-prismatic")
    write_crate(
        workspace, "chipwise-ops-surface",
        '[target.\'cfg(unix)\'.build-dependencies]\nhidden.workspace = true\n'
        '[target.\'cfg(windows)\'.dev-dependencies]\nhidden.workspace = true',
    )
    result = run_checker(workspace)
    assert result.returncode == 1
    assert "[target.cfg(unix).build-dependencies] -> chipwise-ops-prismatic" in result.stderr
    assert "[target.cfg(windows).dev-dependencies] -> chipwise-ops-prismatic" in result.stderr
    assert result.stderr.count("strategy crates cannot depend on strategy crates") == 2


@pytest.mark.parametrize("section", ["dev-dependencies", "target.'cfg(unix)'.dev-dependencies"])
def test_strategies_can_use_the_harness_in_tests(workspace, section):
    write_crate(workspace, "chipwise-camcheck")
    write_crate(workspace, "chipwise-ops-multiaxis", f'[{section}]\nchipwise-camcheck = "*"')
    result = run_checker(workspace)
    assert result.returncode == 0, result.stderr


def test_unlisted_crate_fails(workspace):
    write_crate(workspace, "chipwise-unknown")
    result = run_checker(workspace)
    assert result.returncode == 1
    assert "chipwise-unknown [package]: add it to crates/layers.toml" in result.stderr


@pytest.mark.parametrize("entry", ['{ rank = true, tier = "library" }', '{ rank = 20, tier = "other" }'])
def test_malformed_layer_fails_even_if_the_crate_is_absent(workspace, entry):
    with (workspace / "crates/layers.toml").open("a") as layers:
        layers.write(f"\nchipwise-invalid = {entry}\n")
    result = run_checker(workspace)
    assert result.returncode == 1
    assert "chipwise-invalid [crates/layers.toml]: add a positive integer rank and a valid tier" in result.stderr

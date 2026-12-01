import hashlib
import json
import os
from pathlib import Path
import subprocess

import pytest

from make_challenge_part import generate_part


pytest.importorskip("OCC", reason="Run generator checks with nix develop .#trials")
pytestmark = pytest.mark.filterwarnings(
    "ignore:builtin type (SwigPyPacked|SwigPyObject|swigvarlink) has no __module__ attribute:DeprecationWarning",
)


# Plates and blocks covering the shoulder, chamfer, fillet, and spherical recess.
SEEDS = (0, 1, 3, 14, 42)


@pytest.fixture(scope="module", params=SEEDS)
def generated_part(request, tmp_path_factory):
    seed = request.param
    step, spec = generate_part(seed, tmp_path_factory.mktemp(f"seed-{seed}"))
    return seed, step, json.loads(spec.read_text(encoding="utf-8"))


def test_step_is_reproducible(tmp_path, capfd):
    first_step, first_spec = generate_part(42, tmp_path / "first")
    next_step, next_spec = generate_part(42, tmp_path / "second")
    other_step, _ = generate_part(43, tmp_path / "third")
    assert first_step.read_bytes() == next_step.read_bytes()
    assert first_spec.read_bytes() == next_spec.read_bytes()
    assert first_step.read_bytes() != other_step.read_bytes()
    assert capfd.readouterr().out == ""


def test_export_is_a_valid_solid_with_matching_bounds(generated_part):
    from OCC.Core.Bnd import Bnd_Box
    from OCC.Core.BRepBndLib import brepbndlib
    from OCC.Core.BRepCheck import BRepCheck_Analyzer
    from OCC.Core.IFSelect import IFSelect_RetDone
    from OCC.Core.STEPControl import STEPControl_Reader
    from OCC.Core.TopAbs import TopAbs_SOLID
    from OCC.Core.TopExp import TopExp_Explorer

    seed, step, spec = generated_part
    assert spec["id"] == step.stem
    assert spec["seed"] == seed
    assert spec["frame"] == "stock-top-center"

    reader = STEPControl_Reader()
    assert reader.ReadFile(str(step)) == IFSelect_RetDone
    assert reader.TransferRoots() == 1
    shape = reader.OneShape()
    solids = TopExp_Explorer(shape, TopAbs_SOLID)
    assert solids.More()
    assert BRepCheck_Analyzer(solids.Current()).IsValid()
    solids.Next()
    assert not solids.More()

    length, width, thickness = spec["overall_mm"]
    stock = spec["stock_box_mm"]
    assert stock["minimum"] == [-length / 2 - 2, -width / 2 - 2, -thickness - 2]
    assert stock["maximum"] == [length / 2 + 2, width / 2 + 2, 0]
    datum = spec["feature_boxes_mm"]["exclude-region"]
    assert datum["minimum"] == [-length / 2, -width / 2, -thickness - 1]
    assert datum["maximum"] == [-length / 2 + 20, -width / 2 + 20, -1]

    bounds = Bnd_Box()
    brepbndlib.AddOptimal(shape, bounds, False, False)
    assert bounds.Get() == pytest.approx(
        (-length / 2, -width / 2, -thickness - 1, length / 2, width / 2, -1),
        abs=1e-5,
    )


def test_generated_step_imports_in_chipwise(generated_part, tmp_path):
    binary = os.environ.get("CHIPWISE_TRIALS_CAM")
    if not binary:
        pytest.skip("Set CHIPWISE_TRIALS_CAM to a built chipwise-cam to test its STEP importer")
    _, step, _ = generated_part
    out = tmp_path / "plan.json"
    result = subprocess.run(
        [Path(binary).resolve(), "plan", step, "--out", out],
        check=False, capture_output=True, text=True, timeout=60,
    )
    assert result.returncode == 0, result.stderr
    plan = json.loads(out.read_text(encoding="utf-8"))
    assert plan["job"]["step"] == {
        "filename": step.name,
        "sha256": hashlib.sha256(step.read_bytes()).hexdigest(),
    }

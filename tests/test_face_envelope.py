"""Regression for the actual T14 Fusion face-mill envelope rejection."""
from dataclasses import replace

import pytest

from mymill_feeds.calculator import calculate, resolve_defaults
from mymill_feeds.models import Range
from mymill_feeds.profiles import load_machine_profile, load_material_profile, load_strategy_profile
from mymill_feeds.recipe_cli import _tool_from_record


def test_t14_torque_failure_is_explained_without_relaxing_engagement():
    tool, _ = _tool_from_record({
        "type": "face mill", "BMC": "carbide", "unit": "millimeters",
        "geometry": {"DC": 50, "NOF": 4, "LB": 48, "LCF": 12, "RE": .7874},
    }, index=0, default_tool_material="carbide")
    # Preserve the old imported classification (a bull nose with the old 30
    # degree helix default) solely to reproduce its failure. Current face
    # imports require explicit data; see test_face_defaults.py.
    tool = replace(tool, family="bullnose_endmill", helix_angle_deg=30.0)
    machine = load_machine_profile("mymill")
    machine = replace(machine, power_scale=machine.power_scale*.75,
                      torque_scale=machine.torque_scale*.75)
    material = load_material_profile("aluminum")
    strategy = load_strategy_profile("facing")
    chip = resolve_defaults(machine, tool, material, strategy)["chipload"].final_range
    chip = Range(chip.minimum, chip.midpoint)
    fixed = calculate(machine, tool, material, strategy, doc_mm=Range.fixed(1),
                      woc_mm=Range(17.5, 25), chipload=chip, restarts=0)
    assert fixed.result is None
    assert "torque_max" in fixed.error
    # 2.151 N m sharp-tool load x 1.25 tool-wear factor.
    assert "2.689 N m required, 1.374 N m available" in fixed.error
    assert fixed.best_attempt.violations.keys() == {"power_max", "torque_max"}
    assert fixed.request.constraints.doc_mm == Range.fixed(1)

    # A separately requested shallower cut is feasible in the same model.
    shallow = calculate(machine, tool, material, strategy, doc_mm=Range.fixed(.4),
                        woc_mm=Range(17.5, 25), chipload=chip, restarts=0)
    assert shallow.result is not None
    assert shallow.result.valid
    assert shallow.result.doc_mm == .4

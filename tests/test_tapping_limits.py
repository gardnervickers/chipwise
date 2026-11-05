"""A tap that is too much for the spindle says by how much and what would cut the thread."""
import copy
from dataclasses import replace

import pytest

from mymill_feeds.holemaking import calculate_tapping
from mymill_feeds.models import SpindleRange
from mymill_feeds.panel_cli import calculate_operation
from mymill_feeds.profiles import load_machine_profile, load_material_profile

TAP_M6 = {"type": "tap right hand", "BMC": "hss", "unit": "millimeters",
          "geometry": {"DC": 6.0, "NOF": 3, "TP": 1.0, "LCF": 12, "LB": 40}}


def tapping(material, **context):
    return {"strategy": "drill", "aggressiveness": 50, "material": material, "machine_profile": "mymill",
            "machine_limits": {}, "tool": copy.deepcopy(TAP_M6),
            "operation_context": {"cycle_type": "tapping", **context}}


def test_m6_tap_in_1018_names_the_shortfall_and_suggests_thread_milling():
    with pytest.raises(ValueError) as error:
        calculate_operation(tapping("steel_1018"))
    message = str(error.value)
    assert message.startswith("This 6 x 1 mm tap needs about ")
    assert "and the spindle has 1.83 N m" in message
    assert "thread-mill it" in message
    assert "belt range" not in message


def test_belt_range_with_enough_torque_is_suggested_when_configured():
    from mymill_feeds.panel_cli import _tap_torque_message
    # The tap runs at about 647 rpm, above the low range, which has the torque at 500 rpm.
    machine = replace(load_machine_profile("mymill"),
                      speed_ranges=(SpindleRange("high", 300, 4250, 3500), SpindleRange("low", 100, 500, 300)))
    tap = calculate_tapping(machine, load_material_profile("steel_1018"), nominal_diameter_mm=6, pitch_mm=1)
    assert not tap.valid and tap.rpm > 500
    assert "or tap at 500 rpm in the low belt range (12.82 N m)" in _tap_torque_message(machine, tap, 6, 1)


def test_m6_tap_in_6061_still_fits():
    result = calculate_operation(tapping("aluminum"))
    assert result["result"]["valid"]


def test_a_larger_tap_drill_cuts_a_shallower_thread_with_less_torque():
    machine, material = load_machine_profile("mymill"), load_material_profile("aluminum")
    standard = calculate_tapping(machine, material, nominal_diameter_mm=6, pitch_mm=1)
    explicit_standard = calculate_tapping(machine, material, nominal_diameter_mm=6, pitch_mm=1, tap_drill_mm=5.0)
    larger = calculate_tapping(machine, material, nominal_diameter_mm=6, pitch_mm=1, tap_drill_mm=5.2)
    assert explicit_standard.torque_nm == pytest.approx(standard.torque_nm)
    assert larger.torque_nm < standard.torque_nm
    # Groove area falls with D^2 - d^2 while the thinner chip costs more energy per volume.
    area_ratio = (36 - 5.2**2) / (36 - 25)
    chip_ratio = (0.8 / 2) / (1.0 / 2)
    assert larger.torque_nm / standard.torque_nm == pytest.approx(area_ratio * chip_ratio ** -0.25, rel=1e-6)


def test_palette_passes_the_operation_tap_drill():
    standard = calculate_operation(tapping("aluminum"))
    larger = calculate_operation(tapping("aluminum", tap_drill_mm=5.2))
    assert larger["result"]["torque_nm"] < standard["result"]["torque_nm"]

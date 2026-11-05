"""A drill too heavy for the spindle drills its hole in steps: a pilot hole, or a chain of drills."""
import copy
import json
from dataclasses import replace

import pytest

from mymill_feeds.agent_cli import main as agent_main
from mymill_feeds.calculator import calculate
from mymill_feeds.cli import main as cli_main
from mymill_feeds.engine import NoValidCutError, _spindle_capability, evaluate_cut, recommend_cut
from mymill_feeds.holemaking import pilot_plan
from mymill_feeds.models import CutConstraints, Range, RecommendationRequest, ToolProfile
from mymill_feeds.panel_cli import calculate_operation
from mymill_feeds.profiles import load_machine_profile, load_material_profile, load_strategy_profile


def drill(diameter, family="drill", tool_material="hss"):
    return ToolProfile(name=f"{diameter:g} mm", family=family, tool_material=tool_material, diameter_mm=diameter,
                       flutes=2, stickout_mm=10 * diameter + 20)


def drill_request(tool, pilot=None, chip=0.1, speed=20.0):
    constraints = CutConstraints(doc_mm=Range.fixed(20.0), woc_mm=Range.fixed(tool.diameter_mm),
                                 surface_speed_m_min=Range.fixed(speed), chipload_mm=Range.fixed(chip),
                                 pilot_diameter_mm=pilot)
    return RecommendationRequest(machine=load_machine_profile("mymill"), tool=tool,
                                 material=load_material_profile("a36_hot_rolled"), constraints=constraints)


def palette(material, diameter, pilot=None, tool_material="hss", tool_type="drill", feed_per_rev=0.10):
    request = {"strategy": "drill", "aggressiveness": 50, "material": material, "machine_profile": "mymill",
               "machine_limits": {}, "operation_context": {"cycle_type": "chip-breaking"},
               "drill_feed_per_rev_mm": feed_per_rev,
               "tool": {"type": tool_type, "BMC": tool_material, "unit": "millimeters",
                        "geometry": {"DC": diameter, "NOF": 2, "LCF": 8 * diameter, "LB": 10 * diameter}}}
    if pilot is not None:
        request["pilot_diameter_mm"] = pilot
    return calculate_operation(copy.deepcopy(request))


def test_a_drill_opening_a_pilot_hole_cuts_only_the_ring_outside_it():
    tool = drill(10.0)
    solid = evaluate_cut(drill_request(tool), surface_speed_m_min=20.0, chipload_mm=0.1, woc_mm=10.0, doc_mm=20.0)
    opened = evaluate_cut(drill_request(tool, pilot=6.0), surface_speed_m_min=20.0, chipload_mm=0.1, woc_mm=10.0,
                          doc_mm=20.0)
    # (10^2 - 6^2) / 10^2: a 10 mm drill after a 6 mm pilot needs 64% of the solid-hole torque.
    assert opened.torque_nm / solid.torque_nm == pytest.approx(0.64)
    assert opened.mrr_cm3_min / solid.mrr_cm3_min == pytest.approx(0.64)
    # The lips cut from 3 mm to 5 mm out instead of from the centre.
    assert opened.thrust_force_n / solid.thrust_force_n == pytest.approx(0.4)
    assert opened.rpm == solid.rpm


@pytest.mark.parametrize("tool,pilot,reason", [
    (drill(10.0), 10.0, "pilot_diameter_mm must be smaller than the drill"),
    (drill(10.0), 0.0, "pilot_diameter_mm must be finite and positive"),
    (drill(6.0, family="spot_drill"), 3.0, "pilot_diameter_mm is for twist drills"),
])
def test_a_pilot_is_smaller_than_the_twist_drill_that_opens_it(tool, pilot, reason):
    with pytest.raises(NoValidCutError, match=reason):
        recommend_cut(drill_request(tool, pilot=pilot))


def test_one_pilot_fits_when_each_drill_needs_at_most_what_the_spindle_has():
    machine = load_machine_profile("mymill")
    have = _spindle_capability(machine, 1000.0)[0]
    # The drill needs 1/0.64 of the spindle's torque: opening a pilot of 6 mm or more
    # takes 64% or less of it, and drilling a pilot of 8 mm or less does too.
    plan = pilot_plan(machine, diameter_mm=10.0, torque_nm=have / 0.64, rpm=1000.0)
    assert plan.pilot_range_mm == Range(6.0, 8.0)
    assert plan.text() == "drill a 6.0-8.0 mm pilot hole first and open it up with this drill"
    # The torque the drill needs to open a 4 mm pilot is 84% of its solid-hole torque.
    assert pilot_plan(machine, diameter_mm=10.0, torque_nm=have / 0.64 * 0.84, rpm=1000.0,
                      pilot_diameter_mm=4.0).pilot_range_mm == Range(6.0, 8.0)
    assert pilot_plan(machine, diameter_mm=10.0, torque_nm=have * 0.99, rpm=1000.0) is None


def test_a_pilot_running_faster_than_the_spindles_peak_torque_gets_less_of_it():
    # Above its peak-torque speed the spindle's torque falls with speed. The pilot
    # turns faster at the same cutting speed: a d mm pilot at 1000 x 10/d rpm has
    # d/10 of the torque, so it needs (d/10)^2 / 0.64 <= d/10, d <= 6.4 mm.
    machine = replace(load_machine_profile("mymill"), peak_torque_rpm=500.0)
    have = _spindle_capability(machine, 1000.0)[0]
    assert pilot_plan(machine, diameter_mm=10.0, torque_nm=have / 0.64, rpm=1000.0).pilot_range_mm == Range(6.0, 6.4)


def test_single_pilots_stay_between_a_drills_web_and_near_its_size():
    machine = load_machine_profile("mymill")
    have = _spindle_capability(machine, 1000.0)[0]
    plan = pilot_plan(machine, diameter_mm=10.0, torque_nm=have * 1.01, rpm=1000.0)
    assert plan.pilot_range_mm == Range(1.5, 8.5)


def test_eight_mm_hss_drill_in_a36_takes_a_pilot_and_each_step_fits():
    with pytest.raises(ValueError, match="drill a 3.9-6.8 mm pilot hole first and open it up with this drill "
                                         r"\(enter the pilot's size as this drill's Pilot hole\)"):
        palette("a36_hot_rolled", 8.0)
    opened = palette("a36_hot_rolled", 8.0, pilot=3.9)
    assert opened["result"]["valid"]
    assert any(warning.startswith("Drill opens a 3.9 mm pilot hole: torque and thrust are for the ring outside it, 76%")
               for warning in opened["warnings"])
    assert palette("a36_hot_rolled", 6.8)["result"]["valid"]
    with pytest.raises(ValueError, match="This 7 mm drill needs about 1.38 N m"):
        palette("a36_hot_rolled", 7.0)


def test_ten_mm_hss_drill_in_a36_steps_up_through_two_drills():
    with pytest.raises(ValueError, match="step the hole up through 5.8 and 8.2 mm drills to this 10 mm drill, "
                                         "or use a smaller drill"):
        palette("a36_hot_rolled", 10.0)
    assert palette("a36_hot_rolled", 5.8)["result"]["valid"]
    assert palette("a36_hot_rolled", 8.2, pilot=5.8)["result"]["valid"]
    assert palette("a36_hot_rolled", 10.0, pilot=8.2)["result"]["valid"]
    # A pilot too small to fit names the plan again and the torque to open it.
    with pytest.raises(ValueError, match="needs about 2.36 N m to open the 4 mm pilot hole.*through 5.8 and 8.2 mm"):
        palette("a36_hot_rolled", 10.0, pilot=4.0)


def test_a_drill_past_four_steps_is_told_to_mill_the_hole():
    with pytest.raises(ValueError, match="This 16 mm drill needs about .* To drill it: mill the hole, or use a smaller drill."):
        palette("steel_4140", 16.0, tool_material="carbide")


@pytest.mark.parametrize("pilot,tool_type,reason", [
    (8.0, "drill", "The pilot hole must be smaller than this 8 mm drill"),
    (3.0, "spot drill", "A pilot hole is for twist drills"),
    (-1.0, "drill", "Pilot hole must be finite and positive"),
])
def test_palette_refuses_a_pilot_a_drill_cannot_open(pilot, tool_type, reason):
    with pytest.raises(ValueError, match=reason):
        palette("a36_hot_rolled", 8.0, pilot=pilot, tool_type=tool_type)


def test_calculate_and_the_agent_cli_take_a_pilot(tmp_path, capsys):
    machine, strategy, material = load_machine_profile("mymill"), load_strategy_profile("standard"), \
        load_material_profile("a36_hot_rolled")
    solid = calculate(machine, drill(10.0), material, strategy, doc_mm=Range.fixed(20.0), woc_mm=Range.fixed(10.0),
                      restarts=8)
    assert solid.result is None
    assert solid.error.endswith("To drill it: drill a 6.0-8.0 mm pilot hole first and open it up with this drill, "
                                "or use a smaller drill.")
    opened = calculate(machine, drill(10.0), material, strategy, doc_mm=Range.fixed(20.0), woc_mm=Range.fixed(10.0),
                       restarts=8, pilot_diameter_mm=6.0)
    assert opened.result is not None and opened.request.constraints.pilot_diameter_mm == 6.0
    assert ("Drill opens a 6 mm pilot hole: torque and thrust are for the ring outside it, 64% of the solid hole's "
            "torque at the same feed.") in opened.warnings
    profile = tmp_path / "drill_10.yaml"
    profile.write_text("name: drill_10\nfamily: drill\ntool_material: hss\ndiameter_mm: 10\nflutes: 2\n"
                       "stickout_mm: 100\nflute_length_mm: 80\n")
    arguments = ["recommend", "--tool", str(profile), "--material", "a36_hot_rolled", "--doc-mm", "20",
                 "--woc-mm", "10", "--restarts", "8"]
    assert agent_main(arguments + ["--pilot-diameter-mm", "6"]) == 0
    payload = json.loads(capsys.readouterr().out)
    assert payload["constraints"]["pilot_diameter_mm"] == 6.0 and payload["result"]["valid"]
    # The older CLI's recommend holds the drill to the table's feed range, 0.127 mm/rev and up, so
    # the hole takes four drills.
    assert cli_main(arguments) == 1
    assert ("To drill it: step the hole up through 5.0, 7.1 and 8.7 mm drills to this 10 mm drill"
            in capsys.readouterr().err)
    assert cli_main(arguments + ["--pilot-diameter-mm", "8.7", "--json"]) == 0
    assert json.loads(capsys.readouterr().out)["recommendation"]["valid"]

"""Stepped drilling in the palette and command-line adapters."""
import copy
import json

import pytest

from mymill_feeds.agent_cli import main as agent_main
from mymill_feeds.cli import main as cli_main
from mymill_feeds.panel_cli import calculate_operation


def palette(material, diameter, pilot=None, tool_material="hss", tool_type="drill", feed_per_rev=0.10):
    request = {"strategy": "drill", "aggressiveness": 50, "material": material, "machine_profile": "mymill",
               "machine_limits": {}, "operation_context": {"cycle_type": "chip-breaking"},
               "drill_feed_per_rev_mm": feed_per_rev,
               "tool": {"type": tool_type, "BMC": tool_material, "unit": "millimeters",
                        "geometry": {"DC": diameter, "NOF": 2, "LCF": 8 * diameter, "LB": 10 * diameter}}}
    if pilot is not None:
        request["pilot_diameter_mm"] = pilot
    return calculate_operation(copy.deepcopy(request))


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


def test_both_command_lines_take_a_pilot(tmp_path, capsys):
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

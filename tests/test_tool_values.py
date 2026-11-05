import json

import pytest

from mymill_feeds.panel_cli import calculate_operation
from mymill_feeds.tool_values import MissingToolValues, validate_attribute, validate_values
from mymill_feeds.workspace_cli import calculate_batch


def request(**geometry):
    tool = {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
            "post-process": {"number": 22}, "geometry": {"DC": 6.35, "NOF": 3, "LCF": 18, "LB": 25, **geometry}}
    return {"strategy": "adaptive2d", "aggressiveness": 50, "max_doc_mm": 3, "max_woc_mm": 1.302,
            "material": "aluminum", "machine_profile": "mymill", "machine_limits": {}, "tool": tool}


def rows(payload):
    return {row["key"]: row for row in payload["tool_values"]}


def test_missing_stickout_and_material_are_named_instead_of_a_bare_error():
    r = request()
    del r["tool"]["geometry"]["LB"]
    r["tool"]["BMC"] = ""
    with pytest.raises(MissingToolValues) as error:
        calculate_operation(r)
    assert str(error.value) == "T22 has no stickout and tool material. Enter it on the card to calculate."
    found = rows(error.value.payload)
    assert found["stickout_mm"]["status"] == "missing" and found["stickout_mm"]["value"] == pytest.approx(27)
    assert found["tool_material"]["status"] == "missing"
    assert found["flutes"]["status"] == "tool" and found["flute_length_mm"]["status"] == "tool"


def test_batch_worker_keeps_the_structured_report():
    r = request()
    del r["tool"]["geometry"]["LCF"]
    [row] = calculate_batch([{"id": "1", "fingerprint": "f", "request": r}])
    assert not row["payload"]["ok"]
    assert row["payload"]["error"].startswith("T22 has no flute length")
    assert rows(row["payload"])["flute_length_mm"]["status"] == "missing"
    json.dumps(row, allow_nan=False)


def test_assumed_values_are_reported_on_a_successful_result():
    result = calculate_operation(request())
    found = rows(result)
    assert found["stickout_mm"] == {"key": "stickout_mm", "label": "Stickout", "kind": "length", "status": "assumed",
                                    "value": 25, "note": "Body length used as stickout"}
    assert found["helix_angle_deg"]["status"] == "assumed" and found["helix_angle_deg"]["value"] == 30


def test_entered_values_take_precedence_over_tool_fields():
    r = request()
    r["tool_values"] = {"stickout_mm": 20, "helix_angle_deg": 38}
    found = rows(calculate_operation(r))
    assert found["stickout_mm"]["status"] == "entered" and found["stickout_mm"]["value"] == 20
    assert found["helix_angle_deg"]["status"] == "entered" and found["helix_angle_deg"]["value"] == 38


def test_entered_values_fill_a_tool_that_would_otherwise_block():
    r = request()
    del r["tool"]["geometry"]["LB"]
    r["tool"]["BMC"] = ""
    r["tool_values"] = {"stickout_mm": 21, "tool_material": "carbide"}
    result = calculate_operation(r)
    assert result["ok"] and rows(result)["tool_material"]["status"] == "entered"


def test_shorter_entered_stickout_changes_the_cut():
    long_tool, short_tool = request(), request()
    long_tool["tool_values"] = {"stickout_mm": 40}
    short_tool["tool_values"] = {"stickout_mm": 16}
    a, b = calculate_operation(long_tool)["result"], calculate_operation(short_tool)["result"]
    assert b["deflection_mm"] < a["deflection_mm"] or b["feed_mm_min"] > a["feed_mm_min"]


@pytest.mark.parametrize("values", [{"stickout_mm": 0}, {"stickout_mm": float("nan")}, {"flutes": 2.5},
                                    {"tool_material": "unobtainium"}, {"helix": 30}, {"stickout_mm": True}])
def test_rejects_bad_values(values):
    with pytest.raises(ValueError):
        validate_values(values)


def test_attribute_round_trip():
    clean = validate_attribute({"version": 1, "values": {"flutes": 4.0, "stickout_mm": 22.5}})
    assert clean == {"version": 1, "values": {"flutes": 4, "stickout_mm": 22.5}}
    with pytest.raises(ValueError):
        validate_attribute({"version": 2, "values": {}})

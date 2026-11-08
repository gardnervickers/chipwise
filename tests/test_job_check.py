from pathlib import Path

from mymill_feeds.job_check import check_job, parse_tool_table

TABLE = parse_tool_table((Path(__file__).parent / "fixtures/mill-config/tool.tbl").read_text())


def op(id, number, diameter=6.35, **extra):
    row = {"id": id, "name": f"Op {id}", "setup": "Setup 1", "strategy": "adaptive2d", "cycle_type": None,
           "tool_guid": f"g{number}", "tool_type": "flat end mill", "tool_number": number, "tool_diameter_mm": diameter,
           "tool_description": "", "vendor": "", "product_id": "", "manual_tool_change": False, "stickout_mm": 20,
           "has_toolpath": True, "toolpath_valid": True}
    row.update(extra)
    return row


def codes(result, level=None):
    return [i["code"] for i in result["issues"] if level is None or i["level"] == level]


def test_parses_linuxcnc_tool_table_including_negative_offsets():
    assert TABLE[22] == {"pocket": 22, "diameter_mm": 6.35, "z_offset_mm": 66.038826, "label": "Speed Tiger - 1/4 3flt Carbide Speed Tiger"}
    assert parse_tool_table("T5 P5 Z-12.5 D+3.0 ; drill")[5]["z_offset_mm"] == -12.5


def test_clean_job_passes_and_lists_tools():
    result = check_job([op("1", 22), op("2", 22)], TABLE, [])
    assert result["ok"] and result["issues"] == []
    assert result["tools"] == [{"number": 22, "description": "Speed Tiger - 1/4 3flt Carbide Speed Tiger", "diameter_mm": 6.35,
                                "stickout_mm": 20, "z_offset_mm": 66.038826, "in_tool_table": True, "operations": ["Op 1", "Op 2"]}]


def test_known_tool_table_measurement_mismatches_block():
    result = check_job([op("1", 500), op("2", 22, diameter=8), op("3", 2, diameter=1.5)], TABLE, [])
    assert not result["ok"]
    assert set(codes(result, "block")) == {"diameter_mismatch", "zero_z_offset"}


def test_tool_absent_from_machine_table_is_not_a_posting_blocker():
    result = check_job([op("1", 500, tool_description="New cutter")], TABLE, [])
    assert result["ok"] and result["issues"] == []
    assert result["tools"][0]["description"] == "New cutter"
    assert result["tools"][0]["in_tool_table"] is False
    assert result["tools"][0]["z_offset_mm"] is None


def test_number_reused_for_two_tools_and_one_tool_under_two_numbers():
    result = check_job([op("1", 22), op("2", 22, diameter=3.175, tool_type="ball end mill"),
                        op("3", 23, vendor="Kodiak", product_id="K1"), op("4", 24, diameter=3.175, vendor="Kodiak", product_id="K1")], TABLE, [])
    assert "number_reused" in codes(result, "block") and "tool_two_numbers" in codes(result, "warn")


def test_post_hazards():
    probe = op("1", 4, strategy="probe", tool_type="probe")
    manual = op("2", 22, manual_tool_change=True)
    tap = op("3", 5, diameter=3.0, strategy="drill", cycle_type="tapping")
    assert {"probe_number", "manual_tool_change"} <= set(codes(check_job([probe, manual, tap], TABLE, []), "block"))
    assert "rigid_tapping" in codes(check_job([tap], TABLE, None), "warn")
    assert "rigid_tapping" in codes(check_job([tap], TABLE, ["Program 1"]), "block")
    assert "probe_number" not in codes(check_job([op("1", 99, strategy="probe", tool_type="probe")], {99: {"pocket": 99, "diameter_mm": 0, "z_offset_mm": 0, "label": "probe"}}, []))


def test_toolpaths_and_missing_table():
    result = check_job([op("1", 22, has_toolpath=False), op("2", 22, toolpath_valid=False), op("3", 22, suppressed=True, has_toolpath=False)], None, [])
    assert set(codes(result, "block")) == {"no_toolpath", "stale_toolpath"} and "no_tool_table" in codes(result, "warn")
    assert result["issues"][0]["operations"] in (["1"], ["2"])

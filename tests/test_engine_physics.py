"""Palette, profile parsing and Fusion tool import against the native calculator."""
import pytest

from mymill_feeds.profiles import _build_machine_profile, load_machine_profile


def test_machine_profile_infers_envelope_from_spindle_ranges():
    machine = _build_machine_profile({
        "name": "ranges", "max_feed_mm_min": 3000, "spindle_power_kw": 1.0,
        "speed_ranges": [{"name": "low", "min_rpm": 100, "max_rpm": 1000, "peak_torque_rpm": 300},
                         {"name": "high", "min_rpm": 1500, "max_rpm": 4000, "peak_torque_rpm": 1500}],
    })
    assert (machine.min_rpm, machine.max_rpm) == (100, 4000)


def test_palette_machine_save_accepts_json_round_trip(tmp_path, monkeypatch):
    import json
    from dataclasses import asdict
    from mymill_feeds import workspace_cli
    machine = load_machine_profile("pm728vt")
    expected = json.loads(json.dumps(asdict(machine)))
    saved = {}
    monkeypatch.setattr(workspace_cli.YamlRepository, "save_machine", lambda self, rid, m: saved.update(m=m))
    monkeypatch.setattr(workspace_cli, "catalog", lambda: {})
    values = {key: getattr(machine, key) for key in workspace_cli.MACHINE_FIELDS}
    workspace_cli.save_machine("pm728vt", values, expected)
    assert saved["m"].name == "pm728vt"


def test_palette_falls_back_to_lighter_cut_instead_of_deflection_failure():
    # Finishing keeps the deflection limit; a flexible tool falls back to a lighter stepdown.
    from mymill_feeds.panel_cli import calculate_operation
    request = {"strategy": "contour2d", "aggressiveness": 50, "material": "a36_hot_rolled", "machine_profile": "mymill",
               "machine_limits": {}, "operation_context": {"ramp": None, "roughing_passes": False}, "max_woc_mm": 1.0,
               "tool": {"type": "flat end mill", "BMC": "hss", "unit": "millimeters",
                        "geometry": {"DC": 4.7625, "NOF": 2, "LCF": 12, "LB": 30}}}
    out = calculate_operation(request)
    result = out["result"]
    assert result["valid"] and result["doc_mm"] < .25 * 4.7625
    assert result["deflection_mm"] <= result["recommendation_diagnostics"]["limits"]["deflection"]["upper"] + 1e-12
    assert any("fallback" in w for w in out["warnings"])


def test_fusion_import_reads_shank_and_shoulder():
    from mymill_feeds.recipe_cli import _tool_from_record
    tool, _ = _tool_from_record({"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                                 "geometry": {"DC": .8, "NOF": 2, "LCF": 3, "LB": 10, "SFDM": 3.175,
                                              "shoulder-length": 4}}, index=0, default_tool_material="carbide")
    assert (tool.shank_diameter_mm, tool.shoulder_length_mm) == (3.175, 4)


def test_deep_adaptive_keeps_full_stepdown_with_narrow_engagement():
    from mymill_feeds.panel_cli import calculate_operation
    request = {"strategy": "adaptive2d", "aggressiveness": 50, "material": "aluminum", "machine_profile": "pm728vt",
               "machine_limits": {}, "operation_context": {"ramp": None,"maximum_load_mm":1.29}, "max_doc_mm": 20.8, "max_woc_mm": 6.35,
               "tool": {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                        "geometry": {"DC": 6.35, "NOF": 3, "LCF": 26, "LB": 28, "SFDM": 6.35, "shoulder-length": 26}}}
    result = calculate_operation(request)["result"]
    # Deep-axial, light-radial: well past half the diameter, inside the 5-25% engagement band.
    assert result["doc_mm"] > 1.5 * 6.35
    assert .05 * 6.35 - 1e-9 <= result["woc_mm"] <= .25 * 6.35 + 1e-9


def test_palette_prefers_depth_and_preserves_peak_radial_engagement_for_roughing():
    from mymill_feeds.panel_cli import calculate_operation
    request = {"strategy": "adaptive2d", "aggressiveness": 50, "material": "aluminum", "machine_profile": "pm728vt",
               "machine_limits": {}, "operation_context": {"ramp": None,"maximum_load_mm":1.29}, "max_doc_mm": 20.8, "max_woc_mm": 6.35,
               "operation_engagement": {"doc_mm": 11.44, "woc_mm": 1.29},
               "tool": {"type": "flat end mill", "BMC": "carbide", "unit": "millimeters",
                        "geometry": {"DC": 6.35, "NOF": 3, "LCF": 26, "LB": 28, "SFDM": 6.35, "shoulder-length": 26}}}
    out = calculate_operation(request)
    assert 11.44<=out["result"]["doc_mm"]<=20.8
    assert out["depth_preference"]["target_mm"]==20.8
    assert out["result"]["woc_mm"]==1.29
    # Roughing holds deflection only to 4x the tool's limit.
    deflection = out["result"]["recommendation_diagnostics"]["limits"]["deflection"]
    assert deflection["upper"] == pytest.approx(4 * 0.0254) and deflection["value"] <= deflection["upper"]
    with pytest.raises(ValueError,match="peak engagement.*Max WOC"):
        calculate_operation({**request, "max_woc_mm": 1.0})


@pytest.mark.parametrize("context,expected", [
    ({}, (18.35, 1.59)),
    ({"cut_depth_mm": 18.12, "maximum_load_mm": 1.75}, (18.12, 1.75)),
    ({"cut_depth_mm": 30.0, "even_stepdowns": True}, (15.0, 1.59)),
    ({"cut_depth_mm": 30.0, "even_stepdowns": False}, (18.35, 1.59)),
    ({"maximum_load_mm": 1.0}, (18.35, 1.59)),
])
def test_operation_stepdown_and_woc_use_actual_toolpath_geometry(context, expected):
    from mymill_feeds.panel_cli import operation_stepdown_and_woc
    doc, woc, _ = operation_stepdown_and_woc({"doc_mm": 18.35, "woc_mm": 1.59}, context)
    assert (doc, woc) == pytest.approx(expected)

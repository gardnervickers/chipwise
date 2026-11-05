"""One table of Fusion tool types decides each tool's family, for the engine and the add-in alike."""
import json
from pathlib import Path

import pytest

from fusion_addins.MymillCuttingData import capabilities
from fusion_addins.MymillRecipeGenerator.recipe_runner import summarize_payload
from mymill_feeds.fusion_tool_types import (
    DEFAULT_HELIX_ANGLE_DEG, FAMILIES, FUSION_TOOL_TYPES, PALETTE_FAMILIES, UnmodeledToolType, palette_family,
    tool_family,
)
from mymill_feeds.panel_cli import calculate_operation
from mymill_feeds.recipe_cli import _tool_from_record, main as recipe_main

# The tool types in Fusion's "Supported tools reference", as its pages name them.
FUSION_REFERENCE = [
    "Ball end mill", "Bull nose end mill", "Flat end mill", "Face mill", "Tapered mill", "Radius mill",
    "Engrave/chamfer mill", "Dovetail mill", "Lollipop mill", "Slot mill", "Thread mill",
    "Circle segment barrel", "Circle segment lens", "Circle segment oval", "Circle segment taper",
    "Boring bar", "Counter bore", "Drill", "Center drill", "Spot drill", "Reamer", "Counter sink",
    "Tap left hand", "Tap right hand",
    "Turning general", "Turning boring", "Turning grooving", "Turning threading",
    "Waterjet", "Laser cutter", "Plasma cutter", "Probe", "Holder",
    "Electric arc wire", "Laser powder", "Laser wire",
]
MODELED = {
    "flat end mill": "flat_endmill", "bull nose end mill": "bullnose_endmill", "ball end mill": "ball_endmill",
    "face mill": "face_mill", "chamfer mill": "chamfer_mill", "engrave/chamfer mill": "chamfer_mill",
    "drill": "drill", "spot drill": "spot_drill",
}


def record(kind, **changes):
    tool = {"type": kind, "BMC": "carbide", "unit": "millimeters",
            "geometry": {"DC": 6.0, "NOF": 3, "LCF": 18.0, "LB": 25.0}}
    tool.update(changes)
    return tool


def test_every_fusion_tool_type_maps_to_a_family_or_to_unmodeled():
    for name in FUSION_REFERENCE:
        assert name.lower() in FUSION_TOOL_TYPES, name
    assert {kind: family for kind, family in FUSION_TOOL_TYPES.items() if family} == MODELED
    assert set(DEFAULT_HELIX_ANGLE_DEG) == FAMILIES
    for kind, family in FUSION_TOOL_TYPES.items():
        if family is None:
            with pytest.raises(UnmodeledToolType, match=f"no load model for Fusion tool type '{kind}'"):
                tool_family(kind)
        else:
            assert tool_family(kind) == family


@pytest.mark.parametrize("kind", ["form mill", "end mill", "90 degree chamfer mill", ""])
def test_a_type_outside_the_table_is_refused_not_guessed(kind):
    with pytest.raises(ValueError) as error:
        _tool_from_record(record(kind), index=0, default_tool_material="carbide")
    assert not isinstance(error.value, UnmodeledToolType)


def test_corner_radius_and_flute_count_refine_a_flat_end_mill_only():
    assert tool_family("flat end mill", corner_radius_mm=0.5) == "bullnose_endmill"
    assert tool_family("flat end mill", flutes=1) == "single_flute_endmill"
    assert tool_family("Flat  End Mill", flutes=3, corner_radius_mm=0) == "flat_endmill"
    assert tool_family("ball end mill", flutes=1, corner_radius_mm=3) == "ball_endmill"
    assert tool_family("bullnose_endmill") == "bullnose_endmill"


@pytest.mark.parametrize("description", [
    "Ball-bearing slot cutter", "Drill-point flat end mill", "Spot face mill", "Chamfer edge breaker", "Bull nose",
])
def test_a_tools_description_no_longer_changes_its_family(description):
    tool, _ = _tool_from_record(record("flat end mill", description=description), index=0,
                                default_tool_material="carbide")
    assert tool.family == "flat_endmill" and not tool.ballnose


@pytest.mark.parametrize("kind", ["thread mill", "counter sink", "dovetail mill", "lollipop mill", "reamer",
                                  "center drill", "tap right hand", "tapered mill"])
def test_unmodeled_tools_get_no_end_mill_math(kind):
    with pytest.raises(UnmodeledToolType):
        _tool_from_record(record(kind, description="flat end mill"), index=0, default_tool_material="carbide")


@pytest.mark.parametrize("kind,family,helix", [
    ("flat end mill", "flat_endmill", 30.0), ("ball end mill", "ball_endmill", 30.0),
    ("chamfer mill", "chamfer_mill", 0.0), ("face mill", "face_mill", 14.0),
    ("drill", "drill", 30.0), ("spot drill", "spot_drill", 0.0),
])
def test_a_missing_helix_angle_takes_the_familys_default(kind, family, helix):
    tool, warnings = _tool_from_record(record(kind), index=0, default_tool_material="carbide")
    assert (tool.family, tool.helix_angle_deg) == (family, helix)
    assert f"missing helix angle; using {helix:g} degrees" in warnings
    assert tool.geometry_sources["helix_angle_deg"].basis == "default"


def test_recipe_generator_skips_unmodeled_tools_with_a_note(tmp_path: Path):
    library = tmp_path / "tools.json"
    output = tmp_path / "recipes.json"
    library.write_text(json.dumps({"data": [
        record("flat end mill", description="1/4 flat"),
        record("reamer", description="6 mm reamer"),
        record("thread mill", description="M6 thread mill"),
        record("counter sink", description="90 degree countersink"),
        {"type": "probe", "description": "Touch probe", "geometry": {"NOF": 0}},
    ]}), encoding="utf-8")
    assert recipe_main(["--input", str(library), "--output", str(output), "--material", "aluminum",
                        "--strategy", "adaptive_roughing", "--restarts", "4"]) == 0
    payload = json.loads(output.read_text(encoding="utf-8"))
    assert [tool["tool"]["family"] for tool in payload["tools"]] == ["flat_endmill"]
    assert [(item["label"], item["reason"]) for item in payload["skipped_tools"]] == [
        ("6 mm reamer", "no load model for Fusion tool type 'reamer'"),
        ("M6 thread mill", "no load model for Fusion tool type 'thread mill'"),
        ("90 degree countersink", "no load model for Fusion tool type 'counter sink'"),
        ("Touch probe", "no load model for Fusion tool type 'probe'"),
    ]
    summary = summarize_payload(payload)
    assert "Skipped tools: 4" in summary and "  6 mm reamer: no load model for Fusion tool type 'reamer'" in summary


def test_recipe_summary_shortens_a_long_skip_list():
    skipped = [{"source_index": i, "label": f"Tap {i}", "reason": "no load model"} for i in range(8)]
    summary = summarize_payload({"ok": True, "tools": [], "skipped_tools": skipped})
    assert "  Tap 4: no load model" in summary and "Tap 5" not in summary and "  and 3 more" in summary


@pytest.mark.parametrize("tool,family", [
    ({"type": "flat end mill", "geometry": {"NOF": 3}}, "flat_endmill"),
    ({"type": "flat end mill", "geometry": {"NOF": 1}}, "single_flute_endmill"),
    ({"type": "flat end mill", "geometry": {"NOF": 3, "RE": 0.5}}, "bullnose_endmill"),
    ({"type": "bull nose end mill", "geometry": {"NOF": 3, "RE": 0.5}}, "bullnose_endmill"),
    ({"type": "face mill", "geometry": {"NOF": 5}}, "face_mill"),
    ({"type": "drill", "geometry": {"NOF": 2}}, "drill"),
    ({"type": "spot drill", "geometry": {"NOF": 2}}, "spot_drill"),
    # The engine has load models for these, but the palette not yet.
    ({"type": "ball end mill", "geometry": {"NOF": 2}}, None),
    ({"type": "chamfer mill", "geometry": {"NOF": 2}}, None),
    ({"type": "center drill", "geometry": {"NOF": 2}}, None),
    ({"type": "thread mill", "geometry": {"NOF": 3}}, None),
    ({"type": "tapered mill", "geometry": {"NOF": 3}}, None),
    ({"type": "form mill", "geometry": {"NOF": 3}}, None),
    ({"geometry": {"NOF": 3}}, None),
])
def test_palette_family_comes_from_the_same_table(tool, family):
    assert palette_family(tool) == family
    assert capabilities.palette_family(tool) == family
    assert capabilities.tool_mode_family(tool) == (family or "unsupported")
    assert family is None or family in PALETTE_FAMILIES


def test_add_in_loads_the_engines_table():
    assert capabilities.tool_types.FUSION_TOOL_TYPES == FUSION_TOOL_TYPES


def survey_row(name):
    rows = json.loads((Path(__file__).parent / "fixtures/fusion_capability_survey.json").read_text())
    return json.loads(json.dumps(next(row for row in rows if row["name"] == name)))


def test_a_tapered_mill_is_not_a_tap():
    row = survey_row("contour2d")
    tapered = {"type": "tapered mill", "unit": "millimeters", "geometry": {"DC": 6, "NOF": 3}}
    caps = capabilities.discover("contour2d", row["category"], row["parameters"], tapered)
    assert not caps["synchronized"] and caps["model_profile"] is None
    flat = capabilities.discover("contour2d", row["category"], row["parameters"], {**tapered, "type": "flat end mill"})
    assert not flat["synchronized"]
    request = {"strategy": "drill", "aggressiveness": 50, "material": "aluminum", "machine_profile": "mymill",
               "machine_limits": {}, "operation_context": {"cycle_type": "tapping"}, "capabilities": {"mode": "model"},
               "tool": {**tapered, "geometry": {"DC": 6, "NOF": 3, "TP": 1.0}}}
    with pytest.raises(ValueError, match="requires a tap tool"):
        calculate_operation(request)


def test_adaptive_roughing_profile_needs_an_end_mill_family():
    row = survey_row("adaptive")
    flat = {"type": "flat end mill", "unit": "millimeters", "geometry": {"DC": 6, "NOF": 3}}
    assert capabilities.discover("adaptive", row["category"], row["parameters"], flat)["model_profile"] \
        == "adaptive_roughing"
    for kind in ("ball end mill", "dovetail mill", "slot mill"):
        caps = capabilities.discover("adaptive", row["category"], row["parameters"], {**flat, "type": kind})
        assert caps["model_profile"] is None, kind

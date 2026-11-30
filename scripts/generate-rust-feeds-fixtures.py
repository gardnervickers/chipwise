#!/usr/bin/env python3
"""Freeze the Python feeds oracle; never consult a live machine or catalog.

Run with ``nix develop -c python scripts/generate-rust-feeds-fixtures.py``.
Use --check to verify checked-in fixtures without writing them.  Rust tests read
the JSON directly and therefore do not need Python at runtime.
"""
from __future__ import annotations

import argparse
from dataclasses import asdict, is_dataclass, replace
import hashlib
import json
import math
import os
from pathlib import Path
import sys
import yaml

ROOT = Path(__file__).resolve().parents[1]
CONFIG_ROOT = ROOT / "tests/fixtures/mill-config"
INPUT_ROOTS = (ROOT / "mymill_feeds", CONFIG_ROOT)
sys.path.insert(0, str(ROOT))
# Deliberately override any inherited external workspace before importing code.
os.environ["FUSION_CAM_CONFIG_ROOT"] = str(CONFIG_ROOT)

_input_reads: set[Path] = set()


def record_input_read(event, args):
    if event != "open":
        return
    filename, _, flags = args
    if not isinstance(filename, (str, bytes)) or flags & os.O_ACCMODE == os.O_WRONLY:
        return
    path = Path(os.path.abspath(os.fsdecode(filename)))
    if path.suffix == ".pyc" or path.name == ".mymill-feeds-session.yaml":
        return
    if any(path.is_relative_to(root) for root in INPUT_ROOTS) and path.is_file():
        _input_reads.add(path)


if __name__ == "__main__":
    # Start in a fresh process before any imports or loaders can populate caches.
    sys.addaudithook(record_input_read)

from mymill_feeds.engine import evaluate_cut, recommend_cut
from mymill_feeds.calculator import calculate, resolve_defaults
from mymill_feeds.cutting_speed import resolve_automatic_surface_speed
from mymill_feeds.drill_feeds import generic_drill_feed
from mymill_feeds.facing_limits import resolve_facing_limits
from mymill_feeds.operation_modes import resolve_operation_mode, operation_mode_capabilities
from mymill_feeds.holemaking import (
    calculate_tapping, calculate_reaming, calculate_thread_milling, deep_hole_derating,
)
from mymill_feeds.models import (
    CutConstraints, Range, RecommendationRequest, SpindleRange, ToolProfile,
    ToolMaterialAdjustment, ToolMaterialOverride,
)
from mymill_feeds.path_feed import planar_circular_feed, helical_circular_feed
from mymill_feeds.ramp_feed import select_ramp_feed, estimate_shallow_ramp_feed, adaptive_ramp_feed
from mymill_feeds.profiles import (
    load_machine_profile, load_material_profile, load_strategy_profile, load_tool_family_profile,
)

DEST = ROOT / "tests/fixtures/rust-feeds"
BASE_TOOL = ToolProfile(name="frozen carbide endmill", tool_material="carbide", diameter_mm=6.35,
                        flutes=3, stickout_mm=25, flute_length_mm=19)
POINT = dict(surface_speed_m_min=60.0, chipload_mm=.03, woc_mm=1.0, doc_mm=3.0)


def plain(value):
    if is_dataclass(value):
        value = asdict(value)
    if isinstance(value, dict):
        return {str(key): plain(item) for key, item in value.items()}
    if isinstance(value, (tuple, list)):
        return [plain(item) for item in value]
    return value


def snapshot(request):
    result = asdict(request)
    result["family"] = asdict(load_tool_family_profile(request.tool.family))
    result["provenance"] = {}
    return result


def request(tool=BASE_TOOL, machine=None, material="aluminum", **limits):
    constraints = {key: Range.fixed(value) for key, value in POINT.items()}
    constraints.update(limits)
    return RecommendationRequest(machine=machine or load_machine_profile("pm728vt"), tool=tool,
                                 material=load_material_profile(material), constraints=CutConstraints(**constraints),
                                 restarts=4, initialization_tries=16)


def record(case_id, kind, inputs, function, *args, **kwargs):
    try:
        expected = {"ok": True, "result": plain(function(*args, **kwargs))}
    except (ValueError, RuntimeError) as exc:
        error = {"type": type(exc).__name__, "message": str(exc)}
        if hasattr(exc, "best_attempt"):
            error["best_attempt"] = plain(exc.best_attempt)
        expected = {"ok": False, "error": error}
    return {"id": case_id, "kind": kind, "input": plain(inputs), "expected": expected}


def evaluation_cases():
    cases = []
    def add(name, req=None, **point):
        req = req or request()
        values = POINT | point
        cases.append(record(name, "evaluate_cut", {"request": snapshot(req), "point": values},
                            evaluate_cut, req, **values))
    add("flat-baseline")
    for family, changes, depth in (
        ("single_flute_endmill", {"flutes": 1}, 3.),
        ("ball_endmill", {"ballnose": True}, .5),
        ("bullnose_endmill", {"corner_radius_mm": 1.}, .5),
        ("chamfer_mill", {"included_angle_deg": 90., "tip_diameter_mm": .5}, 1.),
        ("face_mill", {"diameter_mm": 40., "flutes": 4}, .5),
        ("drill", {"flutes": 2, "flute_length_mm": 50., "stickout_mm": 60.}, 10.),
        ("spot_drill", {"flutes": 2, "included_angle_deg": 90.}, 1.),
    ):
        tool = replace(BASE_TOOL, family=family, **changes)
        add("geometry-" + family, request(tool), doc_mm=depth,
            woc_mm=tool.diameter_mm if "drill" in family else 1.)
    for width in (.3, 3.175, 6.35):
        for enabled in (False, True):
            add(f"radial-{width:g}-{str(enabled).lower()}", request(radial_chip_thinning=enabled), woc_mm=width)
    add("ball-above-equator", request(replace(BASE_TOOL, family="ball_endmill", ballnose=True)), doc_mm=4.)
    add("bullnose-full-radius", request(replace(BASE_TOOL, family="bullnose_endmill", corner_radius_mm=1.)), doc_mm=2.)
    add("stepped-stiffness", request(replace(BASE_TOOL, shank_diameter_mm=10., shoulder_length_mm=21.)))
    add("hss-modulus", request(replace(BASE_TOOL, tool_material="hss"), material="steel_1018"))
    add("holder-and-energy-calibration", request(machine=replace(load_machine_profile("pm728vt"),
        holder_compliance_um_per_n=.05, energy_factors=(("aluminum", 1.5),), max_accel_mm_s2=100.)))
    boundary = evaluate_cut(request(), **POINT).deflection_mm
    for policy in ("limit", "report"):
        for label, limit in (("below", math.nextafter(boundary, 0.)), ("equal", boundary),
                             ("above", math.nextafter(boundary, math.inf))):
            add(f"deflection-boundary-{policy}-{label}", request(max_deflection_mm=limit, deflection_policy=policy))
    for name, changes in (
        ("torque", {"torque_scale": .001}), ("power", {"power_scale": .001}),
        ("feed", {"max_feed_mm_min": 1.}), ("rpm-low", {"min_rpm": 3500.}),
        ("rpm-high", {"max_rpm": 1000.}),
    ):
        add("constraint-" + name, request(machine=replace(load_machine_profile("pm728vt"), **changes)))
    for name, changes in (
        ("deflection", {"max_deflection_mm": .000001}),
        ("force", {"max_cutting_force_n": .01}),
        ("stress", {"deflection_policy": "report", "max_bending_stress_mpa": .01}),
        ("cusp", {"max_cusp_height_mm": 1e-7}),
        ("tool-life", {"min_relative_tool_life": .5, "surface_speed_m_min": Range(40, 80)}),
    ):
        add("constraint-" + name, request(**changes))
    drill = replace(BASE_TOOL, family="drill", flutes=2, stickout_mm=60., flute_length_mm=50.)
    add("drill-thrust-limit", request(drill, machine=replace(load_machine_profile("pm728vt"), max_thrust_n=1.)),
        woc_mm=6.35, doc_mm=10.)
    add("drill-pilot-ring", request(drill, pilot_diameter_mm=4.), woc_mm=6.35, doc_mm=10.)
    ranged = replace(load_machine_profile("pm728vt"), min_rpm=100., max_rpm=4000., speed_ranges=(
        SpindleRange("low", 100., 1000., 300.), SpindleRange("high", 1500., 4000., 1500.)))
    for rpm in (300., 1000., 1200., 1500.):
        add(f"spindle-range-{rpm:g}", request(machine=ranged), surface_speed_m_min=math.pi * 6.35 * rpm / 1000.)
    overlap = replace(ranged, speed_ranges=(SpindleRange("first", 100., 4000., 1500., 1.),
                                          SpindleRange("second", 100., 4000., 1500., 1.)))
    add("spindle-overlap-equal-torque-order", request(machine=overlap))
    overlap = replace(overlap, speed_ranges=overlap.speed_ranges + (SpindleRange("stronger", 100., 4000., 1500., 2.),))
    add("spindle-overlap-stronger-torque", request(machine=overlap))
    for angle in (36.5, 37.5):
        width = BASE_TOOL.diameter_mm / 2 * (1 - math.cos(math.radians(angle)))
        add(f"engagement-rounding-{angle:g}", woc_mm=width)
    for key in POINT:
        add("invalid-zero-" + key, **{key: 0.})
    for name, req in (
        ("helix", request(replace(BASE_TOOL, helix_angle_deg=90.))),
        ("unit-power", replace(request(), material=replace(load_material_profile("aluminum"), unit_power_kw_per_cm3_min=0.))),
        ("workholding", replace(request(), workholding_mode="unknown")),
        ("pilot-on-endmill", request(pilot_diameter_mm=1.)),
        ("pilot-too-large", request(drill, pilot_diameter_mm=6.35)),
        ("deflection-policy", request(deflection_policy="unknown")),
    ):
        add("invalid-" + name, req)
    for path in sorted((ROOT / "mymill_feeds/profiles/materials").glob("*.yaml")):
        add("material-"+path.stem,request(material=path.stem))
    return cases


def path_cases():
    cases = []
    def add(name, kind, function, values):
        cases.append(record(name, kind, values, function, **values))
    for side in ("internal", "external"):
        for reference in ("contour", "tool_center"):
            values = dict(feed_mm_min=500., input_reference=reference, contour_diameter_mm=10.,
                          cutter_diameter_mm=6., side=side, max_feed_mm_min=600.)
            add(f"planar-{side}-{reference}", "planar_circular_feed", planar_circular_feed, values)
        for reference in ("contour_xy", "contour_3d", "tool_center_xy", "tool_center_3d"):
            for pitch in (-3., 0., 3.):
                values = dict(feed_mm_min=500., input_reference=reference, contour_diameter_mm=10.,
                              cutter_diameter_mm=6., side=side, max_feed_mm_min=600.,
                              axial_pitch_mm_per_orbit=pitch, max_axial_feed_mm_min=10.)
                add(f"helix-{side}-{reference}-{pitch:g}", "helical_circular_feed", helical_circular_feed, values)
    base = dict(feed_mm_min=500., input_reference="contour", contour_diameter_mm=10.,
                cutter_diameter_mm=6., side="internal", max_feed_mm_min=600.)
    for name, changes in (("diameter-equal", {"contour_diameter_mm": 6.}),
                          ("zero-feed", {"feed_mm_min": 0.}), ("unknown-side", {"side": "both"}),
                          ("ambiguous-reference", {"input_reference": "xy"})):
        add("planar-invalid-" + name, "planar_circular_feed", planar_circular_feed, base | changes)
    values = base | dict(input_reference="contour_xy", axial_pitch_mm_per_orbit=3.)
    add("helix-unknown-axial-cap", "helical_circular_feed", helical_circular_feed, values)
    add("helix-invalid-axial-cap", "helical_circular_feed", helical_circular_feed,
        values | {"max_axial_feed_mm_min": 0.})
    return cases


def ramp_cases():
    cases = []
    base = dict(cutting_feed_ceiling_mm_min=500., axial_feed_ceiling_mm_min=20.,
                ramp_angle_deg=3., machine_feed_ceiling_mm_min=1000.)
    for name, changes in (("axial", {}), ("cutting", {"axial_feed_ceiling_mm_min": 100.}),
        ("machine", {"machine_feed_ceiling_mm_min": 100.}), ("tool", {"tool_feed_ceiling_mm_min": 50.}),
        ("tie", {"tool_feed_ceiling_mm_min": 500., "machine_feed_ceiling_mm_min": 500., "axial_feed_ceiling_mm_min": 100.}),
        ("zero-angle", {"ramp_angle_deg": 0.}), ("tool-angle-checked", {"tool_max_ramp_angle_deg": 3.}),
        ("invalid-tool-angle", {"tool_max_ramp_angle_deg": 2.}), ("invalid-plunge", {"ramp_angle_deg": 90.}),
        ("invalid-feed", {"cutting_feed_ceiling_mm_min": 0.})):
        values = base | changes
        cases.append(record("ramp-" + name, "select_ramp_feed", values, select_ramp_feed, **values))
    shallow = dict(slotting_feed_mm_min=800., ramp_capable=True, ramp_angle_deg=3.,
                   axial_feed_ceiling_mm_min=20., machine_feed_ceiling_mm_min=1000.)
    for name, changes in (("estimated", {}), ("unknown-capability", {"ramp_capable": None}),
                          ("false-capability", {"ramp_capable": False}), ("too-steep", {"ramp_angle_deg": 3.1})):
        values = shallow | changes
        cases.append(record("shallow-" + name, "estimate_shallow_ramp_feed", values, estimate_shallow_ramp_feed, **values))
    context = dict(enabled=True, type="helix", feed_reference="tool_center_3d", angle_deg=2.,
                   min_center_diameter_mm=2., max_center_diameter_mm=6., taper_angle_deg=0.,
                   max_stepdown_mm=1., source_feed_mm_min=123.)
    base = dict(context=context, operation="adaptive", cutter_family="flat_endmill", cutter_diameter_mm=6.,
                slotting_feed_mm_min=800., axial_feed_ceiling_mm_min=20., machine_feed_ceiling_mm_min=1000.)
    for name, changes in (("estimated", {}), ("unsupported-tool", {"cutter_family": "ball_endmill"}),
        ("invalid-reference", {"context": context | {"feed_reference": "contour_xy"}}),
        ("missing-source", {"context": context | {"source_feed_mm_min": None, "enabled": False}}),
        ("source-preserved", {"slotting_reference_valid": False}),
        ("tapered", {"context": context | {"taper_angle_deg": 10.}})):
        values = base | changes
        cases.append(record("adaptive-ramp-" + name, "adaptive_ramp_feed", values, adaptive_ramp_feed, **values))
    return cases


def recommendation_cases():
    cases = []
    for name, req in (("fixed-valid", request()), ("fixed-invalid", request(max_deflection_mm=1e-8)),
                       ("invalid-input", replace(request(), workholding_mode="unknown"))):
        cases.append(record(name, "recommend_cut", snapshot(req), recommend_cut, req))
    for seed in (0, 1, -7, 4294967297):
        req = replace(request(doc_mm=Range(.5, 4.), woc_mm=Range(.2, 2.),
                              chipload_mm=Range(.01, .06), surface_speed_m_min=Range(40., 80.)), seed=seed)
        cases.append(record(f"optimizer-seed-{seed}", "recommend_cut", snapshot(req), recommend_cut, req))
    for mode in ("gentle", "very_gentle"):
        req = replace(request(doc_mm=Range(.5, 4.), woc_mm=Range(.2, 2.), chipload_mm=Range(.01, .06)),
                      workholding_mode=mode)
        cases.append(record("workholding-" + mode, "recommend_cut", snapshot(req), recommend_cut, req))
    req = request(doc_mm=Range(.5, 4.), woc_mm=Range(.2, 2.), chipload_mm=Range(.01, .06), max_deflection_mm=1e-12)
    cases.append(record("optimizer-no-feasible-best-attempt", "recommend_cut", snapshot(req), recommend_cut, req))
    return cases


def profile_inputs(machine, tool, material, strategy):
    return dict(machine=asdict(machine), tool=asdict(tool), material=asdict(material),
                strategy=asdict(strategy), family=asdict(load_tool_family_profile(tool.family)), provenance={})


def calculator_cases():
    cases = []
    machine, material = load_machine_profile("pm728vt"), load_material_profile("aluminum")
    standard = load_strategy_profile("standard")
    tool_override = replace(BASE_TOOL,
        material_adjustments={"aluminum": ToolMaterialAdjustment(.8, 1.1)},
        material_overrides={"aluminum": ToolMaterialOverride(Range(45., 65.), Range(.025, .045))})
    variants = [
        ("profile", BASE_TOOL, standard, {}),
        ("family-scale", replace(BASE_TOOL, family="ball_endmill", ballnose=True), standard, {}),
        ("tool-scale", replace(BASE_TOOL, material_adjustments={"aluminum": ToolMaterialAdjustment(.8, 1.1)}), standard, {}),
        ("tool-override", tool_override, standard, {}),
        ("explicit-over-override", tool_override, replace(standard, surface_speed_scale=.5, chipload_scale=.5),
            {"surface_speed": Range(50., 70.), "chipload": Range(.02, .03)}),
        ("strategy-scale", BASE_TOOL, load_strategy_profile("adaptive_roughing"), {}),
        ("finishing-policy", BASE_TOOL, load_strategy_profile("profile_finishing"), {}),
        ("drill-table", replace(BASE_TOOL, family="drill", flutes=2, flute_length_mm=50., stickout_mm=60.), standard, {}),
        ("spot-feed-rev", replace(BASE_TOOL, family="spot_drill", flutes=2), standard, {}),
        ("face-missing-data", replace(BASE_TOOL, family="face_mill", diameter_mm=40., flutes=4), standard, {}),
        ("face-explicit", replace(BASE_TOOL, family="face_mill", diameter_mm=40., flutes=4), standard,
            {"surface_speed": Range(60., 80.), "chipload": Range(.04, .08)}),
        ("face-stored", replace(tool_override, family="face_mill", diameter_mm=40., flutes=4), standard, {}),
    ]
    for name, tool, strategy, options in variants:
        profiles = profile_inputs(machine, tool, material, strategy)
        cases.append(record("defaults-"+name, "resolve_defaults", {"profiles": profiles, "options": options},
                            resolve_defaults, machine, tool, material, strategy, **options))
        limits = dict(doc_mm=Range.fixed(1.), woc_mm=Range.fixed(tool.diameter_mm if "drill" in tool.family else .5),
                      restarts=4) | options
        add_calculation(cases, name, machine, tool, material, strategy, limits)
    drill = replace(BASE_TOOL, family="drill", flutes=2, flute_length_mm=60., stickout_mm=65.)
    for name, tool, options in (
        ("drill-deep-derated", drill, {"doc_mm": Range.fixed(35.)}),
        ("drill-deep-explicit", drill, {"doc_mm": Range.fixed(35.), "surface_speed": Range(40., 60.), "chipload": Range(.05, .1)}),
        ("drill-pilot", drill, {"pilot_diameter_mm": 4.}),
        ("explicit-radial-off", BASE_TOOL, {"radial_chip_thinning": False}),
        ("explicit-deflection", BASE_TOOL, {"max_deflection_mm": .001}),
        ("rpm-cap", BASE_TOOL, {"rpm_cap": 2000.}),
        ("fixed-impossible", BASE_TOOL, {"surface_speed": Range.fixed(60.), "chipload": Range.fixed(.03), "max_deflection_mm": 1e-9}),
    ):
        limits = dict(doc_mm=Range.fixed(3.), woc_mm=Range.fixed(tool.diameter_mm if tool.family == "drill" else .5), restarts=4) | options
        add_calculation(cases, name, machine, tool, material, load_strategy_profile("adaptive_roughing"), limits)
    return cases


def add_calculation(cases, name, machine, tool, material, strategy, options):
    def adapted_calculate():
        outcome = calculate(machine, tool, material, strategy, **options)
        result = asdict(outcome)
        result["request"] = snapshot(outcome.request)
        return result
    cases.append(record("calculate-"+name, "calculate", {"profiles": profile_inputs(machine, tool, material, strategy),
                                           "options": options}, adapted_calculate))


def holemaking_cases():
    cases = []
    machine, material = load_machine_profile("pm728vt"), load_material_profile("aluminum")
    strategy = load_strategy_profile("standard")
    drill = replace(BASE_TOOL, family="drill", flutes=2)
    for name, tool, options in (
        ("carbide", drill, {}), ("hss", replace(drill, tool_material="hss"), {}),
        ("tiny", replace(drill, diameter_mm=.5), {}), ("large", replace(drill, diameter_mm=19.), {}),
    ):
        inputs = {"tool": asdict(tool), "material_name": material.name}
        cases.append(record("feed-" + name, "generic_drill_feed", inputs, generic_drill_feed, tool, material.name))
        profiles = profile_inputs(machine, tool, material, strategy)
        cases.append(record("speed-" + name, "resolve_automatic_surface_speed", {"profiles": profiles, "options": options},
                            resolve_automatic_surface_speed, machine, tool, material, strategy, **options))
    for path in sorted((ROOT / "mymill_feeds/profiles/materials").glob("*.yaml")):
        mat=load_material_profile(path.stem)
        for substrate in ("carbide","hss"):
            tool=replace(drill,tool_material=substrate)
            values={"tool":asdict(tool),"material_name":mat.name}
            cases.append(record(f"feed-material-{path.stem}-{substrate}","generic_drill_feed",values,generic_drill_feed,tool,mat.name))
            profiles=profile_inputs(machine,tool,mat,strategy)
            cases.append(record(f"speed-material-{path.stem}-{substrate}","resolve_automatic_surface_speed",{"profiles":profiles,"options":{}},resolve_automatic_surface_speed,machine,tool,mat,strategy))
    tool=replace(drill,diameter_mm=25.,tool_material="hss")
    fast_floor=replace(machine,min_rpm=3000.)
    profiles=profile_inputs(fast_floor,tool,material,strategy)
    cases.append(record("speed-below-spindle-minimum","resolve_automatic_surface_speed",{"profiles":profiles,"options":{}},resolve_automatic_surface_speed,fast_floor,tool,material,strategy))
    for depth in (0., 12.7, 19.05, 25.4, 31.75, 38.1, 50.):
        values = {"depth_mm": depth, "diameter_mm": 6.35}
        cases.append(record(f"depth-{depth:g}", "deep_hole_derating", values, deep_hole_derating, **values))
    for name, values in (
        ("metric", dict(nominal_diameter_mm=6., pitch_mm=1.)),
        ("large-torque", dict(nominal_diameter_mm=20., pitch_mm=2.5)),
        ("explicit", dict(nominal_diameter_mm=6., pitch_mm=1., tap_drill_mm=5.1, rpm_cap=300., surface_speed=Range(5., 10.))),
        ("invalid-pitch", dict(nominal_diameter_mm=6., pitch_mm=0.)),
    ):
        cases.append(record("tap-" + name, "calculate_tapping", {"machine": asdict(machine), "material": asdict(material), "options": values},
                            calculate_tapping, machine, material, **values))
    for name, values in (
        ("normal", dict(reamer_diameter_mm=6., pilot_diameter_mm=5.7)),
        ("deep", dict(reamer_diameter_mm=6., pilot_diameter_mm=5.7, depth_mm=35.)),
        ("heavy-stock", dict(reamer_diameter_mm=6., pilot_diameter_mm=4.)),
        ("invalid-pilot", dict(reamer_diameter_mm=6., pilot_diameter_mm=6.)),
    ):
        cases.append(record("ream-" + name, "calculate_reaming", {"machine": asdict(machine), "material": asdict(material), "options": values},
                            calculate_reaming, machine, material, **values))
    thread_tool = replace(BASE_TOOL, diameter_mm=4.5, stickout_mm=15., flute_length_mm=2.)
    for name, tool, options in (
        ("internal", thread_tool, {}), ("external", thread_tool, {"internal": False}),
        ("split-passes", replace(thread_tool, stickout_mm=40., max_deflection_mm=.004), {}),
        ("tool-too-large", replace(thread_tool, diameter_mm=8.), {}),
    ):
        values = dict(major_diameter_mm=8., pitch_mm=1.25) | options
        cases.append(record("thread-" + name, "calculate_thread_milling", {"profiles": profile_inputs(machine, tool, material, strategy), "options": values},
                            calculate_thread_milling, machine, tool, material, strategy, **values))
    facing = dict(chipload_mm={"minimum": .04, "maximum": .12}, max_axial_doc_mm=2.,
                  source="Frozen declared test insert envelope", basis="user_assumption")
    for level in (0., 50., 100.):
        values = dict(facing_limits=facing, aggressiveness=level, requested_max_doc_mm=3.)
        cases.append(record(f"facing-level-{level:g}", "resolve_facing_limits", values, resolve_facing_limits, **values))
    values = dict(facing_limits=facing | {"source": ""}, aggressiveness=50., requested_max_doc_mm=3.)
    cases.append(record("facing-invalid-provenance", "resolve_facing_limits", values, resolve_facing_limits, **values))
    for name, changes in (("missing",None),("empty",{}),("reversed",facing|{"chipload_mm":{"minimum":.12,"maximum":.04}}),
                          ("bad-basis",facing|{"basis":"inferred"}),("boolean-chip",facing|{"chipload_mm":{"minimum":True,"maximum":.12}})):
        values=dict(facing_limits=changes,aggressiveness=50.,requested_max_doc_mm=3.)
        cases.append(record("facing-invalid-"+name,"resolve_facing_limits",values,resolve_facing_limits,**values))
    for name,changes in (("level-low",{"aggressiveness":-1.}),("level-high",{"aggressiveness":101.}),("zero-depth",{"requested_max_doc_mm":0.})):
        values=dict(facing_limits=facing,aggressiveness=50.,requested_max_doc_mm=3.)|changes
        cases.append(record("facing-invalid-"+name,"resolve_facing_limits",values,resolve_facing_limits,**values))
    return cases


def operation_mode_cases():
    cases=[]
    for operation,family in (("adaptive","flat_endmill"),("adaptive2d","bullnose_endmill"),
                             ("contour2d","single_flute_endmill"),("contour2d","ball_endmill"),("drill","drill")):
        values=dict(operation=operation,cutter_family=family)
        cases.append(record(f"capability-{operation}-{family}","operation_mode_capabilities",values,operation_mode_capabilities,**values))
        for mode in ("default","roughing","finishing","hsm"):
            for radial in (None,False,True):
                values=dict(operation=operation,cutter_family=family,default_profile="standard",calculation_mode=mode,radial_chip_thinning=radial)
                cases.append(record(f"mode-{operation}-{family}-{mode}-{radial}","resolve_operation_mode",values,resolve_operation_mode,**values))
    values=dict(operation="adaptive",cutter_family="flat_endmill",default_profile="standard",calculation_mode="unknown")
    cases.append(record("mode-invalid-name","resolve_operation_mode",values,resolve_operation_mode,**values))
    return cases


def source_hashes():
    paths = _input_reads | {Path(__file__).resolve()}
    # Imports may open only bytecode. Always hash the corresponding source.
    for name, module in sys.modules.items():
        if name == "mymill_feeds" or name.startswith("mymill_feeds."):
            filename = getattr(module, "__file__", None)
            if filename and Path(filename).suffix == ".py":
                paths.add(Path(filename).resolve())
    return {str(path.relative_to(ROOT)): hashlib.sha256(path.read_bytes()).hexdigest()
            for path in sorted(paths)}


FLOAT_RELATIVE = 1e-9
FLOAT_ABSOLUTE = 1e-11


def first_difference(old, new, path="$"):
    """Return where two fixture documents differ beyond float rounding, or None.

    Floats may differ in their last digits across platform libm builds, so
    they compare within the fixtures' declared tolerances. Everything else,
    including key sets, array lengths and order, must match exactly.
    """
    if isinstance(old, float) or isinstance(new, float):
        if (type(old) in (int, float) and type(new) in (int, float)
                and math.isclose(old, new, rel_tol=FLOAT_RELATIVE, abs_tol=FLOAT_ABSOLUTE)):
            return None
        return path
    if type(old) is not type(new):
        return path
    if isinstance(old, dict):
        if old.keys() != new.keys():
            return path
        for key in old:
            found = first_difference(old[key], new[key], f"{path}.{key}")
            if found:
                return found
        return None
    if isinstance(old, list):
        if len(old) != len(new):
            return path
        for index, (a, b) in enumerate(zip(old, new)):
            found = first_difference(a, b, f"{path}[{index}]")
            if found:
                return found
        return None
    return None if old == new else path


def check_fixture(path, contents, failed):
    if not path.exists():
        failed.append(f"{path.relative_to(ROOT)} (missing)")
        return
    existing = path.read_text()
    if existing == contents:
        return
    found = first_difference(json.loads(existing), json.loads(contents))
    if found:
        failed.append(f"{path.relative_to(ROOT)} at {found}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    table_dir = ROOT / "crates/chipwise-feeds/src/tables"
    tables = {name: yaml.safe_load((ROOT / f"mymill_feeds/data/{name}.yaml").read_text())
              for name in ("generic_drilling_feeds", "generic_drilling_speeds", "tapping_speeds")}
    loaders = {"materials": load_material_profile, "strategies": load_strategy_profile,
               "tool_families": load_tool_family_profile}
    tables["builtin_profiles"] = {
        kind: {path.stem: asdict(loader(str(path))) for path in sorted((ROOT / "mymill_feeds/profiles" / kind).glob("*.yaml"))}
        for kind, loader in loaders.items()}
    groups = {"evaluate_cut": evaluation_cases(), "path_feed": path_cases(),
              "ramp_feed": ramp_cases(), "recommend_cut": recommendation_cases(),
              "calculator": calculator_cases(), "holemaking": holemaking_cases(),
              "operation_modes": operation_mode_cases()}
    metadata = {"implementation": "chipwise-python", "version": 1,
                "generator": "scripts/generate-rust-feeds-fixtures.py",
                "config_root": str(CONFIG_ROOT.relative_to(ROOT)), "source_sha256": source_hashes()}
    failed = []
    for name, data in tables.items():
        path = table_dir / (name + ".json")
        contents = json.dumps(data, indent=2, sort_keys=True, allow_nan=False) + "\n"
        if args.check:
            check_fixture(path, contents, failed)
        else:
            table_dir.mkdir(parents=True, exist_ok=True)
            path.write_text(contents)
    for name, cases in groups.items():
        ids = [case["id"] for case in cases]
        if len(ids) != len(set(ids)):
            raise ValueError(f"Duplicate case IDs in {name}")
        document = {"schema_version": 1, "oracle": metadata,
                    "tolerances": {"float_relative": FLOAT_RELATIVE, "float_absolute": FLOAT_ABSOLUTE,
                                   "categorical": "exact", "array_order": "exact"}, "cases": cases}
        contents = json.dumps(document, indent=2, sort_keys=True, allow_nan=False) + "\n"
        path = DEST / (name + ".json")
        if args.check:
            check_fixture(path, contents, failed)
        else:
            DEST.mkdir(parents=True, exist_ok=True)
            path.write_text(contents)
        print(f"{name}: {len(cases)} cases")
    if failed:
        raise SystemExit("Oracle fixtures differ: " + ", ".join(failed))


if __name__ == "__main__":
    main()

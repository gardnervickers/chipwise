"""One-operation calculation contract for the Fusion cutting-data palette."""
from __future__ import annotations
import json, math, sys
from dataclasses import asdict, replace
from .calculator import calculate, resolve_defaults
from .models import Range
from .profiles import load_machine_profile, load_material_profile, load_strategy_profile
from .recipe_cli import _tool_from_record, _default_envelope, _machine_limited_surface_speed, _fusion_preset

from fusion_addins.MymillCuttingData.operation_contract import STRATEGIES as OPERATION_STRATEGIES, DRILL_CYCLES
STRATEGIES = {key: value[0] for key,value in OPERATION_STRATEGIES.items()}

def positive(value, label):
    value = float(value)
    if not math.isfinite(value) or value <= 0:
        raise ValueError(f"{label} must be finite and positive")
    return value

def calculate_operation(data):
    if data.get("capabilities",{}).get("mode")=="baseline":
        from .baseline_cli import calculate_baseline
        return calculate_baseline(data)
    strategy_name = STRATEGIES.get(data["strategy"]) or data.get("capabilities",{}).get("model_profile")
    if not strategy_name:
        raise ValueError("Supported operations: 2D Adaptive, Face, 2D Contour, internal cylindrical Bore, and Drill.")
    aggression = float(data["aggressiveness"])
    if not math.isfinite(aggression) or not 0 <= aggression <= 100:
        raise ValueError("Aggressiveness must be between 0 and 100")
    tool, warnings = _tool_from_record(data["tool"], index=0, default_tool_material="carbide")
    if tool.family in {"chamfer_mill", "ball_endmill"}:
        raise ValueError("This tool geometry is not supported by this panel yet")
    drilling=data["strategy"]=="drill"
    facing=data["strategy"]=="face"
    op_context=data.get("operation_context",{})
    if drilling:
        if tool.family not in {"drill","spot_drill"}:raise ValueError("Drill operation requires a twist or spot drill")
        if op_context.get("cycle_type") not in DRILL_CYCLES:raise ValueError("Supported drill cycles: drilling, chip-breaking, deep-drilling; tapping and reaming are not milling feeds")
    elif tool.family in {"drill","spot_drill"}:raise ValueError("Milling operation requires a milling cutter")
    for v, label in [(tool.diameter_mm,"Diameter"),(tool.flutes,"Flutes"),(tool.stickout_mm,"Stickout")]:
        positive(v, label)
    if not tool.flute_length_mm:
        raise ValueError("Set the tool's flute length before calculating")
    positive(tool.flute_length_mm,"Flute length")
    if any("estimated stickout" in w or "missing flute count" in w or "tool material not specified" in w for w in warnings):
        raise ValueError("Set flute count, cutter material, and stickout in the tool before calculating")
    machine = load_machine_profile(data.get("machine_profile", "mymill"))
    sources = {"speed":"local profile", "feed":"local profile", "power":"local profile", "torque":"local profile"}
    live = data.get("machine_limits", {})
    changes = {}
    # A Fusion machine definition may be partially populated. Never use zero/NaN.
    for key in ["max_rpm", "min_rpm", "max_feed_mm_min", "spindle_power_kw", "peak_torque_rpm"]:
        raw = live.get(key)
        if raw is not None and math.isfinite(float(raw)) and float(raw)>0:
            value=float(raw)
            if key in {"max_rpm","max_feed_mm_min","spindle_power_kw"}: value=min(value,getattr(machine,key))
            if key=="min_rpm": value=max(value,machine.min_rpm)
            changes[key]=value
            sources[{"max_rpm":"speed","min_rpm":"speed","max_feed_mm_min":"feed","spindle_power_kw":"power","peak_torque_rpm":"torque"}[key]]="Fusion + local profile"
    machine=replace(machine,**changes)
    if machine.min_rpm>=machine.max_rpm: raise ValueError("Machine RPM limits do not overlap")
    material=load_material_profile(data["material"])
    strategy=load_strategy_profile(strategy_name)
    doc_cap=min(tool.flute_length_mm,tool.stickout_mm) if drilling else positive(data.get("max_doc_mm",min(tool.flute_length_mm,tool.stickout_mm)),"Maximum stepdown")
    woc_cap=tool.diameter_mm if drilling or data["strategy"]=="bore" else positive(data["max_woc_mm"],"Maximum engagement")
    if woc_cap>tool.diameter_mm:raise ValueError("Engagement cannot exceed cutter diameter")
    if doc_cap>min(tool.flute_length_mm,tool.stickout_mm):raise ValueError("Stepdown exceeds flute length or stickout")
    drill_rpm=drill_feed=None
    if drilling:
        drill_rpm=positive(data.get("drill_rpm",0),"Starting drill RPM")
        drill_feed=positive(data.get("drill_feed_per_rev_mm",0),"Starting drill feed per revolution")
        drill_rpm=min(drill_rpm,machine.max_rpm)
        if drill_rpm<machine.min_rpm:raise ValueError("Starting drill RPM is below the machine minimum")
    doc, woc=_default_envelope(tool,strategy_name)
    doc=Range(min(doc.minimum,doc_cap),min(doc.maximum,doc_cap))
    if data["strategy"]=="face":doc=Range(min(.1,doc_cap),min(doc.maximum,doc_cap))
    if data["strategy"]=="bore":
        if op_context.get("multiple_passes") or op_context.get("finishing_passes"):raise ValueError("Bore with multiple radial passes needs engagement analysis; disable it or keep its existing cutting data")
        if op_context.get("compensation_type","computer")!="computer":raise ValueError("Bore feed conversion requires computer compensation")
        stock=float(op_context.get("radial_stock_mm",0))
        if not math.isfinite(stock) or stock<0:raise ValueError("Bore radial stock must be finite and nonnegative")
        hole=positive(op_context.get("hole_diameter_mm",0),"Bore diameter")-2*stock
        if hole<=tool.diameter_mm:raise ValueError("Bore diameter must exceed cutter diameter")
        doc=Range(min(.05,doc_cap),doc_cap)
        warnings.append("Bore uses a full-width load estimate and the smallest selected cylinder minus radial stock for conservative circular-feed conversion; selected pitch is the Z advance per revolution. Circular feed uses XY center-path conversion; helix engagement and bore stock are not measured.")
    woc=Range(min(woc.minimum,woc_cap),min(woc.maximum,woc_cap))
    if data["strategy"]=="contour2d":
        woc=Range.fixed(woc_cap)
        if not op_context.get("roughing_passes"):
            warnings.append("Contour engagement is an explicit load assumption, not a geometry measurement; radial-pass controls are unchanged.")
    # The slider expands the chipload and available-load budget within profile limits.
    budget=0.5+0.5*aggression/100
    machine=replace(machine,power_scale=machine.power_scale*budget,torque_scale=machine.torque_scale*budget)
    if facing:
        face_rpm=min(positive(data.get("face_rpm",0),"Starting face RPM"),machine.max_rpm)
        face_chip=positive(data.get("face_feed_per_tooth_mm",0),"Starting face feed per tooth")
        if face_rpm<machine.min_rpm:raise ValueError("Starting face RPM is below the machine minimum")
        surface=Range.fixed(math.pi*tool.diameter_mm*face_rpm/1000)
        chip=Range(face_chip*.5,face_chip*budget)
        warnings.append("Facing uses your explicit starting RPM and feed/tooth, initially the open operation, as upper bounds; insert-specific cutting data is not inferred.")
    elif drilling:
        surface=Range.fixed(math.pi*tool.diameter_mm*drill_rpm/1000)
        chip=Range(drill_feed*.5,drill_feed*budget)
    else:
        defaults=resolve_defaults(machine,tool,material,strategy)
        chip=defaults["chipload"].final_range
        chip=Range(chip.minimum,chip.minimum+(chip.maximum-chip.minimum)*aggression/100)
        surface=_machine_limited_surface_speed(tool,machine,material,strategy)
    outcome=calculate(machine,tool,material,strategy,doc_mm=doc,woc_mm=woc,
                      surface_speed=surface,chipload=chip,seed=0,restarts=16)
    if outcome.result is None:raise ValueError(outcome.error or "No valid cut within these limits")
    result=outcome.result
    preset=_fusion_preset(tool,material.name,strategy_name,result)
    # Keep full precision for Apply; display rounding belongs to the palette.
    preset.update(spindle_speed_rpm=result.rpm,cutting_feedrate_mm_min=result.feed_mm_min,
                  plunge_feedrate_mm_min=result.plunge_mm_min,ramp_feedrate_mm_min=result.plunge_mm_min,
                  doc_mm=result.doc_mm,woc_mm=result.woc_mm,
                  lead_in_feedrate_mm_min=result.feed_mm_min*.6,lead_out_feedrate_mm_min=result.feed_mm_min*.6)
    if drilling:
        preset["plunge_feedrate_mm_min"]=result.feed_mm_min
        preset["feed_per_revolution_mm"]=result.feed_mm_min/result.rpm
        warnings.append("Drilling speed and feed/rev are bounded from your explicit starting inputs (initially the open operation), not generic milling defaults. Cycle, peck depth and hole depth stay unchanged.")
    if data["strategy"]=="bore":
        factor=(hole-tool.diameter_mm)/hole
        preset["circular_feed_factor"]=factor
        preset["cut_contour_diameter_mm"]=hole
        preset["cutting_feedrate_mm_min"]*=factor
        preset["ramp_feedrate_mm_min"]=min(preset["ramp_feedrate_mm_min"],preset["cutting_feedrate_mm_min"])
        preset["lead_in_feedrate_mm_min"]=preset["cutting_feedrate_mm_min"]*.6
        preset["lead_out_feedrate_mm_min"]=preset["cutting_feedrate_mm_min"]*.6
    if "face" in data["tool"].get("type","").lower():warnings.append("Face-mill load estimate uses the existing generic cutter model; insert geometry is not modeled.")
    return {"ok":True,"preset":preset,"result":result.as_dict(),"feed_reference":("tool_center_xy" if data["strategy"]=="bore" else "linear"),"machine":asdict(machine),"sources":sources,"warnings":warnings}

def main():
    try: result=calculate_operation(json.load(sys.stdin))
    except Exception as e:result={"ok":False,"error":str(e)}
    print(json.dumps(result,allow_nan=False))
    return 0 if result["ok"] else 1

if __name__=="__main__":raise SystemExit(main())

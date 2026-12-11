"""Calculate cutting data for one operation."""
from __future__ import annotations
import json, math, sys
from dataclasses import asdict, replace
from .calculator import machine_limited_surface_speed, slowed_speed_warning
from .native_calculations import (calculate, resolve_defaults, resolve_operation_mode,
    resolve_automatic_surface_speed, generic_drill_feed, adaptive_ramp_feed)
from .models import Range
from .cutting_speed import MissingDrillingSpeed
from .drill_feeds import MIN_DRILL_CHIP_PER_LIP_MM, MissingDrillFeed, drill_feed_floor, slowed_feed_reason
from .fusion_tool_types import PALETTE_FAMILIES, TAP_TYPES, THREAD_MILL, normalized_type
from .profiles import builtin_override_notes, load_machine_profile, load_material_profile, load_strategy_profile
from .recipe_cli import _tool_from_record, _default_envelope, _machine_limited_surface_speed, _slowed_surface_speed, _fusion_preset
from .tool_values import MissingToolValues, apply_values, report as tool_value_report
from .adaptive_plan import plan_adaptive_engagement
from .facing_passes import FacingRaster, calculate_facing_preferred
from .contour_feed import internal_finish_plan

STRATEGIES = {
    "adaptive2d": "adaptive_roughing",
    "face": "facing",
    "contour2d": "profile_finishing",
    "bore": "slotting",
    "drill": "standard",
    "thread": "profile_finishing",
}
DRILL_CYCLES = {"drilling", "chip-breaking", "deep-drilling"}

def positive(value, label):
    value = float(value)
    if not math.isfinite(value) or value <= 0:
        raise ValueError(f"{label} must be finite and positive")
    return value

def operation_stepdown_and_woc(engagement,op_context):
    """The heaviest pass the toolpath actually takes.

    Stepdown is the max stepdown unless the cut is shallower (one pass at the
    full depth), or even stepdowns split the depth into equal passes. WOC is
    Fusion's maximum load (optimal load plus its allowed deviation) when known.
    """
    max_step=positive(engagement["doc_mm"],"Operation stepdown")
    woc=positive(engagement["woc_mm"],"Operation optimal load")
    notes=[]
    depth=op_context.get("cut_depth_mm")
    if isinstance(depth,(int,float)) and math.isfinite(depth) and depth>0:
        passes=max(1,math.ceil(depth/max_step-1e-9))
        step=depth/passes if op_context.get("even_stepdowns") or passes==1 else max_step
        if step<max_step-1e-9:notes.append(f"{depth:.2f} mm deep in {passes} pass{'es' if passes>1 else ''} of {step:.2f} mm")
        max_step=step
    peak=op_context.get("maximum_load_mm")
    if isinstance(peak,(int,float)) and math.isfinite(peak) and peak>=woc:
        if peak>woc+1e-9:notes.append(f"peak WOC {peak:.2f} mm (optimal load plus Fusion's deviation)")
        woc=peak
    return max_step,woc,(" ("+"; ".join(notes)+")" if notes else "")


def calculate_depth_preferred(*args,doc_mm,**kwargs):
    """Try the upper depth first, then bounded trials above the old MRR result.

    Feasibility is not assumed monotonic. This finds a preferred tested cut,
    not a globally deepest cut or an optimum cycle time.
    """
    target=doc_mm.maximum;trials=[]
    def fixed(depth):
        outcome=calculate(*args,doc_mm=Range.fixed(depth),**kwargs)
        trials.append({"doc_mm":depth,"found":outcome.result is not None})
        return outcome
    def finish(outcome,source):
        return outcome,{"policy":"maximum_depth_first","target_mm":target,
                        "minimum_mm":doc_mm.minimum,"selected_mm":outcome.result.doc_mm if outcome.result else None,
                        "selected_source":source,"fixed_depth_trials":trials,
                        "global_optimality_proven":False}
    upper=fixed(target)
    if upper.result is not None or doc_mm.is_fixed:return finish(upper,"maximum_depth")
    baseline=calculate(*args,doc_mm=doc_mm,**kwargs)
    floor=baseline.result.doc_mm if baseline.result is not None else doc_mm.minimum
    for index in range(1,9):
        depth=target-(target-floor)*index/8
        if baseline.result is not None and depth<=floor+1e-9:break
        candidate=fixed(depth)
        if candidate.result is not None:return finish(candidate,"shallower_fixed_trial")
    return finish(baseline,"mrr_fallback")


def resolve_machine(data):
    """Local machine profile, tightened by any populated Fusion machine limits."""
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
    return machine,sources


TAPPING_CYCLES={"tapping","left-tapping","right-tapping","tapping-with-chip-breaking",
                "left-tapping-with-chip-breaking","right-tapping-with-chip-breaking"}
def drill_surface_speed(machine,tool,material,strategy,explicit,rpm_cap):
    """Drilling speed from the drill table, or else the material's milling range, as calculate() does."""
    try:
        return resolve_automatic_surface_speed(machine,tool,material,strategy,surface_speed=explicit,rpm_cap=rpm_cap)
    except MissingDrillingSpeed as missing:
        tool_material=tool.tool_material.lower()
        if tool_material not in material.tooling:
            others=" or ".join(sorted(material.tooling))
            raise ValueError(f"There is no {tool_material.upper()} cutting data for {material.name}, so there is no drilling speed "
                             f"for this drill. Use a {others or 'different'} drill, or enter a cutting speed.") from missing
        speed_machine=replace(machine,max_rpm=min(machine.max_rpm,rpm_cap)) if rpm_cap is not None else machine
        milling=resolve_defaults(speed_machine,tool,material,strategy)["surface_speed"].final_range
        milling=machine_limited_surface_speed(milling,tool,speed_machine) or milling
        resolution=resolve_automatic_surface_speed(machine,tool,material,strategy,surface_speed=milling,rpm_cap=rpm_cap)
        return replace(resolution,source="milling_profile_fallback",basis="material_milling_speed_profile",
                       warnings=resolution.warnings+(f"The drilling speed table has no row for {material.name} with {tool_material.upper()} drills, "
                                                     "so the material's milling speed range is used. Drills usually run slower than that: "
                                                     "check the first hole, or enter a cutting speed.",))


def _aggression(data):
    value=float(data["aggressiveness"])
    if not math.isfinite(value) or not 0<=value<=100:raise ValueError("Aggressiveness must be between 0 and 100")
    return value


def _explicit_speed(data):
    raw=data.get("surface_speed_m_min")
    return None if raw is None else Range(positive(raw.get("minimum"),"Minimum cutting speed"),positive(raw.get("maximum"),"Maximum cutting speed"))


def calculate_tapping_operation(data):
    """Tap RPM from the tap speed table; Fusion keeps feed = pitch x RPM, so only RPM is written."""
    from .native_calculations import calculate_tapping
    tool=data["tool"];geometry=tool.get("geometry") or {};factor=25.4 if tool.get("unit")=="inches" else 1.0
    if normalized_type(tool.get("type")) not in TAP_TYPES:raise ValueError("Tapping cycle requires a tap tool")
    diameter=positive((geometry.get("DC") or 0)*factor,"Tap diameter")
    pitch=positive((geometry.get("TP") or 0)*factor,"Tap thread pitch")
    machine,sources=resolve_machine(data)
    rpm_cap=data.get("rpm_cap")
    if rpm_cap is not None:rpm_cap=positive(rpm_cap,"Maximum RPM")
    material=load_material_profile(data["material"])
    tap_drill=(data.get("operation_context") or {}).get("tap_drill_mm")
    tap_drill=positive(tap_drill,"Tap drill diameter") if tap_drill is not None else None
    tap=calculate_tapping(machine,material,nominal_diameter_mm=diameter,pitch_mm=pitch,tap_drill_mm=tap_drill,
                          tap_flutes=int(geometry.get("NOF") or 3),rpm_cap=rpm_cap,surface_speed=_explicit_speed(data),
                          speed_fraction=_aggression(data)/100)
    if not tap.valid:
        if "torque_max" in tap.violations:raise ValueError(_tap_torque_message(machine,tap,diameter,pitch))
        raise ValueError("Tapping is outside machine limits: "+", ".join(sorted(tap.violations)))
    power=tap.torque_nm*tap.rpm/9549.296585513721
    result={"rpm":tap.rpm,"feed_mm_min":tap.feed_mm_min,"surface_speed_m_min":tap.surface_speed_m_min,"chipload_mm":pitch,
            "power_kw":power,"torque_nm":tap.torque_nm,"valid":True,"spindle_range":tap.spindle_range,
            "constraint_utilization":{"rpm":tap.rpm/machine.max_rpm,"torque":tap.torque_nm/max(tap.available_torque_nm,1e-9)},
            "recommendation_diagnostics":{"fixed_variables":[]}}
    preset={"spindle_speed_rpm":tap.rpm,"cutting_feedrate_mm_min":tap.feed_mm_min,"plunge_feedrate_mm_min":tap.feed_mm_min,
            "feed_per_revolution_mm":pitch,"tapping":True,"doc_mm":None,"woc_mm":None}
    warnings=list(tap.warnings)+[f"Tap speed {tap.surface_speed_range_m_min.minimum:.0f}-{tap.surface_speed_range_m_min.maximum:.0f} m/min from the tap speed table; intensity moves within it. Only spindle speed is written: Fusion keeps feed at pitch ({pitch:.3f} mm) x RPM."]
    warnings+=builtin_override_notes(material=material)
    return {"ok":True,"preset":preset,"result":result,"feed_reference":"pitch_synchronized","machine":asdict(machine),"sources":sources,
            "calculation_mode":None,"ramp_feed":None,"speed_resolution":None,"facing_limits":None,"warnings":warnings}


def _tap_torque_message(machine,tap,diameter,pitch):
    """How far a tap is beyond the spindle's torque, and what would cut the thread instead."""
    from .engine import TORQUE_CONSTANT
    steps=["thread-mill it, which takes a small fraction of a tap's torque because the cutter takes one thin chip at a time"]
    for spindle_range in machine.speed_ranges:
        # Tapping slower is safe, so a range that tops out below the tap's RPM still works.
        if spindle_range.min_rpm>tap.rpm:continue
        rpm=min(tap.rpm,spindle_range.max_rpm)
        power=spindle_range.spindle_power_kw or machine.spindle_power_kw
        torque=min(1.0,spindle_range.peak_torque_rpm/rpm)*power*TORQUE_CONSTANT/spindle_range.peak_torque_rpm*machine.torque_scale
        if torque>=tap.torque_nm:
            steps.append(f"or tap at {rpm:.0f} rpm in the {spindle_range.name} belt range ({torque:.2f} N m)")
            break
    return (f"This {diameter:g} x {pitch:g} mm tap needs about {tap.torque_nm:.2f} N m and the spindle has "
            f"{tap.available_torque_nm:.2f} N m at {tap.rpm:.0f} rpm, {tap.torque_nm/max(tap.available_torque_nm,1e-9)*100-100:.0f}% short. "
            "To cut this thread: "+", ".join(steps)+".")


def calculate_thread_operation(data):
    """Helical thread milling: RPM, tool-centre feed and radial passes for the selected thread."""
    from .native_calculations import calculate_thread_milling
    op_context=data.get("operation_context",{})
    if normalized_type(data["tool"].get("type"))!=THREAD_MILL:raise ValueError("Thread operation requires a thread mill")
    if op_context.get("compensation_type","computer")!="computer":raise ValueError("Thread feed conversion requires computer compensation")
    record=apply_values(data["tool"],data.get("tool_values"))
    # Until thread mills have their own model, one is an end mill cutting along its engaged flute.
    tool,warnings=_tool_from_record(record,index=0,default_tool_material="carbide",calculate_as="flat end mill")
    tool_values=tool_value_report(tool,warnings,data.get("tool_values"),required=False)
    major=positive(op_context.get("major_diameter_mm",0),"Thread major diameter")
    pitch=positive(op_context.get("pitch_mm",0),"Thread pitch")
    aggression=_aggression(data)
    machine,sources=resolve_machine(data)
    budget=0.5+0.5*aggression/100
    machine=replace(machine,power_scale=machine.power_scale*budget,torque_scale=machine.torque_scale*budget)
    rpm_cap=data.get("rpm_cap")
    if rpm_cap is not None:machine=replace(machine,max_rpm=min(machine.max_rpm,positive(rpm_cap,"Maximum RPM")))
    material=load_material_profile(data["material"]);strategy=load_strategy_profile("profile_finishing")
    chip=resolve_defaults(machine,tool,material,strategy)["chipload"].final_range
    chip=Range(chip.minimum,chip.minimum+(chip.maximum-chip.minimum)*aggression/100)
    thread=calculate_thread_milling(machine,tool,material,strategy,major_diameter_mm=major,pitch_mm=pitch,
                                    internal=bool(op_context.get("internal",True)),
                                    engaged_length_mm=min(tool.flute_length_mm or pitch,op_context.get("thread_length_mm") or 1e9),
                                    chipload=chip,surface_speed=_explicit_speed(data))
    if not thread.valid:raise ValueError("No thread-milling cut within limits even with 4 radial passes: "+", ".join(sorted(thread.violations)))
    result={"rpm":thread.rpm,"feed_mm_min":thread.tool_center_feed_mm_min,"surface_speed_m_min":thread.surface_speed_m_min,
            "chipload_mm":thread.feed_per_tooth_mm,"power_kw":thread.power_kw,"torque_nm":thread.torque_nm,"deflection_mm":thread.deflection_mm,
            "peak_cutting_force_n":thread.peak_cutting_force_n,"valid":True,"constraint_utilization":thread.constraint_utilization,
            "radial_passes":thread.radial_passes,"recommendation_diagnostics":{"fixed_variables":["doc_mm","woc_mm"]}}
    preset={"spindle_speed_rpm":thread.rpm,"cutting_feedrate_mm_min":thread.tool_center_feed_mm_min,
            "plunge_feedrate_mm_min":thread.tool_center_feed_mm_min/3,"doc_mm":pitch,"woc_mm":thread.radial_depth_per_pass_mm,
            "radial_passes":thread.radial_passes,"radial_stepover_mm":thread.radial_depth_per_pass_mm}
    warnings+=list(thread.warnings)
    warnings+=builtin_override_notes(material=material,strategy=strategy,tool_family=tool.family)
    warnings.append(f"Thread {major:.3f} mm x {pitch:.3f} mm {'internal' if op_context.get('internal',True) else 'external'}; contour feed {thread.contour_feed_mm_min:.0f} mm/min is written as tool-centre feed {thread.tool_center_feed_mm_min:.0f} mm/min."
                    +(f" Needs {thread.radial_passes} radial passes; Apply turns on multiple passes." if thread.radial_passes>1 else ""))
    if op_context.get("major_diameter_estimated"):warnings.append("No modeled thread on the selected face; major diameter is estimated from the hole as minor + 1.0825 x pitch.")
    return {"ok":True,"preset":preset,"result":result,"feed_reference":"tool_center_xy","machine":asdict(machine),"sources":sources,
            "calculation_mode":None,"ramp_feed":None,"speed_resolution":None,"facing_limits":None,"tool_values":tool_values,"warnings":warnings}


def _drill_torque_message(machine,tool,best,chip,budget,aggression,pilot=None):
    """Why a drill fails on torque, by how much, and what would fit: more intensity, a pilot hole or steps."""
    from .holemaking import pilot_plan
    need,have=best.torque_nm,best.available_torque_nm
    full=have/budget
    steps=[]
    if need<=full*(1+1e-9) and aggression<100:
        steps.append(f"raise the intensity to at least {min(100,math.ceil((need/full-.5)*200)):.0f}")
    if tool.family=="drill":
        plan=pilot_plan(machine,diameter_mm=tool.diameter_mm,torque_nm=need,rpm=best.rpm,pilot_diameter_mm=pilot)
        if plan is None:steps+=["mill the hole","or use a smaller drill"]
        elif plan.pilot_range_mm is not None:steps+=[plan.text()+" (enter the pilot's size as this drill's Pilot hole)","or use a smaller drill"]
        else:steps+=[plan.text(),"or use a smaller drill"]
    else:
        steps+=["drill a smaller hole first and open it up with this drill","or use a smaller drill"]
    opening=f" to open the {pilot:g} mm pilot hole" if pilot else ""
    return (f"This {tool.diameter_mm:g} mm drill needs about {need:.2f} N m{opening} even at {chip.minimum:.3f} mm/rev, and the spindle has "
            f"{have:.2f} N m at {best.rpm:.0f} rpm at intensity {aggression:.0f} ({full:.2f} N m at 100). "
            "To drill it: "+", ".join(steps)+".")


def deflection_intensity_scale(aggression):
    """The intensity's share of the deflection allowance: 0.75x at 0, 1x at 50, 1.25x at 100."""
    return .75+.5*aggression/100


def _deflection_message(tool,best,constraints,fixed_engagement,aggression=100.0):
    """Why no cut fits the deflection limit, by how much, and what would."""
    own=tool.max_deflection_mm
    limit=constraints.max_deflection_mm or own
    roughing=constraints.deflection_policy=="report"
    allowed=(f"roughing's {limit:.3f} mm ({limit/own:g}x the tool's {own:.3f} mm limit)" if roughing and abs(limit-own)>1e-12
             else f"the {limit:.3f} mm limit")
    steps=["reduce the operation's stepdown or optimal load" if fixed_engagement else "lower Max stepdown or Max engagement",
           "use a shorter or larger tool",
           *([f"raise the intensity (it allows {deflection_intensity_scale(100)/deflection_intensity_scale(aggression):.2f}x this deflection at 100)"]
             if aggression<100 else []),
           "or raise the strategy's deflection_scale" if roughing
           else "or raise the tool's max_deflection_mm (or the strategy's deflection_scale)"]
    return (f"No cut fits: the closest deflects the {tool.diameter_mm:g} mm tool about {best.deflection_mm:.3f} mm, past {allowed}"
            +(", and would overload it" if "bending_stress_max" in best.violations else "")
            +". To cut it: "+", ".join(steps)+".")


def finishing_positioning(data):
    """User-directed clear-entry assumption, never a measurement of stock."""
    strategy=data["strategy"];cap=data.get("capabilities",{});category=cap.get("category",{})
    context=data.get("operation_context",{})
    finishing=(strategy=="contour2d" or category.get("isMillingStrategy") and category.get("isFinishingStrategy"))
    return bool(finishing and strategy not in {"adaptive","adaptive2d","bore","drill","thread","face"}
                and data.get("calculation_mode","default") not in {"roughing","hsm"} and not context.get("roughing_passes")
                and not cap.get("synchronized") and not cap.get("css"))


def baseline_plunge_controls(data):
    # Discovery already returns active, editable controls; reject contradictory flags.
    return {p["name"]:p for p in data.get("capabilities",{}).get("feeds",[])
            if p.get("unit_type")==3 and p.get("enabled",True) and p.get("editable",True) and not p.get("deprecated")}


def apply_plunge_policy(data,payload):
    """Only the applied Z feed changes; the load and ramp models stay intact."""
    baseline=payload.get("mode")=="baseline";preset=payload["preset"]
    feeds=baseline_plunge_controls(data)
    supported=(finishing_positioning(data) and {"tool_feedPlunge","tool_feedCutting"}<=feeds.keys()) if baseline else data["strategy"] not in {"drill","thread"}
    override=data.get("plunge_feed_mm_min")
    if override is not None and not supported:
        raise ValueError("Plunge feed override requires modeled milling or a finishing operation with an editable mm/min plunge feed")
    limit=payload["machine"]["max_feed_mm_min"]
    if override is not None:
        if isinstance(override,bool):raise ValueError("Plunge feed must be finite and positive")
        override=positive(override,"Plunge feed")
        if override>limit:raise ValueError(f"Plunge feed exceeds the machine feed limit ({limit:g} mm/min)")
    shown={p["name"]:p for p in payload.get("display",{}).get("feeds",[])}
    automatic=shown.get("tool_feedPlunge",{}).get("value") if baseline else preset.get("plunge_feedrate_mm_min")
    cutting=shown.get("tool_feedCutting",{}).get("value") if baseline else preset.get("cutting_feedrate_mm_min")
    if baseline and automatic is None and "tool_feedPlunge" in feeds and data.get("baseline",{}).get("tool_feedPlunge",feeds["tool_feedPlunge"].get("display_value"))==0:automatic=0
    ramp=data.get("operation_context",{}).get("ramp") or {}
    has_entry=ramp.get("enabled") is True or (ramp.get("enabled") is not False and ramp.get("type") not in {None,"noRamp"})
    use_cutting=supported and finishing_positioning(data) and not has_entry
    if not use_cutting and override is None:return payload
    heuristic=automatic
    if use_cutting:
        if cutting is None:raise ValueError("Finishing cutting feed must be finite and positive")
        automatic=positive(cutting,"Finishing cutting feed")
        if automatic>limit:raise ValueError("Finishing cutting feed exceeds the machine feed limit")
    value=override if override is not None else automatic
    if baseline:
        preset["parameter_updates"]["tool_feedPlunge"]=f"{value} mm/min"
        preset["readback"]["tool_feedPlunge"]=value
        if "tool_feedPlunge" in shown:shown["tool_feedPlunge"]["value"]=value
        else:payload["display"]["feeds"].append({"name":"tool_feedPlunge","label":feeds["tool_feedPlunge"]["title"],"value":value,"unit":"mm/min"})
    else:preset["plunge_feedrate_mm_min"]=value
    payload["plunge_feed"]={"source":"user_override" if override is not None else "finishing_positioning",
                            "feed_mm_min":value,"automatic_mm_min":automatic,"entry_load_validated":False}
    if use_cutting:payload["plunge_feed"]["heuristic_mm_min"]=heuristic
    if override is not None:
        estimate=f"{automatic:.1f} mm/min" if automatic is not None else "unset"
        payload["warnings"].append(f"Plunge feed {value:g} mm/min is user-entered (automatic estimate {estimate}). Cleared entry and axial cutting loads are not verified; ramp feed is unchanged by this override.")
    else:
        payload["warnings"].append("Finishing assumes entry is already clear: plunge positioning uses the cutting feed. Clearance is not measured; set Plunge feed explicitly for an axial cutting entry. Ramp feed is unchanged.")
    return payload


def calculate_operation(data):
    if "cutting_profile" in data or "cut_load_percent" in data:
        from .profile_cli import calculate_profile_operation
        return calculate_profile_operation(data)
    cap=data.get("capabilities",{})
    if data.get("plunge_feed_mm_min") is not None and (data["strategy"] in {"drill","thread"} or cap.get("mode")=="baseline" and not (finishing_positioning(data) and {"tool_feedPlunge","tool_feedCutting"}<=baseline_plunge_controls(data).keys())):
        raise ValueError("Plunge feed override requires modeled milling or a finishing operation with an editable mm/min plunge feed")
    if data.get("capabilities",{}).get("mode")=="baseline":
        resolve_operation_mode(data.get("strategy", "baseline"), "baseline", "baseline",
                               calculation_mode=data.get("calculation_mode", "default"),
                               radial_chip_thinning=data.get("radial_chip_thinning"))
        from .baseline_cli import calculate_baseline
        return apply_plunge_policy(data,calculate_baseline(data))
    if data["strategy"]=="drill" and data.get("operation_context",{}).get("cycle_type") in TAPPING_CYCLES:
        return calculate_tapping_operation(data)
    if data["strategy"]=="thread":
        return calculate_thread_operation(data)
    strategy_name = STRATEGIES.get(data["strategy"]) or data.get("capabilities",{}).get("model_profile")
    if not strategy_name:
        raise ValueError("Supported operations: 2D Adaptive, Face, 2D Contour, internal cylindrical Bore, and Drill.")
    aggression = float(data["aggressiveness"])
    if not math.isfinite(aggression) or not 0 <= aggression <= 100:
        raise ValueError("Aggressiveness must be between 0 and 100")
    record = apply_values(data["tool"], data.get("tool_values"))
    tool, warnings = _tool_from_record(record, index=0, default_tool_material="carbide")
    if tool.family not in PALETTE_FAMILIES:
        raise ValueError("This tool geometry is not supported by this panel yet")
    mode=resolve_operation_mode(data["strategy"], tool.family, strategy_name,
                                calculation_mode=data.get("calculation_mode", "default"),
                                radial_chip_thinning=data.get("radial_chip_thinning"))
    envelope_profile=strategy_name
    strategy_name=mode.profile
    drilling=data["strategy"]=="drill"
    facing=data["strategy"]=="face"
    indexable_facing=facing and tool.family=="face_mill"
    facing_limits=None
    if indexable_facing and not data.get("facing_limits"):
        raise ValueError("Needs facing limits: set the chipload range and maximum axial cutting depth")
    op_context=data.get("operation_context",{})
    finish_only_contour=data["strategy"]=="contour2d" and op_context.get("roughing_passes") is False
    if drilling:
        if tool.family not in {"drill","spot_drill"}:raise ValueError("Drill operation requires a twist or spot drill")
        if op_context.get("cycle_type") not in DRILL_CYCLES:raise ValueError("Supported drill cycles: drilling, chip-breaking, deep-drilling; tapping and reaming are not milling feeds")
    elif tool.family in {"drill","spot_drill"}:raise ValueError("Milling operation requires a milling cutter")
    for v, label in [(tool.diameter_mm,"Diameter"),(tool.flutes,"Flutes"),(tool.stickout_mm,"Stickout")]:
        positive(v, label)
    # Missing tool values are named on the card with an input, not a bare error.
    tool_values=tool_value_report(tool,warnings,data.get("tool_values"))
    if any(row["status"]=="missing" for row in tool_values):
        raise MissingToolValues(record,tool_values)
    positive(tool.flute_length_mm,"Flute length")
    machine,sources=resolve_machine(data)
    if data.get("plunge_feed_mm_min") is not None:
        if isinstance(data["plunge_feed_mm_min"],bool):raise ValueError("Plunge feed must be finite and positive")
        if positive(data["plunge_feed_mm_min"],"Plunge feed")>machine.max_feed_mm_min:
            raise ValueError(f"Plunge feed exceeds the machine feed limit ({machine.max_feed_mm_min:g} mm/min)")
    material=load_material_profile(data["material"])
    strategy=load_strategy_profile(strategy_name)
    if mode.requested != "default":
        native_strategy=load_strategy_profile(envelope_profile)
        strategy=replace(strategy, plunge_rate_scale=native_strategy.plunge_rate_scale)
    if indexable_facing:
        from .native_calculations import resolve_facing_limits
        facing_limits=resolve_facing_limits(data["facing_limits"],aggressiveness=aggression,requested_max_doc_mm=positive(data.get("max_doc_mm"),"Maximum stepdown"))
        doc_cap=facing_limits.max_doc_mm
    else:
        default_doc=min(tool.flute_length_mm*(1 if finish_only_contour else .8),tool.stickout_mm)
        doc_cap=min(tool.flute_length_mm,tool.stickout_mm) if drilling else positive(data.get("max_doc_mm",default_doc),"Maximum stepdown")
    if mode.radial_chip_thinning is True and data.get("max_woc_mm") is None:
        raise ValueError("Engine radial chip thinning requires explicit maximum engagement")
    default_woc=min(.25,tool.diameter_mm) if finish_only_contour else tool.diameter_mm
    woc_cap=tool.diameter_mm if drilling or data["strategy"]=="bore" else positive(data.get("max_woc_mm",default_woc),"Maximum engagement")
    if woc_cap>tool.diameter_mm:raise ValueError("Engagement cannot exceed cutter diameter")
    # Max stepdown is a search ceiling, not a demand to exceed tool reach.
    # Intersect it with geometry before validating a user-entered minimum.
    requested_doc_cap=doc_cap
    tool_doc_cap=min(tool.flute_length_mm,tool.stickout_mm)
    doc_cap=min(doc_cap,tool_doc_cap)
    drill_feed=None
    drill_feed_source="the operation's"
    pilot=None
    speed_resolution=None
    if drilling:
        if data.get("pilot_diameter_mm") not in (None,0):
            pilot=positive(data["pilot_diameter_mm"],"Pilot hole")
            if tool.family!="drill":raise ValueError("A pilot hole is for twist drills")
            if pilot>=tool.diameter_mm:raise ValueError(f"The pilot hole must be smaller than this {tool.diameter_mm:g} mm drill")
        # No feed per revolution on the operation: the drill feed table supplies one.
        raw_feed=data.get("drill_feed_per_rev_mm")
        drill_feed=None if raw_feed in (None,0) else positive(raw_feed,"Maximum drill feed per revolution")
        try:
            table_feed=generic_drill_feed(tool,material.name)
        except MissingDrillFeed:
            table_feed=None
        if drill_feed is None:
            if table_feed is None:
                raise ValueError("Enter a maximum feed per revolution: "+("the drill feed table covers twist drills, not spot drills."
                                 if tool.family=="spot_drill" else f"the drill feed table has no {tool.tool_material.upper()} drill feed for {material.name}."))
            drill_feed=table_feed.feed_per_rev_mm.maximum
            drill_feed_source="the drill table's"
            warnings.append(f"The operation has no feed per revolution, so the feed comes from {table_feed.text()}.")
        elif table_feed is not None and drill_feed>table_feed.feed_per_rev_mm.maximum*1.1:
            warnings.append(f"The operation's {drill_feed:.3f} mm/rev is above {table_feed.text()}; "
                            "check it against the drill maker's feed.")
    doc, woc=_default_envelope(tool,envelope_profile)
    doc=Range(min(doc.minimum,doc_cap),min(doc.maximum,doc_cap) if drilling else doc_cap)
    if facing:doc=Range(min(.1,doc_cap),doc_cap if indexable_facing else min(doc.maximum,doc_cap))
    if data["strategy"]=="bore":
        if op_context.get("multiple_passes") or op_context.get("finishing_passes"):raise ValueError("Bore with multiple radial passes needs engagement analysis; disable it or keep its existing cutting data")
        if op_context.get("compensation_type","computer")!="computer":raise ValueError("Bore feed conversion requires computer compensation")
        stock=float(op_context.get("radial_stock_mm",0))
        if not math.isfinite(stock) or stock<0:raise ValueError("Bore radial stock must be finite and nonnegative")
        hole=positive(op_context.get("hole_diameter_mm",0),"Bore diameter")-2*stock
        if hole<=tool.diameter_mm:raise ValueError("Bore diameter must exceed cutter diameter")
        doc=Range(min(.05,doc_cap),doc_cap)
        warnings.append("Bore uses a full-width load estimate and the smallest selected cylinder minus radial stock for conservative circular-feed conversion; selected pitch is the Z advance per revolution. Circular feed uses XY center-path conversion; helix engagement and bore stock are not measured.")
    woc=Range(min(woc.minimum,woc_cap),min(woc.maximum,woc_cap) if drilling else woc_cap)
    engagement=data.get("operation_engagement")
    radial_request=data.get("adaptive_radial_policy")
    if radial_request is not None and radial_request not in ("depth_first","preserve"):
        raise ValueError("adaptive_radial_policy must be depth_first or preserve")
    preserved_adaptive_radial=(data["strategy"] in {"adaptive","adaptive2d"}
        and (bool(engagement) and strategy.resolved_deflection_policy=="report" or radial_request is not None))
    adaptive_engagement=None
    adaptive_plan=None
    if preserved_adaptive_radial:
        # Peak engagement is a modeled load, not the nominal optimalLoad command.
        # Depth may increase, while the native radial controls stay unchanged.
        raw_nominal=engagement["woc_mm"] if engagement else op_context.get("nominal_load_mm")
        if raw_nominal is None:
            raise ValueError("Adaptive engagement needs the native optimalLoad and maximumLoad controls")
        nominal_woc=positive(raw_nominal,"Operation optimal load")
        peak=op_context.get("maximum_load_mm")
        if isinstance(peak,bool) or not isinstance(peak,(int,float)) or not math.isfinite(peak) or peak<nominal_woc:
            raise ValueError("Adaptive radial preservation requires a finite positive maximumLoad peak at least as large as optimalLoad; read the operation again")
        if engagement:
            doc_value,woc_value,detail=operation_stepdown_and_woc(engagement,op_context)
            doc=Range(min(doc_value,doc_cap),doc_cap)
        else:
            woc_value,detail=peak," (no prior positive stepdown)"
        radial_policy=data.get("adaptive_radial_policy")
        if radial_policy is None:radial_policy="preserve"
        if radial_policy=="preserve" and woc_cap+1e-9<woc_value:
            raise ValueError(f"The operation's peak engagement ({woc_value:g} mm) exceeds Max WOC ({woc_cap:g} mm); reduce optimal load and load deviation in Fusion before recalculating")
        adaptive_plan=plan_adaptive_engagement(policy=radial_policy,cutter_diameter_mm=tool.diameter_mm,
            source_nominal_woc_mm=nominal_woc,source_peak_woc_mm=woc_value,max_woc_mm=woc_cap)
        woc=adaptive_plan.peak_woc_mm
        if (radial_policy=="depth_first" and engagement and engagement["doc_mm"]>=doc_cap-1e-9
                and nominal_woc<=.25*tool.diameter_mm and woc_value<=woc.maximum):
            # Once the desired deep/light plan is installed, retain its radial
            # point instead of re-optimizing a successively shrinking envelope.
            woc=Range.fixed(woc_value)
        if radial_policy=="preserve":
            warnings.append("Radial engagement comes from the operation"+detail+"; depth targets Max stepdown before shallower trials. Roughing keeps the tool below breakage and its deflection "
                            f"within {strategy.resolved_deflection_scale*deflection_intensity_scale(aggression):.3g}x the tool's limit.")
        else:
            warnings.append("Deeper adaptive cuts may reduce nominal engagement and its load deviation together. The original deviation ratio and all depth/load bounds are retained; actual transient engagement is not measured.")
    elif data["strategy"] in {"adaptive","adaptive2d"}:
        # Without operation values, keep the search inside 5-25% of diameter so
        # a binding limit cannot turn adaptive clearing into a slot or a skim.
        band_low,band_high=.05*tool.diameter_mm,.25*tool.diameter_mm
        woc=Range(min(band_low,woc_cap),min(band_high,woc_cap))
    circular_plan=None
    if data["strategy"]=="contour2d":
        woc=Range.fixed(woc_cap)
        if finish_only_contour:
            circular_plan=internal_finish_plan(op_context.get("contour_geometry"),
                cutter_diameter_mm=tool.diameter_mm,radial_stock_mm=woc_cap)
            if circular_plan is not None:
                woc=Range.fixed(circular_plan.effective_woc_mm)
        if not op_context.get("roughing_passes"):
            warnings.append(f"Contour load assumes {woc_cap:g} mm of incoming radial finish stock, not the outgoing Stock to Leave setting. This is not a geometry measurement; radial-pass controls are unchanged.")
    min_doc=None
    if not drilling and data.get("min_doc_mm") is not None:
        min_doc=positive(data["min_doc_mm"],"Minimum stepdown")
        if min_doc>doc.maximum:
            raise ValueError(f"Minimum stepdown ({min_doc:g} mm) exceeds the available maximum stepdown ({doc.maximum:g} mm)")
        # An explicit floor replaces the automatic one. Fixed operation
        # engagement stays fixed; a conflicting floor is rejected above.
        doc=Range(min_doc,doc.maximum)
        warnings.append(f"Minimum calculated stepdown is {min_doc:g} mm; lighter-stepdown fallback is disabled. Fusion may still use a smaller final or evenly divided depth pass.")
    # The slider expands the chipload and available-load budget within profile limits.
    budget=0.5+0.5*aggression/100
    machine=replace(machine,power_scale=machine.power_scale*budget,torque_scale=machine.torque_scale*budget)
    # It also moves the deflection allowance: 0.75x at Light, unchanged at 50, 1.25x at Heavy.
    max_deflection=tool.max_deflection_mm*strategy.resolved_deflection_scale*deflection_intensity_scale(aggression)
    rpm_cap=data.get("rpm_cap")
    if rpm_cap is not None:rpm_cap=positive(rpm_cap,"Maximum RPM")
    raw=data.get("surface_speed_m_min")
    explicit=None
    slowed=None
    if raw is not None:
        explicit=Range(positive(raw.get("minimum"),"Minimum cutting speed"),positive(raw.get("maximum"),"Maximum cutting speed"))
    if facing or drilling:
        if drilling:
            speed_resolution=drill_surface_speed(machine,tool,material,strategy,explicit,rpm_cap)
        else:
            speed_resolution=resolve_automatic_surface_speed(machine,tool,material,strategy,surface_speed=explicit,rpm_cap=rpm_cap)
        surface=speed_resolution.surface_speed_m_min
        warnings.extend(speed_resolution.warnings)
        if indexable_facing:
            chip=facing_limits.chipload_mm
        elif facing:
            face_chip=positive(data.get("face_feed_per_tooth_mm",0),"Maximum face feed per tooth")
            chip=Range(face_chip*.5,face_chip*budget)
        else:
            # The feed may drop below half the operation's feed per rev, down to a
            # chip of MIN_DRILL_CHIP_PER_LIP_MM per lip, so a drill that is heavy
            # for the spindle slows its feed before it fails on torque.
            chip=Range(min(drill_feed*.5,drill_feed_floor(tool)),drill_feed*budget)
        if drilling and data.get("hole_depth_mm") is not None:
            from .native_calculations import deep_hole_derating
            derating=deep_hole_derating(positive(data["hole_depth_mm"],"Hole depth"),tool.diameter_mm)
            if derating.feed_scale<1 or derating.surface_speed_scale<1:
                if explicit is None:
                    surface=Range(surface.minimum*derating.surface_speed_scale,surface.maximum*derating.surface_speed_scale)
                chip=Range(chip.minimum*derating.feed_scale,chip.maximum*derating.feed_scale)
                warnings.append(f"Hole depth {derating.depth_to_diameter:.1f}xD: speed x{derating.surface_speed_scale:.2f} (automatic speed only), feed/rev x{derating.feed_scale:.2f}; use a peck cycle."
                                +(" Depth exceeds the 6xD table." if derating.beyond_table else ""))
        warnings.append("RPM is calculated from applicable cutting-speed bounds and machine limits; the operation's previous RPM is not a calculation input.")
    else:
        defaults=resolve_defaults(machine,tool,material,strategy)
        chip=defaults["chipload"].final_range
        chip=Range(chip.minimum,chip.minimum+(chip.maximum-chip.minimum)*aggression/100)
        speed_machine=replace(machine,max_rpm=min(machine.max_rpm,rpm_cap)) if rpm_cap is not None else machine
        surface=explicit if explicit is not None else _machine_limited_surface_speed(tool,speed_machine,material,strategy)
        if explicit is None:
            slowed=_slowed_surface_speed(tool,speed_machine,material,strategy)
    facing_context=op_context.get("facing") or {}
    facing_selection=None
    use_facing_plan=(facing and facing_context.get("cut_depth_mm") is not None
                     and facing_context.get("raster") is not None)
    if use_facing_plan:
        # The former broad facing floor prevented deep/light alternatives.
        # Only the automatic width floor changes; user maxima remain hard caps.
        woc=Range(min(.02*tool.diameter_mm,woc_cap),woc_cap)
    prefer_depth=data["strategy"]=="contour2d" or preserved_adaptive_radial
    def solve(stage_doc,stage_woc,stage_surface):
        kwargs=dict(doc_mm=stage_doc,woc_mm=stage_woc,surface_speed=stage_surface,chipload=chip,
                    rpm_cap=rpm_cap,seed=0,restarts=16,radial_chip_thinning=mode.radial_chip_thinning,
                    pilot_diameter_mm=pilot,max_deflection_mm=max_deflection)
        if use_facing_plan:
            def face_trial(depth,width):
                return calculate(machine,tool,material,strategy,**{**kwargs,"doc_mm":depth,"woc_mm":width})
            raster_data=facing_context.get("raster")
            raster=FacingRaster(**raster_data) if raster_data else None
            return calculate_facing_preferred(face_trial,doc_mm=stage_doc,woc_mm=stage_woc,
                total_depth_mm=positive(facing_context["cut_depth_mm"],"Facing removal depth"),raster=raster)
        if prefer_depth:return calculate_depth_preferred(machine,tool,material,strategy,**kwargs)
        return calculate(machine,tool,material,strategy,**kwargs),None
    outcome,depth_preference=solve(doc,woc,surface)
    if outcome.result is None and not drilling and not facing:
        # Only when the normal envelope has no valid cut, relax floors in stages:
        # stepdown first (keeping engagement), then engagement. The search
        # maximizes removal rate, so relaxed floors must never apply to cuts the
        # normal envelope can handle, or engagement collapses to the floor.
        # A spindle that cannot reach catalog speed is pinned at its top RPM;
        # only when every stage fails there may it slow to its peak-torque RPM.
        light_doc=doc if doc.is_fixed or min_doc is not None else Range(min(doc.minimum,max(.1,.05*tool.diameter_mm)),doc.maximum)
        light_woc=woc if woc.is_fixed else Range(min(woc.minimum,max(.02,.02*tool.diameter_mm)),woc.maximum)
        stages=[(light_doc,woc,"stepdown"),(light_doc,light_woc,"stepdown and engagement")]
        attempts=[(stage_doc,stage_woc,what,surface) for stage_doc,stage_woc,what in stages if (stage_doc,stage_woc)!=(doc,woc)]
        if slowed is not None:
            attempts+=[(doc,woc,None,slowed)]+[(stage_doc,stage_woc,what,slowed) for stage_doc,stage_woc,what,_ in attempts]
        for stage_doc,stage_woc,what,stage_surface in attempts:
            light,light_depth=solve(stage_doc,stage_woc,stage_surface)
            if light.result is not None:
                if what is not None:
                    warnings.append(f"No cut fits the normal envelope (stepdown >= {doc.minimum:.2f} mm, engagement >= {woc.minimum:.2f} mm) "
                                    f"within the {outcome.request.constraints.max_deflection_mm:.3f} mm deflection limit; lighter {what} fallback. "
                                    "Consider a shorter or stiffer tool, or a larger roughing deflection allowance.")
                if slowed is not None and stage_surface is slowed:
                    warnings.append(slowed_speed_warning(slowed,tool,speed_machine))
                outcome=light
                depth_preference=light_depth
                break
    if outcome.result is None:
        message=outcome.error or "No valid cut within these limits"
        best=outcome.best_attempt
        if drilling and best is not None and "torque_max" in best.violations:
            raise ValueError(_drill_torque_message(outcome.request.machine,tool,best,chip,budget,aggression,pilot))
        fixed_engagement=bool(doc.is_fixed and woc.is_fixed and engagement)
        if best is not None and "deflection_max" in best.violations:
            message=_deflection_message(tool,best,outcome.request.constraints,fixed_engagement,aggression)
        elif best is not None and fixed_engagement:
            message+=". The operation's stepdown and optimal load are kept as set; reduce them in the operation if this persists."
        if min_doc is not None:
            message+=f" The requested minimum stepdown of {min_doc:g} mm was kept; lower it or reduce the engagement if appropriate."
        raise ValueError(message)
    result=outcome.result
    if use_facing_plan:
        facing_selection=depth_preference
        depth_preference=None
    if adaptive_plan is not None:
        adaptive_engagement=adaptive_plan.selected(result.woc_mm)
    if depth_preference:
        depth_preference["depth_basis"]="command_stepdown_upper_bound"
        depth_preference["effective_pass_depth_may_be_smaller"]=True
    if depth_preference and depth_preference["selected_source"]!="maximum_depth":
        warnings.append(f"No valid cut was found at the requested {depth_preference['target_mm']:g} mm maximum depth; selected {result.doc_mm:g} mm from bounded shallower trials. A globally deepest cut is not proven.")
    warnings.extend(w for w in outcome.warnings if w not in warnings)
    mode_diagnostics=mode.as_dict()
    if facing_selection:mode_diagnostics["objective"]=facing_selection["policy"]
    elif depth_preference:mode_diagnostics["objective"]="prefer_deepest_tested_then_mrr"
    mode_diagnostics["radial_chip_thinning_enabled"]=result.feed_diagnostics.radial_chip_thinning_enabled
    if mode.requested=="finishing":
        warnings.append("Finishing selects reduced-chipload cutting data; surface finish, tolerance and remaining stock are not modeled.")
    if mode.requested=="hsm":
        warnings.append("HSM uses the adaptive cutting-data profile; constant engagement and transient loads are not verified.")
    if mode.radial_chip_thinning is True:
        warnings.append("Engine radial chip thinning uses declared engagement; disable it if CAM already corrects feed.")
    feed_diagnostics=result.feed_diagnostics
    if (mode.radial_chip_thinning is None and not strategy.adaptive and feed_diagnostics.radial_chip_thinning_enabled
            and feed_diagnostics.radial_feed_multiplier>1+1e-9):
        # Finishing thins the chip by default; adaptive toolpaths always have.
        warnings.append(f"Feed is raised {feed_diagnostics.radial_feed_multiplier:.2f}x for radial chip thinning, so each tooth "
                        f"still takes a {result.chipload_mm:.3f} mm chip at {result.woc_mm:.2f} mm engagement. "
                        "Inside corners engage more of the cutter: turn on the operation's feed optimization for inner corners, "
                        "and watch the first pass. Set Chip thinning to Handled in CAM if CAM already corrects the feed.")
    preset=_fusion_preset(tool,material.name,strategy_name,result)
    # Keep full precision until display.
    preset.update(spindle_speed_rpm=result.rpm,cutting_feedrate_mm_min=result.feed_mm_min,
                  plunge_feedrate_mm_min=result.plunge_mm_min,ramp_feedrate_mm_min=result.plunge_mm_min,
                  doc_mm=result.doc_mm,woc_mm=result.woc_mm,
                  lead_in_feedrate_mm_min=result.feed_mm_min*.6,lead_out_feedrate_mm_min=result.feed_mm_min*.6)
    if drilling:
        preset["plunge_feedrate_mm_min"]=result.feed_mm_min
        preset["feed_per_revolution_mm"]=result.feed_mm_min/result.rpm
        warnings.append(f"Drill feed/rev is bounded by {drill_feed_source} {drill_feed:.3f} mm/rev; RPM comes from cutting-speed data. "
                        "Cycle, peck depth and hole depth stay unchanged.")
        if preset["feed_per_revolution_mm"]<drill_feed*.5-1e-9:
            warnings.append(f"Drill feed {preset['feed_per_revolution_mm']:.3f} mm/rev is below half {drill_feed_source} {drill_feed:.3f} mm/rev, "
                            f"{slowed_feed_reason(result)}. Each lip still takes at least a {MIN_DRILL_CHIP_PER_LIP_MM:g} mm chip.")
    if data["strategy"]=="bore":
        factor=(hole-tool.diameter_mm)/hole
        preset["circular_feed_factor"]=factor
        preset["cut_contour_diameter_mm"]=hole
        preset["cutting_feedrate_mm_min"]*=factor
        preset["ramp_feedrate_mm_min"]=min(preset["ramp_feedrate_mm_min"],preset["cutting_feedrate_mm_min"])
        preset["lead_in_feedrate_mm_min"]=preset["cutting_feedrate_mm_min"]*.6
        preset["lead_out_feedrate_mm_min"]=preset["cutting_feedrate_mm_min"]*.6
    circular_diagnostics=None
    if circular_plan is not None:
        circular_diagnostics=circular_plan.feed(result.feed_mm_min,machine.max_feed_mm_min)
        preset["cutting_feedrate_mm_min"]=circular_diagnostics["tool_center_feed_mm_min"]
        preset["lead_in_feedrate_mm_min"]=preset["cutting_feedrate_mm_min"]*.6
        preset["lead_out_feedrate_mm_min"]=preset["cutting_feedrate_mm_min"]*.6
        # This control declares incoming radial stock; the load model uses the
        # larger circular equivalent, not a new radial-pass command.
        preset["woc_mm"]=circular_plan.radial_stock_mm
        warnings.append("Internal finishing uses the selected circle and its equivalent radial engagement, then converts peripheral feed to tool-center feed. Incoming stock is assumed; linear-equivalent load/MRR estimates are conservative, not measured toolpath loads.")
    # Entry uses its own full-width chipload reference at the operation RPM.
    # Do not copy chip-thinned adaptive cutting feed into the ramp phase.
    ramp_context=op_context.get("ramp")
    ramp_diagnostics=None
    if data["strategy"] in {"adaptive", "adaptive2d"} or ramp_context is not None:
        slotting=load_strategy_profile("slotting")
        slot_defaults=resolve_defaults(machine,tool,material,slotting)["chipload"] if tool.family in {"flat_endmill", "single_flute_endmill"} else None
        slot_chip=slot_defaults.final_range if slot_defaults else None
        ramp_chip_scale=1.5 if material.name.lower()=="aluminum" else 1.0
        base_slot_fz=(slot_chip.minimum+(slot_chip.maximum-slot_chip.minimum)*aggression/100) if slot_chip else None
        requested_slot_fz=base_slot_fz*ramp_chip_scale if base_slot_fz else None
        slot_fz=min(requested_slot_fz,slot_defaults.exact_override.maximum) if slot_defaults and slot_defaults.exact_override else requested_slot_fz
        reference_chip_ceiling=slot_fz
        ramp_diagnostics=adaptive_ramp_feed(
            context=ramp_context,operation=data["strategy"],cutter_family=tool.family,
            cutter_diameter_mm=tool.diameter_mm,
            slotting_feed_mm_min=result.rpm*tool.flutes*slot_fz if slot_fz else result.feed_mm_min,
            axial_feed_ceiling_mm_min=result.plunge_mm_min,
            machine_feed_ceiling_mm_min=machine.max_feed_mm_min)
        slot_reference=None
        if ramp_diagnostics["status"]=="estimated":
            pitch=ramp_diagnostics["pitch_ceiling_mm_per_orbit"]
            slot_range=Range(slot_chip.minimum,slot_fz)
            reference=calculate(machine,tool,material,slotting,
                                doc_mm=Range.fixed(pitch),woc_mm=Range.fixed(tool.diameter_mm),
                                surface_speed=Range.fixed(result.surface_speed_m_min),
                                chipload=slot_range,rpm_cap=rpm_cap,seed=0,restarts=16,
                                radial_chip_thinning=False)
            slot_reference=reference.result
            ramp_diagnostics=adaptive_ramp_feed(
                context=ramp_context,operation=data["strategy"],cutter_family=tool.family,
                cutter_diameter_mm=tool.diameter_mm,
                slotting_feed_mm_min=slot_reference.feed_mm_min if slot_reference else result.feed_mm_min,
                axial_feed_ceiling_mm_min=result.plunge_mm_min,
                machine_feed_ceiling_mm_min=machine.max_feed_mm_min,
                slotting_reference_valid=slot_reference is not None)
            ramp_diagnostics["slotting_reference_doc_mm"]=pitch
            ramp_diagnostics["slotting_reference_woc_mm"]=tool.diameter_mm
            ramp_diagnostics["slotting_reference_load_model"]=slot_reference.as_dict() if slot_reference else None
            ramp_diagnostics["slotting_reference_error"]=reference.error
            if slot_reference:
                slot_fz=slot_reference.chipload_mm
        ramp_diagnostics["slotting_chipload_mm"]=slot_fz
        ramp_diagnostics["reference_chipload_base_mm"]=base_slot_fz
        ramp_diagnostics["reference_chipload_requested_mm"]=requested_slot_fz
        ramp_diagnostics["reference_chipload_ceiling_mm"]=reference_chip_ceiling
        ramp_diagnostics["selected_chipload_to_base_ratio"]=slot_reference.chipload_mm/base_slot_fz if slot_reference and base_slot_fz else None
        ramp_diagnostics["reference_chipload_applied_mm"]=slot_reference.chipload_mm if slot_reference else None
        ramp_diagnostics["reference_chipload_policy_scale"]=ramp_chip_scale
        ramp_diagnostics["reference_policy"]="aluminum_150_percent_operator_feedback" if ramp_chip_scale!=1 else "reduced_slotting_profile"
        ramp_diagnostics["reference_rpm"]=result.rpm
        ramp_value=ramp_diagnostics["path_feed_mm_min"]
        if ramp_value is None:
            preset.pop("ramp_feedrate_mm_min",None)
        else:
            preset["ramp_feedrate_mm_min"]=ramp_value
        if ramp_diagnostics["status"]=="estimated":
            warnings.append("Ramp uses a load-checked full-width reference at cutting RPM, corrected for configured minimum helix diameter. Aluminum reference chipload requests a 1.5x ceiling over the reduced slotting profile, informed by the reported healthy 150% trial; this is a policy choice, not tool-maker certification. Center-cutting capability, generated geometry and bottom-edge loads remain unverified; axial ceiling uses the plunge heuristic." if ramp_chip_scale!=1 else "Ramp is a generic shallow-entry estimate from the reduced full-width slotting profile at cutting RPM, corrected for configured minimum helix diameter. Reference load is checked at configured pitch per orbit; center-cutting capability, generated geometry and bottom-edge loads are unverified; axial ceiling uses the plunge heuristic.")
        elif ramp_diagnostics["reason"] not in RAMP_SILENT_REASONS:
            # Only a ramp the operation actually has gets a note, in words rather than the internal code.
            kept="kept at its current value" if ramp_diagnostics["path_feed_mm_min"] is not None else "left unset"
            warnings.append("Ramp feed "+kept+": "+RAMP_REASON_TEXT.get(ramp_diagnostics["reason"],"ramp entry is not modeled")+".")
    if tool.family=="face_mill":warnings.append("Face-mill load estimate uses the existing generic cutter model; insert geometry is not modeled.")
    payload={"ok":True,"preset":preset,"result":result.as_dict(),"feed_reference":("tool_center_xy" if data["strategy"]=="bore" else "linear"),"machine":asdict(machine),"sources":sources,"calculation_mode":mode_diagnostics,"ramp_feed":ramp_diagnostics,"speed_resolution":speed_resolution.as_dict() if speed_resolution else None,"facing_limits":facing_limits.as_dict() if facing_limits else None,"tool_values":tool_values,"warnings":warnings}
    payload["stepdown_limits"]={"requested_max_mm":data.get("max_doc_mm"),"profile_max_mm":requested_doc_cap,
                               "flute_length_mm":tool.flute_length_mm,"stickout_mm":tool.stickout_mm,
                               "effective_max_mm":doc_cap,"limited_by_tool":doc_cap<requested_doc_cap}
    if depth_preference:payload["depth_preference"]=depth_preference
    if facing_selection:payload["facing_selection"]=facing_selection
    if circular_diagnostics:
        payload["circular_feed"]=circular_diagnostics
        payload["feed_reference"]="tool_center_xy"
    if adaptive_engagement:payload["adaptive_engagement"]=adaptive_engagement
    return apply_plunge_policy(data,payload)

# No ramp on this operation, or none Chipwise models: nothing to tell the user.
RAMP_SILENT_REASONS={"unsupported_operation_entry","entry_disabled_or_unknown"}
RAMP_REASON_TEXT={
    "unsupported_entry_geometry_or_feed_reference":"only helical entry is modeled",
    "unsupported_generic_entry_tool":"only flat end mills are modeled for ramping",
    "requires_shallow_nominal_angle_in_0_to_3_degrees":"ramp angle is above 3 degrees",
    "requires_positive_ordered_center_diameter_bounds":"helix diameters are not set",
    "requires_known_nonnegative_taper_angle":"taper angle is not known",
    "invalid_maximum_ramp_stepdown":"ramp stepdown is invalid",
    "no_valid_full_width_slotting_reference_at_entry_pitch":"no safe slotting reference at the ramp pitch",
    "incompatible_nominal_and_taper_angles":"ramp and taper angles do not fit together",
    "invalid_configured_pitch_envelope":"configured ramp pitch limits are invalid",
    "invalid_configured_axial_angle_envelope":"configured ramp angle limits are invalid",
}

def main():
    try: result=calculate_operation(json.load(sys.stdin))
    except Exception as e:result={"ok":False,"error":str(e),**getattr(e,"payload",{})}
    print(json.dumps(result,allow_nan=False))
    return 0 if result["ok"] else 1

if __name__=="__main__":raise SystemExit(main())

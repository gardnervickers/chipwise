"""Typed CAM capability discovery, independent of strategy names and localized titles."""
import importlib.util, math, sys
from pathlib import Path

def _load_tool_types():
    """The engine's table of Fusion tool types, loaded by path like the add-in's other shared modules."""
    name="_mymill_fusion_tool_types"
    spec=importlib.util.spec_from_file_location(name,Path(__file__).resolve().parents[2]/"mymill_feeds/fusion_tool_types.py")
    module=importlib.util.module_from_spec(spec);sys.modules[name]=module;spec.loader.exec_module(module)
    return module

tool_types=_load_tool_types()
palette_family=tool_types.palette_family

DERIVED_FEEDS={"tool_feedPerTooth","tool_feedPerRevolution"}

def available(p):
    return bool(p and p.get("enabled") and p.get("editable") and not p.get("deprecated"))


def _source_mm(parameter):
    """A reported native length, including a disabled control's placeholder.

    This is the parameter value, not measured material engagement. A zero can
    legitimately occur before a multiple-depth mode has been enabled.
    """
    if not parameter or type(parameter.get("unit_type")) is not int or parameter["unit_type"] != 1:
        return None
    value = parameter.get("value")
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        return None
    return float(value) * 10.0


def _profile_axis(role, parameter=None, enable_updates=None):
    return {"role": role, "parameter": parameter["name"] if parameter else None,
            "enable_updates": dict(enable_updates or {}), "source_mm": _source_mm(parameter)}


def _visible_writable(parameter):
    return available(parameter) and parameter.get("visible", True)


def _enable_update(parameters, name, target):
    flag = parameters.get(name)
    if (_visible_writable(flag) and type(flag.get("value")) is bool
            and flag["value"] is not target):
        return {name: "true" if target else "false"}
    return None


def _ordinary_command(parameters, names, activations=()):
    # Exact names and length units keep entry pitch, cusp heights, counts and
    # feature dimensions out of the ordinary depth/width optimization contract.
    for name in names:
        parameter = parameters.get(name)
        if _source_mm(parameter) is not None and _visible_writable(parameter):
            return _profile_axis("command", parameter)
    for parameter_name, flag_name, target in activations:
        parameter = parameters.get(parameter_name)
        update = _enable_update(parameters, flag_name, target)
        if _source_mm(parameter) is not None and not parameter.get("deprecated") and update:
            return _profile_axis("command", parameter, update)
    return None


def profile_controls(strategy, category, parameters, tool):
    """Describe native pass controls separately from declared load assumptions.

    Enable updates are a possible native write plan, not writes performed here.
    The Apply owner must enable the mode before setting its associated length
    and verify/roll back both. Adding radial passes is exposed only as potential
    metadata; selecting a suggested profile never enables those passes.
    """
    ps = {p["name"]: p for p in parameters}
    if not category.get("isMillingStrategy"):
        reason = ("Hole machining has no directly editable cutting controls in this context."
                  if strategy == "hole_machining" else
                  "Drilling cycle geometry is retained; ordinary milling depth and width do not apply."
                  if category.get("isDrillingStrategy") else
                  "This process retains its existing typed controls; ordinary milling depth and width do not apply."
                  if category.get("isTurningStrategy") or category.get("isCuttingStrategy") else
                  "This is a non-cutting, planning or unavailable operation without ordinary milling controls.")
        return {"doc": _profile_axis("none"), "woc": _profile_axis("none"), "reason": reason}

    tool_type = tool_types.normalized_type(tool.get("type"))
    chamfer_contact = (strategy in {"chamfer", "chamfer2d", "deburr"}
                       or tool_type in {"chamfer mill", "engrave/chamfer mill", "chamfer_mill"})
    if strategy == "bore":
        pitch = ps.get("threadPitch")
        update = _enable_update(ps, "useAngle", False)
        depth = (_profile_axis("helix_pitch", pitch, update)
                 if (_source_mm(pitch) is not None and not pitch.get("deprecated")
                     and (_visible_writable(pitch) or update)) else _profile_axis("none"))
    elif strategy == "thread":
        depth = _profile_axis("none")  # Thread pitch defines the feature.
    elif chamfer_contact:
        depth = _profile_axis("assumption")  # Declared cutter contact height.
    else:
        depth_names = ("maximumStepdown", "stepdown") if category.get("isRotaryStrategy") else ("maximumStepdown",)
        depth = _ordinary_command(ps, depth_names, (
            ("maximumStepdown", "doMultipleDepths", True),
        )) or _profile_axis("assumption")

    width = _ordinary_command(ps, ("optimalLoad", "maximumStepover", "stepover"), (
        ("maximumStepover", "setStepover", True),
    )) or _profile_axis("assumption")
    if width["role"] == "assumption":
        radial_modes = (("maximumStepover", "doRoughingPasses", True),
                        ("stepover", "doMultiplePasses", True))
        potential = _ordinary_command(ps, (), radial_modes)
        if potential:
            width["available_with_radial_passes"] = potential

    reason = ("Bore depth is helix advance per revolution, not an ordinary milling stepdown."
              if strategy == "bore" else
              "Chamfer contact height is declared; feature width and tip offset are retained."
              if chamfer_contact else
              "Thread pitch is retained as feature geometry."
              if strategy == "thread" else
              "Uncommanded depth or width remains a declared profile assumption.")
    return {"doc": depth, "woc": width, "reason": reason}


def discover(strategy, category, parameters, tool):
    ps={p["name"]:p for p in parameters}
    machining=any(category.get(k) for k in ("isMillingStrategy","isTurningStrategy","isDrillingStrategy","isCuttingStrategy"))
    tool_type=tool_types.normalized_type(tool.get("type"))
    machining=machining and not any(t in tool_type for t in ("probe","extrud","depos"))
    feeds=[];passes=[]
    for p in parameters:
        n=p["name"];v=p.get("value")
        if not isinstance(v,(int,float)) or isinstance(v,bool) or not math.isfinite(v):continue
        if available(p) and n.startswith("tool_feed") and n not in DERIVED_FEEDS and p.get("unit_type") in (1,3):
            feeds.append({**p,"display_value":v*10 if p["unit_type"]==1 else v,"unit":"mm/rev" if p["unit_type"]==1 else "mm/min"})
        lower=n.lower()
        # Pitch, angles, scallop heights, counts, minimums, and tool defaults are geometry, not cut increments.
        if n.startswith(("tool_","auto_")) or any(t in lower for t in ("pitch","angle","cusp","radius","count","number","minimum","allowance","weight","jobline")):continue
        is_pass=any(t in lower for t in ("stepdown","stepover","optimalload","depthofcut"))
        if available(p) and p.get("visible",True) and p.get("unit_type")==1 and is_pass and v>0:
            passes.append({**p,"display_value":v*10,"unit":"mm"})
    css=bool(ps.get("tool_useConstantSurfaceSpeed",{}).get("value"))
    speed=ps.get("tool_maximumSpindleSpeed" if css else "tool_spindleSpeed")
    speed=speed if available(speed) else None
    synchronized=(tool_type in tool_types.TAP_TYPES or "tapping" in str(ps.get("cycleType",{}).get("value","")).lower() or category.get("isTurningStrategy") and "thread" in strategy.lower())
    pitch=next((p["value"]*10 for n,p in ps.items() if n in ("pitch","threadPitch") and p.get("enabled") and p.get("unit_type")==1 and isinstance(p.get("value"),(int,float)) and p["value"]>0),None)
    model_profile=None;depth=ps.get("maximumStepdown");width=ps.get("optimalLoad") or ps.get("maximumStepover")
    if category.get("isMillingStrategy") and not category.get("isFinishingStrategy") and palette_family(tool) in tool_types.END_MILL_FAMILIES and available(depth) and available(width):
        model_profile="adaptive_roughing" if width["name"]=="optimalLoad" else "slotting"
    return {"model_profile":model_profile,"depth_parameter":depth["name"] if depth else None,"width_parameter":width["name"] if width else None,"pitch_mm":pitch,"supported":bool(machining and (feeds or speed)),"mode":"baseline","feeds":feeds,"passes":passes,"speed":speed,"css":css,"synchronized":bool(synchronized),"category":category,"reason":"No editable cutting-data controls" if not (feeds or speed) else "This operation is not a machining strategy" if not machining else "","profile_controls":profile_controls(strategy,category,parameters,tool)}

def baseline_updates(capabilities, values):
    allowed={p["name"] for p in capabilities["feeds"]+capabilities["passes"]}
    if capabilities.get("speed"):allowed.add(capabilities["speed"]["name"])
    updates=values["parameter_updates"]
    if set(updates)-allowed:raise ValueError("Calculated result contains controls outside the operation capability contract")
    return dict(updates)


def tool_mode_family(tool):
    """The palette's family for canonical Fusion JSON before a worker calculation."""
    return palette_family(tool) or "unsupported"

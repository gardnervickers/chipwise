"""Typed CAM capability discovery, independent of strategy names and localized titles."""
import math

DERIVED_FEEDS={"tool_feedPerTooth","tool_feedPerRevolution"}

def available(p):
    return bool(p and p.get("enabled") and p.get("editable") and not p.get("deprecated"))

def discover(strategy, category, parameters, tool):
    ps={p["name"]:p for p in parameters}
    machining=any(category.get(k) for k in ("isMillingStrategy","isTurningStrategy","isDrillingStrategy","isCuttingStrategy"))
    tool_type=tool.get("type","").lower()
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
    synchronized=("tap" in tool_type or "tapping" in str(ps.get("cycleType",{}).get("value","")).lower() or category.get("isTurningStrategy") and "thread" in strategy.lower())
    pitch=next((p["value"]*10 for n,p in ps.items() if n in ("pitch","threadPitch") and p.get("enabled") and p.get("unit_type")==1 and isinstance(p.get("value"),(int,float)) and p["value"]>0),None)
    model_profile=None;depth=ps.get("maximumStepdown");width=ps.get("optimalLoad") or ps.get("maximumStepover")
    if category.get("isMillingStrategy") and not category.get("isFinishingStrategy") and tool_type in {"flat end mill","bull nose end mill"} and available(depth) and available(width):
        model_profile="adaptive_roughing" if width["name"]=="optimalLoad" else "slotting"
    return {"model_profile":model_profile,"depth_parameter":depth["name"] if depth else None,"width_parameter":width["name"] if width else None,"pitch_mm":pitch,"supported":bool(machining and (feeds or speed)),"mode":"baseline","feeds":feeds,"passes":passes,"speed":speed,"css":css,"synchronized":bool(synchronized),"category":category,"reason":"No editable cutting-data controls" if not (feeds or speed) else "This operation is not a machining strategy" if not machining else ""}

def baseline_updates(capabilities, values):
    allowed={p["name"] for p in capabilities["feeds"]+capabilities["passes"]}
    if capabilities.get("speed"):allowed.add(capabilities["speed"]["name"])
    updates=values["parameter_updates"]
    if set(updates)-allowed:raise ValueError("Calculated result contains controls outside the operation capability contract")
    return dict(updates)


def tool_mode_family(tool):
    """Conservative family for canonical Fusion JSON before a worker calculation."""
    kind=tool.get("type", "").lower()
    geometry=tool.get("geometry") or {}
    if kind not in {"flat end mill", "bull nose end mill"}:return "unsupported"
    if kind=="bull nose end mill" or float(geometry.get("RE") or 0)>0:return "bullnose_endmill"
    return "single_flute_endmill" if geometry.get("NOF")==1 else "flat_endmill"

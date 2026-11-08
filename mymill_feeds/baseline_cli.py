"""Machine-bounded tuning of explicit operation data, without an invented load model."""
import math
from dataclasses import asdict,replace
from .fusion_tool_types import TAP_TYPES, normalized_type
from .profiles import load_machine_profile

def positive(value,label):
    value=float(value)
    if not math.isfinite(value) or value<=0:raise ValueError(label+" must be finite and positive")
    return value

def calculate_baseline(data):
    c=data["capabilities"]
    if not c.get("supported"):raise ValueError(c.get("reason") or "No cutting-data controls")
    a=float(data["aggressiveness"])
    if not math.isfinite(a) or not 0<=a<=100:raise ValueError("Aggressiveness must be between 0 and 100")
    m=load_machine_profile(data.get("machine_profile","mymill"));limits=data.get("machine_limits",{})
    maxrpm=min(m.max_rpm,positive(limits.get("max_rpm") or m.max_rpm,"Maximum RPM"))
    maxfeed=min(m.max_feed_mm_min,positive(limits.get("max_feed_mm_min") or m.max_feed_mm_min,"Maximum feed"))
    minrpm=max(m.min_rpm,positive(limits.get("min_rpm") or m.min_rpm,"Minimum RPM"))
    if maxrpm<minrpm:raise ValueError("Machine RPM limits do not overlap")
    factor=.5+.5*a/100;updates={};readback={};speed=c.get("speed");base=data.get("baseline",{});rpm=None;ratio=1
    if speed:
        old=positive(base.get(speed["name"],speed["value"]),"Starting RPM")
        rpm=min(old,maxrpm)
        if c.get("synchronized"):
            pitch=positive(c.get("pitch_mm",0) or 0,"Synchronized cycle pitch")
            rpm=min(rpm*factor,maxfeed/pitch)
        if rpm<minrpm:raise ValueError("Starting speed is below this machine profile's minimum RPM")
        ratio=rpm/old
    feed_values=[]
    for p in c["feeds"]:
        raw=float(base.get(p["name"],p["display_value"]))
        if raw==0:continue  # A zero entry/exit feed is preserved.
        value=positive(raw,"Starting "+p["title"])
        # Preserve pitch for synchronized cutting; CAM owns pitch and feed linkage.
        if c.get("synchronized"):
            value=positive(c.get("pitch_mm",0) or 0,"Synchronized cycle pitch")*(rpm if p["unit_type"]==3 else 1)
        else:
            value*=factor*(ratio if p["unit_type"]==3 and not c.get("css") else 1)
        if p["unit_type"]==3:value=min(value,maxfeed)
        elif rpm:value=min(value,maxfeed/rpm)
        unit="mm" if p["unit_type"]==1 else "mm/min"
        updates[p["name"]]=f"{value} {unit}";readback[p["name"]]=value/10 if p["unit_type"]==1 else value
        feed_values.append({"name":p["name"],"label":p["title"],"value":value,"unit":p["unit"]})
    if speed:updates[speed["name"]]=f"{rpm} rpm";readback[speed["name"]]=rpm
    pass_values=data.get("pass_values",{});allowed={p["name"]:p for p in c["passes"]}
    if set(pass_values)-set(allowed):raise ValueError("A pass control changed or is no longer active; read the operation again")
    for name,value in pass_values.items():
        value=positive(value,allowed[name]["title"])
        if value>allowed[name]["display_value"]+1e-9:raise ValueError("Pass increments may be reduced from the open operation; increasing them requires a modeled cut")
        updates[name]=f"{value} mm";readback[name]=value/10
    if not updates:raise ValueError("No editable cutting-data controls")
    warnings=["Tuning from explicit operation data; cutting force, engagement, power and deflection are not predicted for this geometry. Material does not change these source bounds."]
    if c.get("synchronized"):warnings.append("Synchronized cycle: pitch is preserved; editable feeds follow RPM times pitch, while CAM retains its derived feed controls.")
    if c.get("synchronized") and rpm:warnings.extend(_tap_reference(data,m,rpm))
    if c.get("css"):warnings.append("Constant surface speed is preserved; the RPM cap and active feeds are tuned. Surface-speed data is unchanged.")
    return {"ok":True,"mode":"baseline","preset":{"parameter_updates":updates,"readback":readback},"display":{"rpm":rpm,"rpm_label":"RPM cap" if c.get("css") else "Spindle","feeds":feed_values,"passes":[{"name":n,"label":allowed[n]["title"],"value":v,"unit":"mm"} for n,v in pass_values.items()]},"machine":asdict(replace(m,max_rpm=maxrpm,min_rpm=minrpm,max_feed_mm_min=maxfeed)),"sources":{"speed":"Fusion + local profile" if limits.get("max_rpm") else "local profile","power":"not modeled"},"warnings":warnings}


def _tap_reference(data,machine,rpm):
    """Compare a tapping cycle's tuned RPM with the tap speed table (information only)."""
    tool=data.get("tool") or {};geometry=tool.get("geometry") or {}
    diameter=geometry.get("DC");pitch=data["capabilities"].get("pitch_mm");material=data.get("material")
    if not (diameter and pitch and material) or normalized_type(tool.get("type")) not in TAP_TYPES:return []
    try:
        from .native_calculations import calculate_tapping
        from .profiles import load_material_profile
        factor=25.4 if tool.get("unit")=="inches" else 1
        ref=calculate_tapping(machine,load_material_profile(material),nominal_diameter_mm=float(diameter)*factor,pitch_mm=float(pitch))
    except (ValueError,OSError,KeyError):return []
    note=f"Tap speed table reference: {ref.rpm:.0f} rpm ({ref.surface_speed_range_m_min.minimum:.0f}-{ref.surface_speed_range_m_min.maximum:.0f} m/min), estimated torque {ref.torque_nm:.2f} of {ref.available_torque_nm:.2f} N m; tuned RPM is {rpm:.0f}."
    return [note]+([f"Tap torque exceeds spindle capability at this RPM."] if "torque_max" in ref.violations else [])

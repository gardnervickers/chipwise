"""Strategy-specific operation overrides; never change tool libraries or hole cycles."""
STRATEGIES = {
    "adaptive2d": ("adaptive_roughing", "maximumStepdown", "optimalLoad"),
    "face": ("facing", "maximumStepdown", "stepover"),
    "contour2d": ("profile_finishing", "maximumStepdown", "maximumStepover"),
    "bore": ("slotting", "threadPitch", None),
    "drill": ("standard", None, None),
}
DRILL_CYCLES = {"drilling", "chip-breaking", "deep-drilling"}

def operation_updates(strategy, values, capabilities=None):
    if strategy not in STRATEGIES and not (capabilities or {}).get("model_profile"):
        raise ValueError("No modeled engagement controls for this operation")
    updates = {
        "tool_spindleSpeed": f"{values['spindle_speed_rpm']} rpm",
        "tool_feedPlunge": f"{values['plunge_feedrate_mm_min']} mm/min",
    }
    if strategy == "drill":
        return updates
    updates.update({
        "tool_rampSpindleSpeed": "tool_spindleSpeed",
        "tool_feedCutting": f"{values['cutting_feedrate_mm_min']} mm/min",
        "tool_feedRamp": f"{values['ramp_feedrate_mm_min']} mm/min",
        "tool_feedEntry": "tool_feedCutting * 0.6",
        "tool_feedExit": "tool_feedCutting * 0.6",
        "tool_feedTransition": "tool_feedCutting",
    })
    _, depth, width = STRATEGIES[strategy] if strategy in STRATEGIES else (None,capabilities["depth_parameter"],capabilities["width_parameter"])
    updates[depth] = f"{values['doc_mm']} mm"
    if strategy == "bore":
        updates["useAngle"] = "false"
    else:
        updates["doMultipleDepths"] = "true"
    if width:
        updates[width] = f"{values['woc_mm']} mm"
    return updates

"""Strategy-specific operation overrides; never change tool libraries or hole cycles."""
STRATEGIES = {
    "adaptive2d": ("adaptive_roughing", "maximumStepdown", "optimalLoad"),
    "face": ("facing", "maximumStepdown", "stepover"),
    "contour2d": ("profile_finishing", "maximumStepdown", "maximumStepover"),
    "bore": ("slotting", "threadPitch", None),
    "drill": ("standard", None, None),
    "thread": ("profile_finishing", None, None),
}
DRILL_CYCLES = {"drilling", "chip-breaking", "deep-drilling"}

def operation_updates(strategy, values, capabilities=None):
    if strategy not in STRATEGIES and not (capabilities or {}).get("model_profile"):
        raise ValueError("No modeled engagement controls for this operation")
    if values.get("tapping"):
        # Fusion derives tapping feed from the tap pitch; only RPM is editable.
        return {"tool_spindleSpeed": f"{values['spindle_speed_rpm']} rpm"}
    if strategy == "thread":
        updates = {
            "tool_spindleSpeed": f"{values['spindle_speed_rpm']} rpm",
            "tool_feedCutting": f"{values['cutting_feedrate_mm_min']} mm/min",
            "tool_feedEntry": "tool_feedCutting * 0.6",
            "tool_feedExit": "tool_feedCutting * 0.6",
            "tool_feedTransition": "tool_feedCutting",
        }
        if int(values.get("radial_passes") or 1) > 1:
            updates.update(doMultiplePasses="true", numberOfStepovers=str(int(values["radial_passes"])),
                           stepover=f"{values['radial_stepover_mm']} mm")
        return updates
    updates = {
        "tool_spindleSpeed": f"{values['spindle_speed_rpm']} rpm",
        "tool_feedPlunge": f"{values['plunge_feedrate_mm_min']} mm/min",
    }
    if strategy == "drill":
        return updates
    updates.update({
        "tool_feedCutting": f"{values['cutting_feedrate_mm_min']} mm/min",
        "tool_feedEntry": "tool_feedCutting * 0.6",
        "tool_feedExit": "tool_feedCutting * 0.6",
        "tool_feedTransition": "tool_feedCutting",
    })
    if "ramp_feedrate_mm_min" in values:
        updates["tool_rampSpindleSpeed"] = "tool_spindleSpeed"
        updates["tool_feedRamp"] = f"{values['ramp_feedrate_mm_min']} mm/min"
    _, depth, width = STRATEGIES[strategy] if strategy in STRATEGIES else (None,capabilities["depth_parameter"],capabilities["width_parameter"])
    updates[depth] = f"{values['doc_mm']} mm"
    if strategy == "bore":
        updates["useAngle"] = "false"
    else:
        updates["doMultipleDepths"] = "true"
    if width:
        updates[width] = f"{values['woc_mm']} mm"
    return updates


def apply_parameters(parameters, updates, checks):
    """Write one operation atomically where possible; report incomplete rollback."""
    import math
    controls = {name: parameters.itemByName(name) for name in set(updates) | set(checks)}
    missing = sorted(name for name, control in controls.items() if control is None)
    if missing:
        raise ValueError("Operation is missing controls: " + ", ".join(missing))
    for name, expected in checks.items():
        if not math.isfinite(float(expected)):
            raise ValueError(f"Calculated value is not finite for {name}")
    old = {name: controls[name].expression for name in updates}
    attempted = []
    try:
        for name, expression in updates.items():
            # A failed setter may still have changed its parameter.
            attempted.append(name)
            controls[name].expression = expression
        for name, expected in checks.items():
            actual = float(controls[name].value.value)
            if not math.isfinite(actual) or abs(actual - expected) > max(1e-7, abs(expected) * 1e-7):
                raise ValueError(f"Fusion readback mismatch for {name}: {actual} versus {expected}")
    except Exception as error:
        failures = []
        for name in attempted:
            try:
                controls[name].expression = old[name]
            except Exception as restore_error:
                failures.append(f"{name}: {restore_error}")
        if failures:
            raise ValueError(f"Apply failed: {error}; rollback incomplete: {'; '.join(failures)}") from error
        raise ValueError(f"Apply failed: {error}; operation restored") from error


def apply_cutting_result(operation, context, result, baseline_writer):
    """Shared single/batch write plan; all changes stay on this operation."""
    values = result["preset"]
    baseline = result.get("mode") == "baseline"
    updates = (baseline_writer(context["capabilities"], values)
               if baseline else operation_updates(operation.strategy, values, context["capabilities"]))
    if not baseline and (result.get("ramp_feed") or {}).get("status") in {"preserved", "unavailable"}:
        updates.pop("tool_rampSpindleSpeed", None)
    if not baseline and operation.strategy == "contour2d" and not context["operation_context"].get("roughing_passes"):
        updates.pop("maximumStepover", None)
    adaptive=result.get("adaptive_engagement") if not baseline and operation.strategy in {"adaptive","adaptive2d"} else None
    if adaptive and adaptive.get("radial_controls")=="preserve":
        updates.pop("optimalLoad",None)
    elif adaptive and adaptive.get("radial_controls")=="optimize":
        # Model width is the peak; native optimalLoad is only its nominal part.
        # Write both radial controls explicitly so an old expression cannot
        # silently add a larger deviation to the newly selected nominal load.
        updates["optimalLoad"]=f"{adaptive['nominal_woc_mm']} mm"
        updates["loadDeviation"]=f"{adaptive['load_deviation_mm']} mm"
    if operation.parameters.itemByName("doMultipleDepths") is None:
        updates.pop("doMultipleDepths", None)
    checks = dict(values["readback"]) if baseline else {
        "tool_spindleSpeed": values["spindle_speed_rpm"], "tool_feedPlunge": values["plunge_feedrate_mm_min"]}
    if not baseline and "tool_feedPlunge" not in updates:
        checks.pop("tool_feedPlunge", None)
    if not baseline and operation.strategy == "thread":
        checks.update(tool_feedCutting=values["cutting_feedrate_mm_min"], tool_feedEntry=values["cutting_feedrate_mm_min"]*.6,
                      tool_feedExit=values["cutting_feedrate_mm_min"]*.6, tool_feedTransition=values["cutting_feedrate_mm_min"])
        if "stepover" in updates:
            checks.update(doMultiplePasses=True, numberOfStepovers=int(values["radial_passes"]), stepover=values["radial_stepover_mm"]/10)
    elif not baseline and operation.strategy != "drill":
        _, depth, width = STRATEGIES.get(operation.strategy, (None, context["capabilities"].get("depth_parameter"), context["capabilities"].get("width_parameter")))
        checks.update(tool_feedCutting=values["cutting_feedrate_mm_min"], tool_feedEntry=values["cutting_feedrate_mm_min"]*.6,
                      tool_feedExit=values["cutting_feedrate_mm_min"]*.6, tool_feedTransition=values["cutting_feedrate_mm_min"])
        if "tool_feedRamp" in updates:
            checks["tool_feedRamp"] = values["ramp_feedrate_mm_min"]
        if "tool_rampSpindleSpeed" in updates:
            checks["tool_rampSpindleSpeed"] = values["spindle_speed_rpm"]
        checks[depth] = values["doc_mm"]/10
        if width and width in updates: checks[width] = values["woc_mm"]/10
        if "doMultipleDepths" in updates: checks["doMultipleDepths"] = True
        if "useAngle" in updates: checks["useAngle"] = False
    if adaptive and adaptive.get("radial_controls")=="preserve":
        checks["optimalLoad"]=adaptive["nominal_woc_mm"]/10
        if adaptive.get("modeled_peak_woc_mm") is not None:
            checks["maximumLoad"]=adaptive["modeled_peak_woc_mm"]/10
    elif adaptive and adaptive.get("radial_controls")=="optimize":
        checks.update(optimalLoad=adaptive["nominal_woc_mm"]/10,
                      loadDeviation=adaptive["load_deviation_mm"]/10,
                      maximumLoad=adaptive["modeled_peak_woc_mm"]/10)
    apply_parameters(operation.parameters, updates, checks)

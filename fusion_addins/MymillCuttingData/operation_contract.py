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
_PROFILE_TAPPING_CYCLES = {"tapping","left-tapping","right-tapping","tapping-with-chip-breaking",
                           "left-tapping-with-chip-breaking","right-tapping-with-chip-breaking"}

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
        # Restore dependent lengths before disabling their activation flags.
        for name in reversed(attempted):
            try:
                controls[name].expression = old[name]
            except Exception as restore_error:
                failures.append(f"{name}: {restore_error}")
        if failures:
            raise ValueError(f"Apply failed: {error}; rollback incomplete: {'; '.join(failures)}") from error
        raise ValueError(f"Apply failed: {error}; operation restored") from error
    return tuple(updates)


def _profile_number(value, label, *, positive=True):
    import math
    if isinstance(value,bool) or not isinstance(value,(int,float)) or not math.isfinite(value) or (value<=0 if positive else value<0):
        raise ValueError(f"{label} must be finite and {'positive' if positive else 'nonnegative'}")
    return float(value)


def _same_profile_value(left, right, label):
    if abs(left-right)>max(1e-9,abs(right)*1e-9):
        raise ValueError(f"Inconsistent profile plan for {label}")


def _profile_axis(context, variables, axis, strategy):
    from collections.abc import Mapping
    descriptor=context.get("capabilities",{}).get("profile_controls",{}).get(axis)
    value=variables.get(axis)
    if not isinstance(descriptor,Mapping) or not isinstance(value,Mapping):
        raise ValueError(f"Missing profile {axis} control contract")
    role=value.get("role");name=value.get("native_parameter")
    if not isinstance(role,str) or role not in {"command","helix_pitch","assumption","fixed","none"}:
        raise ValueError(f"Unknown profile {axis} role")
    if role in {"command","helix_pitch"}:
        if role!=descriptor.get("role") or not name or name!=descriptor.get("parameter"):
            raise ValueError(f"Profile {axis} native parameter or role no longer matches the operation")
        allowed={"maximumStepdown","stepdown"} if axis=="doc" else {"optimalLoad","maximumStepover","stepover"}
        if role=="helix_pitch":
            if axis!="doc" or strategy!="bore" or name!="threadPitch":
                raise ValueError("Helix pitch may only command a bore's threadPitch")
        elif name not in allowed:
            raise ValueError(f"Profile {axis} cannot command feature geometry")
        if axis=="woc" and strategy=="contour2d" and context.get("operation_context",{}).get("roughing_passes") is False:
            raise ValueError("A finishing contour's radial stock is an assumption, not a native radial-pass command")
        _profile_number(value.get("native_value_mm"),f"Profile {axis} native value")
    else:
        if name is not None or value.get("native_value_mm") is not None:
            raise ValueError(f"Uncommanded profile {axis} cannot contain a native geometry write")
        if role in {"assumption","fixed"} and descriptor.get("parameter") is not None:
            raise ValueError(f"Profile {axis} assumption does not match its native control contract")
        if role=="assumption" and descriptor.get("role")!="assumption":
            raise ValueError(f"Profile {axis} assumption role no longer matches the operation")
    if value.get("modeled_value_mm") is not None:
        _profile_number(value["modeled_value_mm"],f"Profile {axis} modeled value")
    return value,descriptor


def _profile_feed_updates(operation, capabilities, values, ramp_status, ramp_validated=False):
    """Only known, currently supported ordinary speed/feed controls are owned."""
    updates={};checks={}
    speed=capabilities.get("speed") or {}
    if (speed.get("name")=="tool_spindleSpeed" and speed.get("enabled",True) is not False
            and speed.get("editable",True) is not False and not speed.get("deprecated",False)
            and operation.parameters.itemByName("tool_spindleSpeed") is not None):
        rpm=_profile_number(values.get("spindle_speed_rpm"),"Profile spindle RPM")
        updates["tool_spindleSpeed"]=f"{rpm} rpm";checks["tool_spindleSpeed"]=rpm
    if values.get("tapping"):
        if "tool_spindleSpeed" not in updates:raise ValueError("Tapping profile requires a supported spindle RPM control")
        return updates,checks
    fields={"tool_feedCutting":"cutting_feedrate_mm_min","tool_feedPlunge":"plunge_feedrate_mm_min",
            "tool_feedEntry":"lead_in_feedrate_mm_min","tool_feedExit":"lead_out_feedrate_mm_min",
            "tool_feedTransition":"cutting_feedrate_mm_min","tool_feedRamp":"ramp_feedrate_mm_min"}
    feeds={p.get("name"):p for p in capabilities.get("feeds",[])}
    for name,key in fields.items():
        descriptor=feeds.get(name)
        if (not descriptor or descriptor.get("unit_type")!=3 or descriptor.get("enabled",True) is False
                or descriptor.get("editable",True) is False or descriptor.get("deprecated",False)
                or operation.parameters.itemByName(name) is None):
            continue
        if name=="tool_feedRamp" and ramp_status=="unavailable":continue
        raw=values.get(key)
        if raw is None and name in {"tool_feedEntry","tool_feedExit"} and values.get("cutting_feedrate_mm_min") is not None:
            raw=_profile_number(values["cutting_feedrate_mm_min"],"Profile cutting feed")*.6
        if raw is None:continue
        feed=_profile_number(raw,f"Profile {name}")
        updates[name]=f"{feed} mm/min";checks[name]=feed
    # A modeled ramp reference owns its RPM only when that native control is
    # independently writable. Missing optional entry controls are not errors.
    ramp_rpm=operation.parameters.itemByName("tool_rampSpindleSpeed")
    if (ramp_status=="estimated" and ramp_validated is True
            and "tool_feedRamp" in updates and "tool_spindleSpeed" in updates
            and ramp_rpm is not None and getattr(ramp_rpm,"isEnabled",False)
            and getattr(ramp_rpm,"isEditable",False) and not getattr(ramp_rpm,"isDeprecated",True)):
        updates["tool_rampSpindleSpeed"]="tool_spindleSpeed"
        checks["tool_rampSpindleSpeed"]=checks["tool_spindleSpeed"]
    return updates,checks


def _validate_profile_process(operation, context, resolution, values):
    """A process-specific load result cannot turn an existing path into that process."""
    profile=resolution.get("profile") or {}
    process=profile.get("process") if isinstance(profile,dict) else None
    specialized={"tapping","thread_milling","reaming","boring","drilling"}
    resolved=resolution.get("resolved")
    if resolved in specialized:
        if process is not None and process!=resolved:raise ValueError("Inconsistent specialized profile process")
        process=resolved
    for marker in ("tapping","reaming"):
        if values.get(marker) and process!=marker:
            raise ValueError(f"Inconsistent {marker} profile result")
        if process==marker and values.get(marker) is not True:
            raise ValueError(f"Missing specialized {marker} profile marker")
    native=context.get("operation_context",{})
    expected={"bore":{"boring"},"circular":{"boring"},"thread":{"thread_milling"},
              "drill":{"drilling","tapping","reaming"}}
    if process=="boring" and operation.strategy not in {"bore","circular"}:
        raise ValueError("Boring profile requires a native circular hole-milling operation")
    if process=="drilling" and operation.strategy!="drill":
        raise ValueError("Drilling profile requires a native drilling operation")
    if process=="drilling" and native.get("cycle_type") not in {None,"drilling","chip-breaking","deep-drilling"}:
        raise ValueError("Drilling profile cannot replace the feed semantics of this native cycle")
    if process=="tapping":
        if operation.strategy!="drill" or native.get("cycle_type") not in _PROFILE_TAPPING_CYCLES:
            raise ValueError("Tapping profile requires the current native drilling operation to use a tapping cycle")
    elif process=="thread_milling":
        if operation.strategy!="thread":
            raise ValueError("Thread-milling profile requires a current native thread-milling operation")
    elif process=="reaming":
        if operation.strategy!="drill" or native.get("cycle_type")!="reaming":
            raise ValueError("Reaming profile requires the current native drilling operation to use the reaming cycle")
    if operation.strategy in expected and process not in expected[operation.strategy]:
        raise ValueError("The profile process does not match the current native operation")


def _validate_profile_helical(result, values, *, pitch, side):
    from collections.abc import Mapping
    helical=result.get("helical_feed")
    if (not isinstance(helical,Mapping) or result.get("feed_reference")!="tool_center_3d"
            or helical.get("input_reference")!="contour_xy" or helical.get("side")!=side
            or side not in {"internal","external"}):
        raise ValueError("The helical feed plan has inconsistent feed-reference ownership")
    if helical.get("within_feed_limit") is not True:
        raise ValueError("The helical tool-center feed is not within its validated machine limit")
    center=_profile_number(helical.get("tool_center_3d_feed_mm_min"),"Helical 3D tool-center feed")
    xy=_profile_number(helical.get("tool_center_xy_feed_mm_min"),"Helical XY tool-center feed")
    if center<xy:raise ValueError("Helical 3D tool-center feed cannot be below its XY feed")
    contour=_profile_number(helical.get("contour_xy_feed_mm_min"),"Helical XY contour feed")
    commanded=_profile_number(values.get("cutting_feedrate_mm_min"),"Profile cutting feed")
    modeled=_profile_number((result.get("result") or {}).get("feed_mm_min"),"Profile modeled contour feed")
    advance=_profile_number(helical.get("axial_pitch_mm_per_orbit"),"Helical axial pitch")
    _same_profile_value(commanded,center,"helical commanded 3D feed")
    _same_profile_value(contour,modeled,"helical model XY feed")
    _same_profile_value(advance,_profile_number(pitch,"Native helix pitch"),"helical native pitch")


def _validate_profile_path(operation, context, result, values):
    """Check one conversion's internal plan consistency against fresh typed context.

    The surrounding single/batch Apply caller still owns the full context
    fingerprint check. This adds no geometry cache or independent path proof.
    """
    from collections.abc import Mapping
    native=context.get("operation_context",{})
    path=native.get("path_feed")
    circular=result.get("circular_feed")
    helical=result.get("helical_feed")
    validated=(isinstance(path,Mapping) and path.get("kind")=="internal_circle" and path.get("validated") is True)
    controls=context.get("capabilities",{}).get("profile_controls",{})
    pitch_control=(controls.get("doc") or {}).get("role")=="helix_pitch"
    if helical is not None or result.get("feed_reference")=="tool_center_3d" or validated and pitch_control:
        if not isinstance(helical,Mapping):raise ValueError("Missing helical feed-reference plan")
        fingerprint=helical.get("geometry_fingerprint")
        if validated:
            current=path.get("geometry_fingerprint")
            if not isinstance(current,str) or not current or fingerprint!=current:
                raise ValueError("The helical feed plan does not match the current geometry fingerprint; calculate again")
        elif fingerprint is not None and operation.strategy!="thread":
            raise ValueError("The helical feed plan no longer has validated native path context; calculate again")
        if operation.strategy=="thread":
            inside=native.get("internal")
            if not isinstance(inside,bool):raise ValueError("Thread helix side is unavailable from the native process")
            return _validate_profile_helical(result,values,pitch=native.get("pitch_mm"),
                                            side="internal" if inside else "external")
        if operation.strategy!="bore" or not pitch_control:
            raise ValueError("A helical feed plan requires a native bore pitch or thread-milling process")
        plan=result.get("plan") or {};variables=plan.get("variables") or {};doc=variables.get("doc") or {}
        if doc.get("role")!="helix_pitch" or doc.get("native_parameter")!="threadPitch":
            raise ValueError("The bore helical feed plan does not own its native pitch command")
        return _validate_profile_helical(result,values,pitch=doc.get("native_value_mm"),side="internal")
    fingerprint=circular.get("geometry_fingerprint") if isinstance(circular,Mapping) else None
    if not validated and fingerprint is None:return
    if not validated:
        raise ValueError("The selected-circle feed plan no longer has validated native path context; calculate again")
    current=path.get("geometry_fingerprint")
    if not isinstance(current,str) or not current or fingerprint!=current:
        raise ValueError("The selected-circle feed plan does not match the current geometry fingerprint; calculate again")
    if (result.get("feed_reference")!="tool_center_xy" or circular.get("input_reference")!="contour"
            or circular.get("side")!="internal"):
        raise ValueError("The selected-circle feed plan has inconsistent feed-reference ownership")
    center=_profile_number(circular.get("tool_center_feed_mm_min"),"Circular tool-center feed")
    contour=_profile_number(circular.get("contour_feed_mm_min"),"Circular contour feed")
    commanded=_profile_number(values.get("cutting_feedrate_mm_min"),"Profile cutting feed")
    modeled=_profile_number((result.get("result") or {}).get("feed_mm_min"),"Profile modeled contour feed")
    _same_profile_value(commanded,center,"circular commanded feed")
    _same_profile_value(contour,modeled,"circular model feed")


def _apply_profile_result(operation, context, result, baseline_writer):
    from collections.abc import Mapping
    resolution=result.get("profile_resolution")
    if not isinstance(resolution,Mapping):
        raise ValueError("Missing profile resolution contract")
    values=result["preset"];capabilities=context["capabilities"]
    if result.get("mode")=="baseline" or resolution.get("resolved")=="source_data":
        if not callable(baseline_writer):raise ValueError("Source-data profile requires its typed baseline writer")
        return apply_parameters(operation.parameters,baseline_writer(capabilities,values),dict(values["readback"]))
    _validate_profile_process(operation,context,resolution,values)
    _validate_profile_path(operation,context,result,values)
    plan=result.get("plan");variables=plan.get("variables") if isinstance(plan,Mapping) else None
    if not isinstance(variables,Mapping):raise ValueError("Missing profile variable plan")
    axes={axis:_profile_axis(context,variables,axis,operation.strategy) for axis in ("doc","woc")}
    ramp=result.get("ramp_feed") or {}
    updates,checks=_profile_feed_updates(operation,capabilities,values,ramp.get("status"),ramp.get("slotting_reference_validated"))
    if values.get("tapping"):
        if any(value["role"]!="none" for value,_ in axes.values()):
            raise ValueError("Tapping profile must retain all cycle geometry")
        return apply_parameters(operation.parameters,updates,checks)
    adaptive=result.get("adaptive_engagement")
    if adaptive and axes["woc"][1].get("parameter")!="optimalLoad":
        raise ValueError("Adaptive peak engagement requires the native nominal optimalLoad control")
    activations={};lengths={}
    for axis,(value,descriptor) in axes.items():
        role=value["role"]
        if role not in {"command","helix_pitch"}:continue
        name=value["native_parameter"]
        if adaptive and adaptive.get("radial_controls")=="preserve" and axis=="woc":continue
        allowed={"useAngle":"false"} if role=="helix_pitch" else {"doMultipleDepths":"true"} if axis=="doc" else {"setStepover":"true"}
        enable=descriptor.get("enable_updates",{})
        if not isinstance(enable,Mapping) or any(name not in allowed or expression!=allowed[name] for name,expression in enable.items()):
            raise ValueError(f"Profile {axis} activation would change unsupported feature or pass geometry")
        for flag,expression in enable.items():
            activations[flag]=expression;checks[flag]=expression=="true"
        native=_profile_number(value["native_value_mm"],f"Profile {axis} native value")
        lengths[name]=f"{native} mm";checks[name]=native/10
    thread_profile=(resolution.get("resolved")=="thread_milling"
                    or (resolution.get("profile") or {}).get("process")=="thread_milling")
    if operation.strategy=="thread" and (thread_profile or "radial_passes" in values):
        count=values.get("radial_passes")
        if isinstance(count,bool) or not isinstance(count,int) or count<1:
            raise ValueError("Thread radial passes must be a positive integer")
        # A newly selected single pass must disable a previous multi-pass
        # result. Dormant count/stepover values are retained, not written while
        # disabled. Ordinary profiles without a specialized radial plan do not
        # acquire ownership of this mode merely because the native path threads.
        activations["doMultiplePasses"]="true" if count>1 else "false"
        checks["doMultiplePasses"]=count>1
        if count>1:
            step=_profile_number(values.get("radial_stepover_mm"),"Thread radial stepover")
            # Generated native path probes establish that this control is the
            # total radial traversal count, including the final traversal.
            lengths.update(numberOfStepovers=str(count),stepover=f"{step} mm")
            checks.update(numberOfStepovers=count,stepover=step/10)
    if adaptive:
        radial=adaptive.get("radial_controls")
        if radial not in {"preserve","optimize"}:raise ValueError("Unknown adaptive radial-control plan")
        nominal=_profile_number(adaptive.get("nominal_woc_mm"),"Adaptive nominal engagement")
        peak=_profile_number(adaptive.get("modeled_peak_woc_mm"),"Adaptive peak engagement")
        if peak<nominal:raise ValueError("Adaptive peak must be at least its nominal engagement")
        checks.update(optimalLoad=nominal/10,maximumLoad=peak/10)
        if radial=="optimize":
            value,descriptor=axes["woc"]
            if value.get("role")!="command" or value.get("native_parameter")!="optimalLoad":
                raise ValueError("Optimized adaptive engagement requires the nominal optimalLoad command")
            deviation=_profile_number(adaptive.get("load_deviation_mm"),"Adaptive load deviation",positive=False)
            _same_profile_value(nominal,_profile_number(value["native_value_mm"],"Profile WOC native value"),"nominal adaptive engagement")
            _same_profile_value(nominal+deviation,peak,"adaptive peak engagement")
            if value.get("modeled_value_mm") is not None:_same_profile_value(value["modeled_value_mm"],peak,"modeled adaptive engagement")
            lengths.update(optimalLoad=f"{nominal} mm",loadDeviation=f"{deviation} mm")
            checks["loadDeviation"]=deviation/10
    # Dictionary order is part of the transaction: mode flags become active
    # before their controlled lengths, and rollback reverses that dependency.
    return apply_parameters(operation.parameters,{**activations,**updates,**lengths},checks)


def apply_cutting_result(operation, context, result, baseline_writer):
    """Shared single/batch write plan; all changes stay on this operation."""
    if "profile_resolution" in result or "plan" in result:
        return _apply_profile_result(operation,context,result,baseline_writer)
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
    return apply_parameters(operation.parameters, updates, checks)

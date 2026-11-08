"""Profile-based operation planning for the headless Fusion worker.

Profiles declare the cut envelope. Native parameter capabilities decide which
parts of that envelope are commands and which are assumptions. Neither a
current feed nor the cut currently applied to the document defines the load
slider's reference budget.
"""
from __future__ import annotations

import math
from dataclasses import asdict

from .cut_profiles import calculate_profiled, resolve_cut_profile
from .calculator import DefaultResolution
from .fusion_tool_types import TAP_TYPES, THREAD_MILL, normalized_type, tool_family
from .models import Range
from .native_backend import _decode, _inputs, _raise, dispatch
from .path_feed import CircularFeedResult
from .profile_path_feed import select_helical_feed
from .profiles import builtin_override_notes, load_material_profile, load_strategy_profile
from .recipe_cli import _tool_from_record
from .tool_values import MissingToolValues, apply_values, report as tool_value_report


def _number(value, label):
    if isinstance(value, bool):
        raise ValueError(f"{label} must be finite and positive")
    try:
        value = float(value)
    except (TypeError, ValueError, OverflowError):
        raise ValueError(f"{label} must be finite and positive") from None
    if not math.isfinite(value) or value <= 0:
        raise ValueError(f"{label} must be finite and positive")
    return value


def _circular_feed(**values):
    answer = dispatch("planar_circular_feed", values)
    if not answer["ok"]:
        _raise(answer["error"])
    return _decode(CircularFeedResult, answer["result"])


def _drill_chipload(machine, tool, material, strategy, ceiling):
    values = dict(machine=machine, tool=tool, material=material, strategy=strategy)
    answer = dispatch("resolve_defaults", _inputs("resolve_defaults", values))
    if not answer["ok"]:
        _raise(answer["error"])
    resolved = _decode(dict[str, DefaultResolution], answer["result"])["chipload"].final_range
    if ceiling < resolved.minimum:
        raise ValueError(f"Maximum drill feed per revolution is below the profile floor ({resolved.minimum:g} mm/rev)")
    return Range(resolved.minimum, min(ceiling, resolved.maximum))


def _optional(data, key):
    return None if data.get(key) is None else _number(data[key], key)


def _range(data, key):
    value = data.get(key)
    if value is None:
        return None
    if not isinstance(value, dict):
        raise ValueError(f"{key} requires minimum and maximum")
    return Range(_number(value.get("minimum"), f"{key} minimum"),
                 _number(value.get("maximum"), f"{key} maximum"))


def _load_percent(data):
    raw = data.get("cut_load_percent", 50)
    if isinstance(raw, bool):
        raise ValueError("Cut load must be between 0 and 100")
    try:
        value = float(raw)
    except (TypeError, ValueError, OverflowError):
        raise ValueError("Cut load must be between 0 and 100") from None
    if not math.isfinite(value) or not 0 <= value <= 100:
        raise ValueError("Cut load must be between 0 and 100")
    return value


def _family(record):
    tool_type = normalized_type(record.get("type"))
    if tool_type in TAP_TYPES:
        return "tap"
    if tool_type == THREAD_MILL:
        return "thread_mill"
    if tool_type == "reamer":
        return "reamer"
    geometry = record.get("geometry") or {}
    try:
        return tool_family(record.get("type"), flutes=record.get("flutes", geometry.get("NOF")),
                           corner_radius_mm=record.get("corner_radius_mm", geometry.get("RE")))
    except ValueError:
        return "unsupported"


def _axis(role, parameter=None, enabled=None):
    return {"role": role, "parameter": parameter, "enable_updates": enabled or {}, "source_mm": None}


def _controls(data):
    """Use surveyed native controls; old headless requests keep their known map.

    The fallback is only for the existing six public operation aliases. An
    arbitrary strategy without capability metadata cannot acquire pass writes.
    """
    controls = data.get("capabilities", {}).get("profile_controls")
    if controls is not None:
        if not isinstance(controls, dict) or any(not isinstance(controls.get(k), dict) for k in ("doc", "woc")):
            raise ValueError("Invalid native profile controls; read the operation again")
        return controls
    strategy = data["strategy"]
    if strategy in {"adaptive", "adaptive2d"}:
        return {"doc": _axis("command", "maximumStepdown", {"doMultipleDepths": "true"}),
                "woc": _axis("command", "optimalLoad")}
    if strategy == "face":
        return {"doc": _axis("command", "maximumStepdown", {"doMultipleDepths": "true"}),
                "woc": _axis("command", "stepover")}
    if strategy == "contour2d":
        width = (_axis("command", "maximumStepover")
                 if data.get("operation_context", {}).get("roughing_passes") is True else _axis("assumption"))
        return {"doc": _axis("command", "maximumStepdown", {"doMultipleDepths": "true"}), "woc": width}
    if strategy == "bore":
        return {"doc": _axis("helix_pitch", "threadPitch", {"useAngle": "false"}), "woc": _axis("assumption")}
    if strategy in {"drill", "thread"}:
        return {"doc": _axis("none"), "woc": _axis("none")}
    return {"doc": _axis("assumption"), "woc": _axis("assumption")}


def _source_plan(resolution, percent):
    return {"profile_resolution": resolution,
            "resolved_bounds": {"stock_inferred": False, "engagement_basis": "source_data"},
            "load_diagnostics": {"cut_load_percent": percent, "status": "not_modeled",
                                 "metric": None, "workholding_capacity_verified": False,
                                 "reason": "Source data has no cutting-load model; the load slider does not scale these feeds."},
            "plan": {"objective": "preserve_source_data", "variables": {
                key: {"role": "none", "native_parameter": None, "native_value_mm": None, "modeled_value_mm": None}
                for key in ("doc", "woc")}, "depth_levels_estimate": None, "notes": []}}


def _source_data(data, resolution, percent):
    from .baseline_cli import calculate_baseline
    request = dict(data)
    # A load-free profile preserves source values. It must not hide an old
    # feed multiplier under the new force-budget slider.
    request["aggressiveness"] = 100
    result = calculate_baseline(request)
    result.update(_source_plan(resolution, percent))
    return result


def _variable(descriptor, value, resolved_role):
    command = descriptor.get("role") in {"command", "helix_pitch"}
    return {"role": descriptor["role"] if command else "fixed" if resolved_role == "profile_fixed" else descriptor.get("role", "assumption"),
            "native_parameter": descriptor.get("parameter") if command else None,
            "native_value_mm": value if command else None,
            "modeled_value_mm": value, "fixed_by_profile": resolved_role == "profile_fixed"}


def _process_reason(operation, process):
    """A declared envelope cannot change the native process' parameter meaning."""
    expected = {"bore": {"boring"}, "circular": {"boring"},
                "thread": {"thread_milling"}, "drill": {"drilling", "tapping", "reaming"}}
    if operation in expected and process not in expected[operation] | {"source_data"}:
        return f"The {operation} operation requires its matching process profile; ordinary milling depth and width have different meanings."
    if process == "boring" and operation not in {"bore", "circular"}:
        return "The boring profile requires a native circular hole-milling operation."
    if process == "drilling" and operation != "drill":
        return "The drilling profile requires a native drilling operation."
    return None


def _adaptive(data, modeled_width, preserve):
    context = data.get("operation_context", {})
    native = data.get("operation_engagement", {})
    nominal = context.get("nominal_load_mm", native.get("woc_mm"))
    peak = context.get("maximum_load_mm")
    ratio = 0.0
    if isinstance(nominal, (int, float)) and not isinstance(nominal, bool) and nominal > 0:
        if isinstance(peak, (int, float)) and not isinstance(peak, bool) and math.isfinite(peak) and peak >= nominal:
            ratio = (peak - nominal) / nominal
        elif isinstance(context.get("load_deviation_ratio"), (int, float)):
            ratio = context["load_deviation_ratio"]
    if not math.isfinite(ratio) or ratio < 0:
        raise ValueError("Adaptive load deviation is invalid; read the operation again")
    selected_nominal = modeled_width / (1 + ratio)
    return {"radial_controls": "preserve" if preserve else "optimize",
            "nominal_woc_mm": selected_nominal, "load_deviation_mm": modeled_width - selected_nominal,
            "modeled_peak_woc_mm": modeled_width, "load_deviation_ratio": ratio,
            "engagement_basis": "programmed_peak_load", "stock_inferred": False}


def calculate_profile_operation(data):
    """Resolve an overridable suggestion, then optimize its declared envelope."""
    from .panel_cli import resolve_machine  # public legacy entry point remains import-compatible

    percent = _load_percent(data)
    requested = data.get("cutting_profile", "auto")
    if not isinstance(requested, str) or not requested:
        raise ValueError("Choose a cutting profile")
    operation = data["strategy"]
    capabilities = data.get("capabilities", {})
    if capabilities.get("supported") is False:
        raise ValueError(capabilities.get("reason") or "This operation has no editable cutting data")
    record = apply_values(data["tool"], data.get("tool_values"))
    family = _family(record)
    resolution = resolve_cut_profile(operation, family, requested)
    unavailable = (data.get("operation_context") or {}).get("profile_model_unavailable_reason")
    scope = data.get("capabilities", {}).get("profile_scope", {})
    unavailable = unavailable or ((scope.get("reason") or "This native context requires Source data; a modeled cut is unavailable.")
                                  if scope.get("mode") == "source_data" else None)
    category = capabilities.get("category")
    if category and resolution["profile"]["process"] in {"milling", "boring"} and not category.get("isMillingStrategy"):
        unavailable = "This native process does not use a milling depth and width model."
    process = resolution["profile"]["process"]
    unavailable = unavailable or _process_reason(operation, process)
    cycle = (data.get("operation_context") or {}).get("cycle_type")
    if operation == "drill" and process == "drilling" and cycle not in {None, "drilling", "chip-breaking", "deep-drilling"}:
        unavailable = "This drilling cycle retains its process-specific cutting data; choose Source data."
    if process in {"tapping", "thread_milling", "reaming"}:
        from .profile_holes import profile_hole_context_reason
        unavailable = unavailable or profile_hole_context_reason(data, resolution)
    if "feeds" in capabilities and process in {"milling", "boring", "drilling", "thread_milling", "reaming"}:
        primary = "tool_feedPlunge" if process in {"drilling", "reaming"} else "tool_feedCutting"
        writable = any(feed.get("name") == primary and feed.get("unit_type") == 3
                       and feed.get("enabled", True) and feed.get("editable", True)
                       and not feed.get("deprecated") for feed in capabilities["feeds"])
        speed = capabilities.get("speed") or {}
        if not writable or speed.get("name") != "tool_spindleSpeed":
            unavailable = "This native feed mode cannot accept the modeled spindle speed and mm/min cutting feed; retain Source data."
    if unavailable and resolution["resolved"] != "source_data":
        if requested != "auto":
            raise ValueError(str(unavailable) + " Choose Source data to retain this operation's cutting data.")
        resolution = resolve_cut_profile(operation, family, "source_data")
        resolution.update(requested="auto", source="native_context_unavailable", reason=unavailable)
    profile = resolution["profile"]
    if resolution["resolved"] == "source_data":
        result = _source_data(data, resolution, percent)
        if unavailable:
            result["warnings"].append(str(unavailable))
        return result
    if profile["process"] in {"tapping", "thread_milling", "reaming"}:
        from .profile_holes import calculate_profile_hole
        return calculate_profile_hole(data, resolution, percent)

    tool, warnings = _tool_from_record(record, index=0, default_tool_material="carbide")
    values = tool_value_report(tool, warnings, data.get("tool_values"), require_contact_geometry=True)
    if any(row["status"] == "missing" for row in values):
        raise MissingToolValues(record, values)
    machine, sources = resolve_machine(data)
    material = load_material_profile(data["material"])
    strategy = load_strategy_profile(profile["strategy_profile"])
    controls = _controls(data)
    if profile["process"] == "boring" and controls["doc"].get("role") != "helix_pitch":
        raise ValueError("The native bore has no editable helix-pitch contract; retain Source data for this entry geometry")
    depth_command = controls["doc"].get("role") in {"command", "helix_pitch"}
    width_command = controls["woc"].get("role") == "command"
    min_doc = _optional(data, "min_doc_mm")
    max_doc = _optional(data, "max_doc_mm")
    max_woc = _optional(data, "max_woc_mm")
    fixed_doc = _optional(data, "fixed_doc_mm")
    fixed_woc = _optional(data, "fixed_woc_mm")
    chipload = _range(data, "chipload_mm")
    context = data.get("operation_context", {})
    cut_depth = context.get("cut_depth_mm")
    known_depth = (isinstance(cut_depth, (int, float)) and not isinstance(cut_depth, bool)
                   and math.isfinite(cut_depth) and cut_depth > 0)
    if known_depth and controls["doc"].get("role") == "command":
        max_doc = min(max_doc, cut_depth) if max_doc is not None else cut_depth
    drilling = profile["process"] == "drilling"
    if drilling:
        if family not in {"drill", "spot_drill"}:
            raise ValueError("The drilling profile requires a twist or spot drill")
        if context.get("cycle_type") not in {None, "drilling", "chip-breaking", "deep-drilling"}:
            raise ValueError("This cycle retains its own process geometry; choose its matching profile or Source data")
        # Hole depth describes a programmed feature; it is never a selected
        # milling stepdown or a peck-depth optimization variable.
        fixed_doc = _optional(data, "hole_depth_mm") or context.get("hole_depth_mm") or (cut_depth if known_depth else None)
        if fixed_doc is None:
            from .profile_holes import MissingProfileInputs
            raise MissingProfileInputs("hole_depth_mm", "Hole depth")
        min_doc = max_doc = max_woc = None
        if data.get("drill_feed_per_rev_mm") not in (None, 0):
            if chipload is not None:
                raise ValueError("Use either a drill feed-per-revolution ceiling or an explicit chipload range")
            chipload = _drill_chipload(machine, tool, material, strategy,
                                      _number(data["drill_feed_per_rev_mm"], "Maximum drill feed per revolution"))
        depth_command = width_command = False
        controls = {"doc": _axis("none"), "woc": _axis("none")}
    elif family in {"drill", "spot_drill"}:
        raise ValueError("A drill requires the drilling profile")

    radial_policy = data.get("adaptive_radial_policy")
    if radial_policy not in {None, "depth_first", "preserve"}:
        raise ValueError("Adaptive radial policy must be depth_first or preserve")
    peak_command = width_command and controls["woc"].get("parameter") == "optimalLoad"
    preserve = peak_command and radial_policy == "preserve"
    if preserve:
        native_width = context.get("maximum_load_mm")
        if native_width is None:
            native_width = context.get("nominal_load_mm", data.get("operation_engagement", {}).get("woc_mm"))
        fixed_woc = _number(native_width, "Preserved adaptive peak engagement")
    outcome = calculate_profiled(
        machine, tool, material, strategy, operation=operation, cutting_profile=resolution["resolved"],
        cut_load_percent=percent, optimize_doc=depth_command, optimize_woc=width_command and not preserve,
        min_doc_mm=min_doc, max_doc_mm=max_doc, max_woc_mm=max_woc,
        fixed_doc_mm=fixed_doc, fixed_woc_mm=fixed_woc,
        surface_speed=_range(data, "surface_speed_m_min"), chipload=chipload,
        rpm_cap=_optional(data, "rpm_cap"), radial_chip_thinning=data.get("radial_chip_thinning"),
        max_deflection_mm=_optional(data, "max_deflection_mm"),
        max_cusp_height_mm=_optional(data, "max_cusp_height_mm"),
        min_relative_tool_life=_optional(data, "min_relative_tool_life"),
        max_bending_stress_mpa=_optional(data, "max_bending_stress_mpa"),
        facing_limits=data.get("facing_limits"), pilot_diameter_mm=_optional(data, "pilot_diameter_mm"),
        seed=0, restarts=16)
    # Preserve whether the user chose Auto; core receives the resolved ID so
    # external strategy snapshots and profile identity always agree.
    bounds = outcome.resolved_bounds or {}
    metadata = {"profile_resolution": resolution, "resolved_bounds": bounds,
                "load_diagnostics": outcome.load_diagnostics, "tool_values": values,
                "machine": asdict(machine), "sources": sources,
                "facing_limits": bounds.get("facing_limits"),
                "calculation_mode": None, "speed_resolution": bounds.get("speed_resolution")}
    if outcome.result is None:
        return {"ok": False, "error": outcome.error, "best_attempt": outcome.best_attempt.as_dict() if outcome.best_attempt else None,
                "warnings": list(warnings) + list(outcome.warnings), **metadata}
    cut = outcome.result
    preset = {"name": f"Chipwise {resolution['resolved']}", "spindle_speed_rpm": cut.rpm,
              "cutting_feedrate_mm_min": cut.feed_mm_min, "plunge_feedrate_mm_min": cut.plunge_mm_min,
              "lead_in_feedrate_mm_min": cut.feed_mm_min * .6, "lead_out_feedrate_mm_min": cut.feed_mm_min * .6,
              "doc_mm": cut.doc_mm, "woc_mm": cut.woc_mm,
              "surface_speed_m_min": cut.surface_speed_m_min, "chipload_mm": cut.chipload_mm,
              "mrr_cm3_min": cut.mrr_cm3_min, "power_kw": cut.power_kw,
              "limiting_constraints": cut.limiting_constraints}
    variables = {"doc": _variable(controls["doc"], cut.doc_mm, bounds.get("doc_role")),
                 "woc": _variable(controls["woc"], cut.woc_mm, bounds.get("woc_role"))}
    notes = [{"code": "profile_assumption", "severity": "info", "text": text} for text in profile.get("assumptions", [])]
    for name, variable in variables.items():
        if variable["role"] in {"assumption", "fixed"}:
            notes.append({"code": name + "_assumed", "severity": "info",
                          "text": f"{name.upper()} is a declared profile assumption; Apply does not change a native pass control for it."})
    levels = max(1, math.ceil(cut_depth / cut.doc_mm - 1e-8)) if known_depth and controls["doc"].get("role") == "command" else None
    plan = {"objective": profile["objective"], "variables": variables,
            "depth_levels_estimate": levels, "notes": notes, "stock_inferred": False,
            "depth_levels_basis": "programmed_top_bottom_and_maximum_stepdown" if levels is not None else None,
            "cycle_time_predicted": False}
    warnings = list(warnings) + list(outcome.warnings) + builtin_override_notes(material=material, strategy=strategy, tool_family=tool.family)
    payload = {"ok": True, "preset": preset, "result": cut.as_dict(), "feed_reference": "linear",
               "plan": plan, "warnings": warnings, **metadata}
    if peak_command:
        adaptive = _adaptive(data, cut.woc_mm, preserve)
        payload["adaptive_engagement"] = adaptive
        variables["woc"]["native_value_mm"] = adaptive["nominal_woc_mm"]
    path_feed = context.get("path_feed") or {}
    circular_path = path_feed.get("kind") == "internal_circle" and path_feed.get("validated") is True
    if profile["process"] == "boring" or circular_path:
        diameter = _number(path_feed.get("contact_diameter_mm") if circular_path
                           else context.get("contact_diameter_mm", context.get("hole_diameter_mm")), "Contact-circle diameter")
        if context.get("compensation_type", "computer") != "computer":
            raise ValueError("Circular feed conversion requires computer compensation; choose Source data")
        if controls["doc"].get("role") == "helix_pitch":
            helical = select_helical_feed(feed_mm_min=cut.feed_mm_min,
                contour_diameters_mm=path_feed.get("contact_diameters_mm") or [diameter],
                cutter_diameter_mm=tool.diameter_mm, side="internal",
                axial_pitch_mm_per_orbit=cut.doc_mm, max_feed_mm_min=machine.max_feed_mm_min)
            native_feed = helical["tool_center_3d_feed_mm_min"]
            payload["feed_reference"] = "tool_center_3d"
            payload["helical_feed"] = helical
            if circular_path:
                payload["helical_feed"]["geometry_fingerprint"] = path_feed.get("geometry_fingerprint")
            within_limit = helical["within_feed_limit"]
            if len(helical["candidate_contact_diameters_mm"]) > 1:
                payload["load_diagnostics"]["cutting_data_floor_scope"] = "modeled_reference_cut"
                plan["notes"].append({"code": "shared_bore_feed", "severity": "info",
                    "text": "One native helix feed bounds contour advance across all selected bore diameters. Cutting-data floors apply to the modeled reference; other circles can run lower."})
        else:
            circular = _circular_feed(feed_mm_min=cut.feed_mm_min, input_reference="contour",
                contour_diameter_mm=diameter, cutter_diameter_mm=tool.diameter_mm, side="internal",
                max_feed_mm_min=machine.max_feed_mm_min)
            native_feed = circular.tool_center_feed_mm_min
            payload["feed_reference"] = "tool_center_xy"
            payload["circular_feed"] = circular.as_dict()
            if circular_path:
                payload["circular_feed"]["geometry_fingerprint"] = path_feed.get("geometry_fingerprint")
            within_limit = circular.within_feed_limit
        if not within_limit:
            raise ValueError("Converted bore feed exceeds the machine feed limit")
        preset.update(cutting_feedrate_mm_min=native_feed,
                      lead_in_feedrate_mm_min=native_feed * .6, lead_out_feedrate_mm_min=native_feed * .6)
        payload["model_feed_reference"] = "contour_xy"
        plan["notes"].append({"code": "native_circular_feed", "severity": "info",
                              "text": "Cutting feed is converted from contact-contour advance to the native tool-center path, including helix pitch where commanded. Engagement and force remain the selected profile's straight-cut approximation."})
    if drilling:
        preset["plunge_feedrate_mm_min"] = cut.feed_mm_min
    from .profile_entry import apply_profile_entry
    return apply_profile_entry(data, payload, machine=machine, tool=tool, material=material, profile=profile)

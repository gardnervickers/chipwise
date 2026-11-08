"""Native-required, process-specific plans for taps, thread mills and reamers.

Process geometry is never an ordinary DOC/WOC optimization variable.  The
profile facade owns declarations and diagnostics; native holemaking owns every
cutting calculation.  Existing Python holemaking remains a reference only.
"""
from __future__ import annotations

import math
from dataclasses import asdict, replace

from .cut_profiles import cut_profile_catalog
from .fusion_tool_types import TAP_TYPES, THREAD_MILL, normalized_type
from .holemaking import ReamingResult, TappingResult, ThreadMillResult
from .models import Range
from .profile_path_feed import select_helical_feed
from .native_backend import NativeBackendError, _decode, _inputs, _raise, dispatch
from .profiles import builtin_override_notes, load_material_profile, load_strategy_profile
from .recipe_cli import _located_value, _tool_from_record, _tool_material, _unit_scale
from .tool_values import MissingToolValues, apply_values, report as tool_value_report


class MissingProfileInputs(ValueError):
    def __init__(self, key, label, unit="mm"):
        super().__init__(f"{label} is required for this cutting profile; enter {key} or select Existing cutting data.")
        self.payload = {"missing_profile_inputs": [{"key": key, "label": label, "unit": unit}]}


class ProfileHoleInfeasible(ValueError):
    def __init__(self, message, resolution, diagnostics):
        super().__init__(message)
        self.payload = {"profile_resolution": resolution, "load_diagnostics": diagnostics}


def profile_hole_context_reason(data, resolution):
    """Explain a known native process mismatch without RPC or state changes.

    A user-selected profile is an explicit headless process declaration only
    when actual native capability metadata is absent.  It cannot override a
    known incompatible cycle.  Missing dimensions are diagnosed separately by
    ``MissingProfileInputs`` so callers can expose the corresponding field.
    """
    profile = resolution.get("resolved")
    if profile not in {"tapping", "thread_milling", "reaming"}:
        return None
    strategy = data.get("strategy")
    context = data.get("operation_context") or {}
    cycle = context.get("cycle_type")
    explicit = resolution.get("requested") == profile and resolution.get("source") == "user"
    headless = explicit and not data.get("capabilities")
    if profile == "thread_milling":
        if normalized_type((data.get("tool") or {}).get("type")) != THREAD_MILL:
            return "Thread-milling profile requires an actual thread mill with the appropriate thread form; choose Existing cutting data for this cutter"
        if strategy != "thread" and not (strategy in {None, "thread_milling"} and headless):
            return "Thread-milling profile requires a thread-milling operation; choose Existing cutting data for this native process"
        if data.get("capabilities") and context.get("compensation_type") != "computer":
            return "Thread-milling profile requires known computer compensation for its tool-center feed; choose Existing cutting data for this native process"
        return None
    aliases = {"tapping": {"tap", "tapping"}, "reaming": {"ream", "reaming"}}[profile]
    valid_cycles = ({"tapping", "left-tapping", "right-tapping", "tapping-with-chip-breaking",
                     "left-tapping-with-chip-breaking", "right-tapping-with-chip-breaking"}
                    if profile == "tapping" else {"reaming"})
    if strategy == "drill" and cycle in valid_cycles:
        return None
    if headless and strategy in {None, "drill", *aliases} and ("cycle_type" not in context or cycle in valid_cycles):
        return None
    return f"{profile.capitalize()} profile requires its matching native drilling cycle or an explicit headless process declaration; choose Existing cutting data for this operation"


def _first(*values):
    return next((value for value in values if value is not None), None)


def _positive(value, label, key=None):
    if value is None:
        raise MissingProfileInputs(key or label, label)
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) or value <= 0:
        raise ValueError(f"{label} must be finite and positive")
    return float(value)


def _native(kind, result_type, **values):
    answer = dispatch(kind, _inputs(kind, dict(values)))
    if not answer["ok"]:
        _raise(answer["error"])
    return _decode(result_type, answer["result"])


def _speed(data):
    value = data.get("surface_speed_m_min")
    if value is None:
        return None
    if not isinstance(value, dict):
        raise ValueError("Cutting speed requires minimum and maximum")
    return Range(_positive(value.get("minimum"), "Minimum cutting speed"),
                 _positive(value.get("maximum"), "Maximum cutting speed"))


def _chipload(data):
    value = data.get("chipload_mm")
    if value is None:
        return None
    if not isinstance(value, dict):
        raise ValueError("chipload_mm requires minimum and maximum")
    return Range(_positive(value.get("minimum"), "Minimum chipload"),
                 _positive(value.get("maximum"), "Maximum chipload"))


def _supported_limits(data, profile):
    # Ordinary milling DOC/WOC fields do not apply to these fixed-geometry
    # processes.  Explicit cutting constraints do: reject any whose native
    # specialized solver cannot enforce rather than silently discarding them.
    unsupported = [key for key in (
        "max_deflection_mm", "max_bending_stress_mpa", "max_cusp_height_mm",
        "min_relative_tool_life", "deflection_policy", "surface_speed", "chipload",
        "max_thrust_n", "plunge_feed_mm_min",
    ) if data.get(key) is not None]
    if data.get("workholding_mode") not in (None, "normal"):
        unsupported.append("workholding_mode")
    if profile != "thread_milling":
        unsupported.extend(key for key in ("chipload_mm", "max_cutting_force_n", "radial_chip_thinning")
                           if data.get(key) is not None)
    elif data.get("radial_chip_thinning") is not None and data.get("radial_chip_thinning") is not True:
        unsupported.append("radial_chip_thinning")
    if unsupported:
        names = ", ".join(unsupported)
        raise ValueError(f"{profile.capitalize()} cannot enforce these explicit cutting constraints: {names}. Clear them or choose Existing cutting data; they are not silently ignored.")


def _reach(data, record, warnings, *, profile):
    context = data.get("operation_context") or {}
    depth_inputs = [("hole_depth_mm", data.get("hole_depth_mm")),
                    ("operation_context.hole_depth_mm", context.get("hole_depth_mm")),
                    ("operation_context.cut_depth_mm", context.get("cut_depth_mm"))]
    if profile in {"tapping", "thread_milling"}:
        depth_inputs.append(("operation_context.thread_length_mm", context.get("thread_length_mm")))
    if profile == "thread_milling":
        depth_inputs.append(("operation_context.engaged_length_mm", context.get("engaged_length_mm")))
    depths = [(name, _positive(value, "Known programmed hole/thread depth", name))
              for name, value in depth_inputs if value is not None]
    depth = max((value for _, value in depths), default=None)
    located = _located_value(record, ("stickout_mm", "stickout", "length_below_holder", "LB", "body_length"))
    projection = None
    basis = "unavailable"
    source = None
    if located is not None and located[2] is not None:
        source, alias, raw = located
        projection = _positive(raw, "Declared tool projection") * (1.0 if alias.endswith("_mm") else _unit_scale(record))
        basis = "body_length_proxy" if alias in {"LB", "body_length"} else "declared_projection"
    if depth is not None and projection is not None and depth > projection + 1e-9:
        raise ValueError(f"Known programmed {profile} depth ({depth:g} mm) exceeds the declared tool projection ({projection:g} mm). Reconcile the depth and actual below-holder reach; flute length is not total tool reach.")
    unverified = depth is None or projection is None or basis == "body_length_proxy"
    if unverified:
        warnings.append("Tool reach is unverified: " +
            ("declare actual below-holder projection" if projection is None else
             "body length is only an unverified projection proxy" if basis == "body_length_proxy" else
             "programmed process depth is not established") +
            ". Flute length is not used as total tool reach.")
    return {"reach_unverified": unverified, "declared_projection_mm": projection,
            "projection_basis": basis, "projection_source": source,
            "known_programmed_depth_mm": depth, "depth_sources": dict(depths),
            "known_depth_within_declared_projection": depth is not None and projection is not None,
            "flute_length_used_as_total_reach": False, "physical_projection_verified": False}


def _reach_metadata(payload, reach):
    payload["resolved_bounds"]["reach_check"] = reach
    payload["load_diagnostics"].update(
        reach_unverified=reach["reach_unverified"],
        hard_limit_scope="supported_explicit_cutting_constraints_and_known_declared_projection",
        physical_reach_verified=False)
    return payload


def _fixed_feed_ceiling(data, feed_per_rev, profile):
    cap = data.get("drill_feed_per_rev_mm")
    if cap is not None:
        cap = _positive(cap, "Maximum feed per revolution")
        if feed_per_rev > cap * (1 + 1e-9):
            raise ValueError(f"{profile.capitalize()} feed per revolution ({feed_per_rev:g} mm/rev) exceeds the explicit drill_feed_per_rev_mm ceiling ({cap:g} mm/rev). This fixed process feed is not reduced by that control; clear the ceiling, use applicable process data, or select Existing cutting data.")
    return cap


def _fraction(percent, catalog):
    if isinstance(percent, bool) or not isinstance(percent, (int, float)) or not math.isfinite(percent) or not 0 <= percent <= 100:
        raise ValueError("Cut load must be between 0 and 100")
    anchors = catalog["load_control"]["anchors"]
    for low, high in zip(anchors, anchors[1:]):
        if low["percent"] <= percent <= high["percent"]:
            part = (percent - low["percent"]) / (high["percent"] - low["percent"])
            return low["fraction"] + part * (high["fraction"] - low["fraction"])
    raise NativeBackendError("Native cutting-profile load curve does not cover this load setting")


def _machine(data):
    from .panel_cli import resolve_machine
    machine, sources = resolve_machine(data)
    if data.get("rpm_cap") is not None:
        cap = _positive(data["rpm_cap"], "Maximum RPM")
        if cap < machine.min_rpm:
            raise ValueError("Maximum RPM is below the machine minimum RPM")
        machine = replace(machine, max_rpm=min(machine.max_rpm, cap))
    return machine, sources


def _common(data, resolution, percent):
    # Catalogue retrieval is itself native-required, independently of the
    # legacy FUSION_CAM_FEEDS_BACKEND switch.  No environment is mutated.
    fraction = _fraction(percent, cut_profile_catalog())
    machine, sources = _machine(data)
    material = load_material_profile(data["material"])
    record = apply_values(data["tool"], data.get("tool_values"))
    warnings = list(resolution.get("profile", {}).get("assumptions", []))
    warnings.extend(builtin_override_notes(material=material))
    return machine, material, record, sources, warnings, fraction


def _base(machine, sources, warnings, resolution, bounds, diagnostics, *, objective, doc=None, woc=None):
    return {
        "ok": True, "machine": asdict(machine), "sources": sources,
        "warnings": warnings, "calculation_mode": None, "ramp_feed": None,
        "speed_resolution": None, "facing_limits": None,
        "profile_resolution": resolution, "resolved_bounds": bounds,
        "load_diagnostics": diagnostics,
        "plan": {"objective": objective, "variables": {
            "doc": {"role": "none", "native_parameter": None,
                    "native_value_mm": None, "modeled_value_mm": doc},
            "woc": {"role": "none", "native_parameter": None,
                    "native_value_mm": None, "modeled_value_mm": woc},
        }, "depth_levels_estimate": None,
            "notes": [{"code": "fixed_process_geometry", "severity": "info",
                       "text": "Pitch, hole dimensions and process geometry are preserved; ordinary stepdown and stepover controls are not written."}]},
    }


def _diagnostics(percent, fraction, metric, *, reference_basis):
    return {"version": "profile-force-budget-v1", "cut_load_percent": percent,
            "budget_fraction": fraction, "metric": metric,
            "peak_force_is_budgeted": False, "workholding_capacity_verified": False,
            "reference_basis": reference_basis, "cutting_data_floors_preserved": True,
            "hard_limits_preserved": True, "status": "applied"}


def _tap(data, resolution, percent):
    machine, material, record, sources, warnings, fraction = _common(data, resolution, percent)
    if normalized_type(record.get("type")) not in TAP_TYPES:
        raise ValueError("Tapping profile requires a cutting tap; select Existing cutting data for an unsupported tap process")
    geometry = record.get("geometry") or {}
    scale = 25.4 if record.get("unit") == "inches" else 1.0
    context = data.get("operation_context") or {}
    reach = _reach(data, record, warnings, profile="tapping")
    diameter = _positive(geometry.get("DC"), "Tap diameter", "tool.geometry.DC") * scale
    tool_pitch = geometry.get("TP")
    pitch = _positive(context.get("pitch_mm", tool_pitch * scale if isinstance(tool_pitch, (int, float)) and not isinstance(tool_pitch, bool) else None),
                      "Tap thread pitch", "operation_context.pitch_mm")
    if tool_pitch is not None:
        tool_pitch = _positive(tool_pitch, "Tool tap pitch") * scale
        if not math.isclose(pitch, tool_pitch, rel_tol=1e-9, abs_tol=1e-9):
            raise ValueError("Operation pitch and tap-tool pitch differ; reconcile the synchronized thread geometry")
    flutes = geometry.get("NOF", 3)
    if isinstance(flutes, bool) or not isinstance(flutes, (int, float)) or not math.isfinite(flutes) or int(flutes) != flutes or flutes < 1:
        raise ValueError("Tap flute count must be a positive integer")
    raw_pilot = _first(context.get("tap_drill_mm"), data.get("pilot_diameter_mm"))
    pilot = diameter - pitch if raw_pilot is None else _positive(raw_pilot, "Tap drill diameter", "pilot_diameter_mm")
    if not 0 < pilot < diameter:
        raise ValueError("Tap drill diameter must be positive and smaller than the tap")
    assumption = raw_pilot is None
    if assumption:
        warnings.append(f"Tap drill {pilot:g} mm is the declared standard D minus pitch assumption, not measured incoming stock; enter the actual pilot diameter when different.")
    options = dict(machine=machine, material=material, nominal_diameter_mm=diameter,
                   pitch_mm=pitch, tap_drill_mm=pilot, tap_flutes=int(flutes),
                   surface_speed=_speed(data))
    reference = _native("calculate_tapping", TappingResult, **options, speed_fraction=1.0)
    tap = reference if percent == 100 else _native("calculate_tapping", TappingResult, **options, speed_fraction=percent / 100)
    if not tap.valid:
        raise ValueError("Tapping is outside machine limits: " + ", ".join(sorted(tap.violations))
                         + ". Lower RPM does not reduce the required tapping torque; use an appropriate spindle range, pilot or thread-milling process.")
    feed_cap = _fixed_feed_ceiling(data, pitch, "tapping")
    power = tap.torque_nm * tap.rpm / 9549.296585513721
    reference_power = reference.torque_nm * reference.rpm / 9549.296585513721
    warnings.extend(tap.warnings)
    warnings.append("Cut load selects tapping RPM within applicable speed data. Pitch-synchronized feed changes with RPM; modeled cutting torque is unchanged at fixed thread and pilot geometry. Only spindle speed is written to the synchronized tapping operation.")
    bounds = {"stock_inferred": False, "engagement_basis": "declared_cutting_tap",
              "process_geometry": {"diameter_mm": diameter, "pitch_mm": pitch,
                                   "tap_drill_mm": pilot, "tap_drill_basis": "standard_D_minus_pitch_assumption" if assumption else "declared"},
              "surface_speed_m_min": asdict(tap.surface_speed_range_m_min),
              "explicit_feed_per_rev_ceiling_mm": feed_cap,
              "doc": {"role": "none"}, "woc": {"role": "none"}}
    diagnostics = _diagnostics(percent, fraction, "process_specific_tapping_speed", reference_basis="same_thread_and_pilot_full_speed_table_selection")
    diagnostics.update(reference_rpm=reference.rpm, selected_rpm=tap.rpm,
                       reference_power_kw=reference_power, selected_power_kw=power,
                       reference_torque_nm=reference.torque_nm, selected_torque_nm=tap.torque_nm,
                       force_budget_n=None, reference_force_n=None, selected_force_n=None,
                       torque_reduced_by_speed=False, reference_valid=reference.valid)
    payload = _base(machine, sources, warnings, resolution, bounds, diagnostics, objective="synchronized_tapping_speed")
    payload.update(feed_reference="pitch_synchronized",
        preset={"spindle_speed_rpm": tap.rpm, "cutting_feedrate_mm_min": tap.feed_mm_min,
                "plunge_feedrate_mm_min": tap.feed_mm_min, "feed_per_revolution_mm": pitch,
                "tapping": True, "doc_mm": None, "woc_mm": None},
        result={**tap.as_dict(), "chipload_mm": pitch, "power_kw": power,
                "constraint_utilization": {"rpm": tap.rpm / machine.max_rpm,
                    "torque": tap.torque_nm / max(tap.available_torque_nm, 1e-9)}})
    return _reach_metadata(payload, reach)


def _thread(data, resolution, percent):
    machine, material, record, sources, warnings, fraction = _common(data, resolution, percent)
    if normalized_type(record.get("type")) != THREAD_MILL:
        raise ValueError("Thread-milling profile requires an actual thread mill with the appropriate thread form")
    context = data.get("operation_context") or {}
    projection = _reach(data, record, warnings, profile="thread_milling")
    if context.get("compensation_type", "computer") != "computer":
        raise ValueError("Thread-milling profile requires computer compensation for tool-center feed conversion")
    internal = context.get("internal")
    if internal is None:
        raise MissingProfileInputs("operation_context.internal", "Internal or external thread declaration", "boolean")
    if not isinstance(internal, bool):
        raise ValueError("Declare operation_context.internal as true or false for the selected thread")
    major = _positive(context.get("major_diameter_mm"), "Thread major diameter", "operation_context.major_diameter_mm")
    pitch = _positive(context.get("pitch_mm"), "Thread pitch", "operation_context.pitch_mm")
    tool, tool_warnings = _tool_from_record(record, index=0, default_tool_material="carbide",
        **({"calculate_as": "flat end mill"} if normalized_type(record.get("type")) == THREAD_MILL else {}))
    warnings.extend(tool_warnings)
    values = tool_value_report(tool, tool_warnings, data.get("tool_values"))
    if any(row["status"] == "missing" for row in values):
        raise MissingToolValues(record, values)
    for value, label in ((tool.flute_length_mm, "Thread-mill flute length"), (tool.stickout_mm, "Thread-mill stickout")):
        _positive(value, label)
    reach = min(tool.flute_length_mm, tool.stickout_mm)
    raw_length = _first(context.get("engaged_length_mm"), context.get("thread_length_mm"))
    length = reach if raw_length is None else min(_positive(raw_length, "Engaged thread length", "operation_context.engaged_length_mm"), reach)
    if raw_length is None:
        warnings.append(f"Thread-mill engaged length assumes the usable flute/reach ({length:g} mm), not the operation's current stepdown or reconstructed stock.")
    elif raw_length > reach:
        warnings.append(f"Modeled engaged length is capped at the usable flute/reach ({reach:g} mm); total thread length remains fixed process geometry.")
    pilot = _first(data.get("pilot_diameter_mm"), context.get("pilot_diameter_mm"))
    if pilot is not None:
        pilot = _positive(pilot, "Thread pilot diameter", "pilot_diameter_mm")
        minor = major - 2 * .5413 * pitch
        if internal and pilot < minor - 1e-9:
            raise ValueError(f"Declared thread pilot {pilot:g} mm is smaller than the modeled ISO minor diameter ({minor:g} mm); that extra stock is not modeled. Pre-bore appropriately or select Existing cutting data.")
        if internal and pilot >= major:
            raise ValueError("Internal thread pilot must be smaller than the thread major diameter")
    strategy = load_strategy_profile("profile_finishing")
    chipload = _chipload(data)
    radial_passes = data.get("max_radial_passes", 16)
    if isinstance(radial_passes, bool) or not isinstance(radial_passes, int) or not 1 <= radial_passes <= 16:
        raise ValueError("max_radial_passes must be an integer from 1 to 16")
    explicit_force = data.get("max_cutting_force_n")
    if explicit_force is not None:
        explicit_force = _positive(explicit_force, "Maximum cutting force")
    options = dict(machine=machine, tool=tool, material=material, strategy=strategy,
                   major_diameter_mm=major, pitch_mm=pitch, internal=internal,
                   engaged_length_mm=length, max_radial_passes=radial_passes, surface_speed=_speed(data))
    if chipload is not None:
        options["chipload"] = chipload
    if explicit_force is not None:
        options["max_cutting_force_n"] = explicit_force
    reference = _native("calculate_thread_milling", ThreadMillResult, **options)
    diagnostics = _diagnostics(percent, fraction, "modeled_average_tangential_cutting_force_n",
        reference_basis="same_profile_full_budget_specialized_thread_solve")
    if not reference.valid:
        diagnostics.update(status="reference_infeasible", reference_force_n=None,
                           force_budget_n=None, selected_force_n=None)
        raise ProfileHoleInfeasible("Full-profile thread-milling reference is infeasible: "
            + ", ".join(sorted(reference.violations)), resolution, diagnostics)
    force = _positive(reference.cutting_force_n, "Native reference cutting force")
    budget = force * fraction
    selected_options = {**options, "max_cutting_force_n": min(budget, explicit_force) if explicit_force is not None else budget}
    thread = reference if percent == 100 else _native("calculate_thread_milling", ThreadMillResult, **selected_options)
    diagnostics.update(reference_force_n=force, force_budget_n=budget,
        selected_force_n=thread.cutting_force_n, reference_peak_force_n=reference.peak_cutting_force_n,
        selected_peak_force_n=thread.peak_cutting_force_n,
        reference_radial_passes=reference.radial_passes, selected_radial_passes=thread.radial_passes)
    if not thread.valid:
        diagnostics["status"] = "budget_infeasible"
        raise ProfileHoleInfeasible(f"No thread-milling cut fits the requested force budget within {radial_passes} radial passes and the cutting-data floors: "
            + ", ".join(sorted(thread.violations)), resolution, diagnostics)
    if thread.cutting_force_n > budget * (1 + 1e-9):
        raise NativeBackendError("Native thread-milling result exceeds its requested cutting-force budget")
    step = thread.radial_depth_per_pass_mm
    passes = thread.radial_passes
    contact_diameters = ([major - 2 * passes * step + 2 * k * step for k in range(1, passes + 1)]
                         if internal else [major - 2 * k * step for k in range(1, passes + 1)])
    helix = select_helical_feed(feed_mm_min=thread.contour_feed_mm_min,
        contour_diameters_mm=contact_diameters, cutter_diameter_mm=tool.diameter_mm,
        axial_pitch_mm_per_orbit=pitch, side="internal" if internal else "external",
        max_feed_mm_min=machine.max_feed_mm_min)
    if not helix["within_feed_limit"]:
        raise ValueError(f"Thread-milling tool-center 3D helix feed ({helix['tool_center_3d_feed_mm_min']:g} mm/min) exceeds the machine feed limit ({machine.max_feed_mm_min:g} mm/min). Use a supported lower cutting-speed/chipload range or select Existing cutting data; the solved feed is not clamped below its cutting-data floors.")
    center_feed = helix["tool_center_3d_feed_mm_min"]
    diagnostics["cutting_data_floor_scope"] = helix["cutting_data_floor_scope"]
    # The generic API serves controllers with different feed conventions. This
    # Fusion profile has already resolved the native 3D tool-center convention.
    warnings.extend(note for note in thread.warnings if note !=
                    "Feed is converted to the tool-centre path; confirm whether your CAM/controller expects centre or contour feed.")
    warnings.extend(builtin_override_notes(material=material, strategy=strategy, tool_family=tool.family))
    warnings.append("Thread milling models the full basic ISO/UN thread groove. The load slider re-solves feed and radial passes against a stable same-profile average-force reference; pitch, diameter and engaged length are fixed.")
    warnings.append("The cutting model uses peripheral contour XY feed. Fusion receives one tool-center 3D helix feed bounded by every modeled radial-pass contact circle and the declared pitch. Cutting-data floors apply to the modeled reference cut; other passes may run at lower peripheral feed.")
    if pilot is None and internal:
        warnings.append("No pilot was measured: the full ISO thread groove is a profile assumption, not remaining-stock reconstruction. A pilot below the modeled minor diameter needs separate stock removal.")
    bounds = {"stock_inferred": False, "engagement_basis": "full_basic_ISO_UN_thread_groove",
              "process_geometry": {"major_diameter_mm": major, "pitch_mm": pitch, "internal": internal,
                  "engaged_length_mm": length, "engaged_length_basis": "usable_flute_assumption" if raw_length is None else "declared_capped_by_reach",
                  "pilot_diameter_mm": pilot}, "doc": {"role": "none"}, "woc": {"role": "none"}}
    bounds.update(chipload_mm=asdict(chipload) if chipload is not None else None,
                  chipload_basis="declared_range" if chipload is not None else "native_profile_defaults",
                  max_radial_passes=radial_passes, explicit_max_cutting_force_n=explicit_force,
                  native_finishing_max_deflection_mm=tool.max_deflection_mm * strategy.resolved_deflection_scale)
    payload = _base(machine, sources, warnings, resolution, bounds, diagnostics,
                    objective="thread_milling_force_budget", doc=length, woc=thread.equivalent_woc_mm)
    payload.update(feed_reference="tool_center_3d", model_feed_reference="contour_xy",
        helical_feed=helix, tool_values=values,
        preset={"spindle_speed_rpm": thread.rpm, "cutting_feedrate_mm_min": center_feed,
                "plunge_feedrate_mm_min": center_feed / 3,
                "lead_in_feedrate_mm_min": center_feed * .6,
                "lead_out_feedrate_mm_min": center_feed * .6,
                "doc_mm": pitch, "woc_mm": thread.radial_depth_per_pass_mm,
                "radial_passes": thread.radial_passes, "radial_stepover_mm": thread.radial_depth_per_pass_mm},
        result={**thread.as_dict(), "feed_mm_min": thread.contour_feed_mm_min,
                "chipload_mm": thread.feed_per_tooth_mm,
                "chipload_basis": "programmed_feed_per_tooth_after_geometry_correction",
                "cutting_force_n": thread.cutting_force_n})
    return _reach_metadata(payload, projection)


def _ream(data, resolution, percent):
    machine, material, record, sources, warnings, fraction = _common(data, resolution, percent)
    if normalized_type(record.get("type")) != "reamer":
        raise ValueError("Reaming profile requires a reamer tool")
    if data.get("surface_speed_m_min") is not None:
        raise ValueError("The reaming profile uses its native reaming speed table; an explicit cutting-speed range is not supported. Clear that range, use an RPM cap, or select Existing cutting data.")
    scale = 25.4 if record.get("unit") == "inches" else 1.0
    diameter = _positive((record.get("geometry") or {}).get("DC"), "Reamer diameter", "tool.geometry.DC") * scale
    context = data.get("operation_context") or {}
    reach = _reach(data, record, warnings, profile="reaming")
    pilot = _positive(_first(data.get("pilot_diameter_mm"), context.get("pilot_diameter_mm")),
                      "Existing reaming pilot diameter", "pilot_diameter_mm")
    if pilot >= diameter:
        raise ValueError("Existing reaming pilot must be smaller than the reamer")
    depth = _first(data.get("hole_depth_mm"), context.get("hole_depth_mm"))
    if depth is not None:
        depth = _positive(depth, "Reaming hole depth", "hole_depth_mm")
    tool_material, defaulted = _tool_material(record, "hss")
    if defaulted:
        warnings.append("Reamer material was not specified clearly; HSS speed data is an explicit assumption.")
    options = dict(machine=machine, material=material, reamer_diameter_mm=diameter,
                   pilot_diameter_mm=pilot, tool_material=tool_material, depth_mm=depth,
                   feed_fraction=.5)
    reference = _native("calculate_reaming", ReamingResult, **options, speed_fraction=1.0)
    ream = reference if percent == 100 else _native("calculate_reaming", ReamingResult,
        **options, speed_fraction=percent / 100)
    if not ream.valid:
        raise ValueError("Reaming is outside machine limits: " + ", ".join(sorted(ream.violations))
                         + ". Pilot stock and feed per revolution remain fixed; reducing RPM does not imply lower cutting torque.")
    feed_cap = _fixed_feed_ceiling(data, ream.feed_per_rev_mm, "reaming")
    warnings.extend(ream.warnings)
    warnings.append("Cut load selects reaming RPM within applicable speed data while holding feed per revolution at its supported midpoint. Power changes with RPM; modeled cutting torque is unchanged for fixed pilot stock and feed per revolution.")
    bounds = {"stock_inferred": False, "engagement_basis": "declared_reaming_annulus",
              "process_geometry": {"reamer_diameter_mm": diameter, "pilot_diameter_mm": pilot,
                                   "stock_per_side_mm": ream.stock_per_side_mm, "hole_depth_mm": depth},
              "surface_speed_m_min": asdict(ream.surface_speed_range_m_min),
              "feed_per_rev_mm": asdict(ream.feed_per_rev_range_mm),
              "explicit_feed_per_rev_ceiling_mm": feed_cap,
              "doc": {"role": "none"}, "woc": {"role": "none"}}
    diagnostics = _diagnostics(percent, fraction, "process_specific_reaming_speed", reference_basis="same_reaming_annulus_and_feed_full_speed_selection")
    diagnostics.update(reference_rpm=reference.rpm, selected_rpm=ream.rpm,
        reference_power_kw=reference.power_kw, selected_power_kw=ream.power_kw,
        reference_torque_nm=reference.torque_nm, selected_torque_nm=ream.torque_nm,
        reference_feed_per_rev_mm=reference.feed_per_rev_mm, selected_feed_per_rev_mm=ream.feed_per_rev_mm,
        reference_force_n=None, force_budget_n=None, selected_force_n=None,
        torque_reduced_by_speed=False, reference_valid=reference.valid)
    payload = _base(machine, sources, warnings, resolution, bounds, diagnostics, objective="reaming_speed_selection")
    payload.update(feed_reference="feed_per_revolution",
        preset={"spindle_speed_rpm": ream.rpm, "cutting_feedrate_mm_min": ream.feed_mm_min,
                "plunge_feedrate_mm_min": ream.feed_mm_min, "feed_per_revolution_mm": ream.feed_per_rev_mm,
                "reaming": True, "doc_mm": None, "woc_mm": None},
        result={**ream.as_dict(), "chipload_mm": ream.feed_per_rev_mm,
                "constraint_utilization": {"rpm": ream.rpm / machine.max_rpm,
                    "torque": ream.torque_nm / max(ream.available_torque_nm, 1e-9)}})
    return _reach_metadata(payload, reach)


def calculate_profile_hole(data, resolution, cut_load_percent):
    """Resolve a specialized process without changing pitch or hole geometry."""
    profile = resolution.get("resolved")
    handler = {"tapping": _tap, "thread_milling": _thread, "reaming": _ream}.get(profile)
    if handler is None:
        raise ValueError(f"Unsupported specialized hole profile: {profile}")
    reason = profile_hole_context_reason(data, resolution)
    if reason:
        raise ValueError(reason)
    _supported_limits(data, profile)
    return handler(data, resolution, cut_load_percent)

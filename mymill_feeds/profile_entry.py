"""Entry policy for native cutting profiles, without generated-stock inference.

A load-checked slotting reference does not validate bottom-edge ramp loads or
tool ramp capability. Configured helix bounds and any clear-positioning plunge
are explicit assumptions; no entry angle, pitch or path geometry is changed.
"""
from __future__ import annotations

import math

from .cut_profiles import calculate_profiled
from .calculator import DefaultResolution
from .models import Range
from .native_backend import _decode, _inputs, _raise, dispatch
from .profiles import load_strategy_profile


def _native_call(kind, value):
    answer = dispatch(kind, value)
    if not answer["ok"]:
        _raise(answer["error"])
    return answer["result"]


def adaptive_ramp_feed(**arguments):
    """The profile pipeline always uses native math, regardless of legacy mode."""
    return _native_call("adaptive_ramp_feed", arguments)


def resolve_defaults(machine, tool, material, strategy):
    values = dict(machine=machine, tool=tool, material=material, strategy=strategy)
    return _decode(dict[str, DefaultResolution],
                   _native_call("resolve_defaults", _inputs("resolve_defaults", values)))


def _positive(value):
    return (isinstance(value, (int, float)) and not isinstance(value, bool)
            and math.isfinite(value) and value > 0)


def _preserved_ramp(context, reason):
    source = context.get("source_feed_mm_min")
    source = source if _positive(source) else None
    return dict(status="preserved" if source is not None else "unavailable",
                reason=reason, path_feed_mm_min=source, source_feed_mm_min=source,
                entry_load_validated=False, ramp_capability_confirmed=False,
                slotting_reference_load_model=None)


def _active_or_unknown_entry(context):
    return (context.get("enabled") is True
            or (context.get("enabled") is not False
                and context.get("type") not in {None, "noRamp"}))


def _specialized_entry(data, profile):
    capabilities = data.get("capabilities") or {}
    return (profile.get("process") != "milling"
            or capabilities.get("synchronized") or capabilities.get("css")
            or data.get("strategy") in {"drill", "tap", "tapping", "thread", "thread_milling", "ream", "reaming"})


def _apply_ramp(data, payload, *, machine, tool, material, profile):
    context = data.get("operation_context", {}).get("ramp") or {}
    policy = profile.get("entry_policy") or {}
    if (_specialized_entry(data, profile) or policy.get("profile") != "slotting"
            or policy.get("angle_policy") != "preserve"
            or policy.get("scope") != "configured_entry_reference"):
        return _preserved_ramp(context, "unsupported_profile_entry_policy")
    result = payload.get("result") or {}
    rpm = payload["preset"].get("spindle_speed_rpm")
    axial = result.get("plunge_mm_min")
    if not _positive(rpm) or not _positive(axial):
        return _preserved_ramp(context, "missing_cutting_rpm_or_axial_reference")
    # Probe native eligibility/kinematics first, before spending a load solve.
    # Its provisional feed is never written to the preset.
    arguments = dict(context=context, operation=data.get("strategy", ""),
                     milling_entry=True, cutter_family=tool.family,
                     cutter_diameter_mm=tool.diameter_mm,
                     axial_feed_ceiling_mm_min=axial,
                     machine_feed_ceiling_mm_min=machine.max_feed_mm_min)
    ramp = adaptive_ramp_feed(**arguments, slotting_feed_mm_min=1.0)
    if ramp["status"] != "estimated":
        return ramp
    pitch = ramp["pitch_ceiling_mm_per_orbit"]
    scale = policy.get("chipload_scale")
    if not _positive(scale):
        return _preserved_ramp(context, "invalid_profile_entry_chipload_scale")
    slotting = load_strategy_profile("slotting")
    chipload = None
    if scale != 1:
        defaults = resolve_defaults(machine, tool, material, slotting)["chipload"]
        low, high = defaults.final_range.minimum * scale, defaults.final_range.maximum * scale
        if defaults.exact_override is not None:
            high = min(high, defaults.exact_override.maximum)
        if low > high:
            return _preserved_ramp(context, "entry_chipload_policy_exceeds_tool_ceiling")
        chipload = Range(low, high)
    load = payload.get("load_diagnostics") or {}
    budget = load.get("force_budget_n")
    if load.get("status") != "applied" or not _positive(budget):
        return _preserved_ramp(context, "missing_or_invalid_operation_force_budget")
    percent = load.get("cut_load_percent", data.get("cut_load_percent", 50))
    try:
        reference = calculate_profiled(
            machine, tool, material, slotting,
            operation=data.get("strategy", ""), cutting_profile=policy["profile"],
            cut_load_percent=percent, shared_force_budget_n=budget,
            optimize_doc=False, optimize_woc=False,
            min_doc_mm=pitch, max_doc_mm=pitch, fixed_doc_mm=pitch,
            fixed_woc_mm=tool.diameter_mm,
            surface_speed=Range.fixed(math.pi * tool.diameter_mm * rpm / 1000),
            chipload=chipload, rpm_cap=rpm, radial_chip_thinning=False,
            seed=0, restarts=16)
    except ValueError as error:
        # An infeasible reference is a reason to preserve the incoming entry;
        # native transport failures deliberately propagate to the caller.
        ramp = _preserved_ramp(context, "infeasible_configured_entry_reference")
        ramp["slotting_reference_error"] = str(error)
        return ramp
    cut = reference.result
    diagnostics = reference.load_diagnostics or {}
    valid = bool(cut is not None and cut.valid and reference.error is None
                 and diagnostics.get("status") == "applied"
                 and math.isclose(cut.rpm, rpm, rel_tol=1e-8, abs_tol=1e-7)
                 and math.isclose(cut.doc_mm, pitch, rel_tol=1e-8, abs_tol=1e-8)
                 and math.isclose(cut.woc_mm, tool.diameter_mm, rel_tol=1e-8, abs_tol=1e-8)
                 and math.isclose(cut.radial_chip_thinning_factor, 1, abs_tol=1e-8)
                 and _positive(cut.feed_mm_min))
    ramp = adaptive_ramp_feed(**arguments,
                             slotting_feed_mm_min=cut.feed_mm_min if valid else 1.0,
                             slotting_reference_valid=valid)
    ramp.update(slotting_reference_doc_mm=pitch,
                slotting_reference_woc_mm=tool.diameter_mm,
                slotting_reference_load_model=cut.as_dict() if cut is not None else None,
                slotting_reference_load_diagnostics=diagnostics,
                slotting_reference_profile_resolution=reference.profile_resolution,
                slotting_reference_error=reference.error,
                slotting_reference_validated=valid, reference_rpm=rpm,
                reference_chipload_policy_scale=scale,
                reference_policy="catalog_entry_policy",
                angle_policy="preserve", stock_inferred=False)
    if ramp["status"] == "estimated":
        payload["preset"]["ramp_feedrate_mm_min"] = ramp["path_feed_mm_min"]
        payload.setdefault("warnings", []).append(
            "Ramp uses a load-checked full-width slotting reference at cutting RPM "
            "and the configured helix bounds. Ramp angle and geometry are preserved; "
            "generated engagement, center-cutting capability and bottom-edge loads are unverified.")
    return ramp


def _apply_plunge(data, payload, *, machine, profile):
    preset = payload["preset"]
    original = preset.get("plunge_feedrate_mm_min")
    policy = dict(source="preserved", reason="profile_has_no_clearance_assumption",
                  feed_mm_min=original, entry_load_validated=False)
    # Holemaking owns feed/revolution and synchronization. A generic entry
    # override must never replace its specialized feed contract.
    if _specialized_entry(data, profile):
        policy["reason"] = "specialized_process_plunge_preserved"
        return policy
    override = data.get("plunge_feed_mm_min")
    if override is not None:
        if not _positive(override):
            raise ValueError("Plunge feed must be finite and positive")
        if override > machine.max_feed_mm_min:
            raise ValueError(f"Plunge feed exceeds the machine feed limit ({machine.max_feed_mm_min:g} mm/min)")
        preset["plunge_feedrate_mm_min"] = override
        policy.update(source="user_override", reason="explicit_user_plunge",
                      feed_mm_min=override, automatic_mm_min=original)
        return policy
    context = data.get("operation_context", {}).get("ramp") or {}
    if _active_or_unknown_entry(context):
        policy["reason"] = "active_or_unknown_entry_preserves_axial_feed"
        return policy
    if (profile.get("entry_policy") or {}).get("plunge_assumes_clearance") is not True:
        return policy
    cutting = preset.get("cutting_feedrate_mm_min")
    if not _positive(cutting):
        policy["reason"] = "missing_positive_cutting_feed"
        return policy
    selected = min(cutting, machine.max_feed_mm_min)
    preset["plunge_feedrate_mm_min"] = selected
    policy.update(source="profile_clearance_assumption", reason="clear_positioning_assumed",
                  feed_mm_min=selected, heuristic_mm_min=original,
                  clearance_assumed=True, machine_feed_capped=selected < cutting)
    payload.setdefault("warnings", []).append(
        "This profile assumes the entry is already clear: plunge positioning uses "
        "the cutting feed within the machine limit. Clearance and axial cutting loads are unverified.")
    return policy


def apply_profile_entry(data, payload, *, machine, tool, material, profile):
    """Extend a modeled profile payload with separate entry-phase policies.

    The caller seeds any preserved ramp preset from actual source data. Only a
    successful native reference and configured-helix estimate replace that feed;
    its ``estimated`` status permits ramp-spindle synchronization to cutting RPM.
    ``entry_load_validated`` stays false because this is a peripheral reference,
    not a bottom-edge or generated-path entry model.
    """
    if payload.get("ok") is not True:
        return payload
    payload["ramp_feed"] = _apply_ramp(data, payload, machine=machine, tool=tool,
                                       material=material, profile=profile)
    payload["plunge_policy"] = _apply_plunge(data, payload, machine=machine, profile=profile)
    return payload

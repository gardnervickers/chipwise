"""Preserve independent native finish goals without evaluating CAM expressions.

Only exact verified native default expressions establish derived readbacks;
mentioning an ordinary pass variable does not establish that property. Derived
cusp readbacks must not become a second bound on the pass variable that produced
them. Independent native goals remain
owned by Fusion until the profile model can prove their geometry semantics.
"""
import math
import re
from types import MappingProxyType


_DEPENDENCIES = {
    "cuspHeightStepover": "stepover",
    "cuspHeightStepdown": "maximumStepdown",
    "steepCuspHeightConstStepover": "steepRestConstantStepover",
    "steepCuspHeightMaxStepover": "steepRestMaximumStepover",
    "shallowCuspHeightConstStepover": "shallowRestConstantStepover",
    "shallowCuspHeightMaxStepover": "shallowRestMaximumStepover",
    "maximumCuspHeight": "maximumLoad",
    "constantCuspCuspHeight": None,
}
# Frozen exact native readbacks from the Fusion 55-strategy schema audit.
# Admission is by full expression identity, never by parameter-token presence.
# These constants are not read from the current job or external configuration.
def _normalize_expression(expression):
    if not isinstance(expression, str):
        return None
    # Formatting whitespace may vary; quoted Fusion enum values must not.
    return "".join(match.group(0) for match in re.finditer(
        r"'(?:\\.|[^'\\])*'|\"(?:\\.|[^\"\\])*\"|[^\s]", expression))


_NATIVE_READBACK_EXPRESSIONS = MappingProxyType({
    'cuspHeightStepdown': frozenset(_normalize_expression(expression) for expression in (
        "(tool_type == 'circle segment barrel' || tool_type == 'circle segment oval' || tool_type == 'circle segment taper' ? Math.roundto(tool_profileRadius - Math.sqrt(tool_profileRadius^2 - (maximumStepdown^2)/4); 0.00001) : distToCusp(tool_cornerRadius; maximumStepdown; Math.PI/4))",
        'distToCusp(tool_cornerRadius; maximumStepdown; Math.PI/4)',
    )),
    'cuspHeightStepover': frozenset(_normalize_expression(expression) for expression in (
        "(tool_type == 'circle segment barrel' || tool_type == 'circle segment oval' || tool_type == 'circle segment taper' ? Math.roundto(tool_profileRadius - Math.sqrt(tool_profileRadius^2 - (stepover^2)/4); 0.00001) : tool_type == 'circle segment lens' ? stepover < 2*tool_lowerRadius*(tool_diameter/2 - tool_cornerRadius)/(tool_lowerRadius - tool_cornerRadius) ? Math.roundto(tool_lowerRadius - Math.sqrt(tool_lowerRadius^2 - (stepover^2)/4); 0.00001) : Math.roundto(tool_lowerRadius - Math.sqrt(tool_lowerRadius^2 - ((2*tool_lowerRadius*(tool_diameter/2 - tool_cornerRadius)/(tool_lowerRadius - tool_cornerRadius))^2)/4) + tool_cornerRadius * Math.sqrt(1 - ((tool_diameter/2 - tool_cornerRadius) / (tool_lowerRadius - tool_cornerRadius))^2) - Math.sqrt(tool_cornerRadius^2 - ((stepover - 2*tool_lowerRadius*(tool_diameter/2 - tool_cornerRadius)/(tool_lowerRadius - tool_cornerRadius) + 2*tool_cornerRadius * (tool_diameter/2 - tool_cornerRadius) / (tool_lowerRadius - tool_cornerRadius))^2)/4); 0.00001) : distToCusp(tool_cornerRadius; stepover; Math.PI/4))",
        'distToCusp(tool_cornerRadius; stepover; Math.PI/4)',
    )),
    'maximumCuspHeight': frozenset(_normalize_expression(expression) for expression in (
        'Math.max(tool_cornerRadius - Math.sqrt(Math.max((tool_cornerRadius * tool_cornerRadius) - (Math.max(Math.min(maximumLoad-(tool_diameter/2-tool_cornerRadius); tool_cornerRadius) ; 0.0) * Math.max(Math.min(maximumLoad-(tool_diameter/2-tool_cornerRadius); tool_cornerRadius) ; 0.0)); 0.0)); tool_cornerRadius * 0.001)',
    )),
    'shallowCuspHeightConstStepover': frozenset(_normalize_expression(expression) for expression in (
        "(tool_type == 'circle segment barrel' || tool_type == 'circle segment oval' || tool_type == 'circle segment taper' ? Math.roundto(tool_profileRadius - Math.sqrt(tool_profileRadius^2 - (shallowRestConstantStepover^2)/4); 0.00001) : tool_type == 'circle segment lens' ? shallowRestConstantStepover < 2*tool_lowerRadius*(tool_diameter/2 - tool_cornerRadius)/(tool_lowerRadius - tool_cornerRadius) ? Math.roundto(tool_lowerRadius - Math.sqrt(tool_lowerRadius^2 - (shallowRestConstantStepover^2)/4); 0.00001) : Math.roundto(tool_lowerRadius - Math.sqrt(tool_lowerRadius^2 - ((2*tool_lowerRadius*(tool_diameter/2 - tool_cornerRadius)/(tool_lowerRadius - tool_cornerRadius))^2)/4) + tool_cornerRadius * Math.sqrt(1 - ((tool_diameter/2 - tool_cornerRadius) / (tool_lowerRadius - tool_cornerRadius))^2) - Math.sqrt(tool_cornerRadius^2 - ((shallowRestConstantStepover - 2*tool_lowerRadius*(tool_diameter/2 - tool_cornerRadius)/(tool_lowerRadius - tool_cornerRadius) + 2*tool_cornerRadius * (tool_diameter/2 - tool_cornerRadius) / (tool_lowerRadius - tool_cornerRadius))^2)/4); 0.00001) : distToCusp(tool_cornerRadius; shallowRestConstantStepover; Math.PI/4))",
    )),
    'shallowCuspHeightMaxStepover': frozenset(_normalize_expression(expression) for expression in (
        "(tool_type == 'circle segment barrel' || tool_type == 'circle segment oval' || tool_type == 'circle segment taper' ? Math.roundto(tool_profileRadius - Math.sqrt(tool_profileRadius^2 - (shallowRestMaximumStepover^2)/4); 0.00001) : tool_type == 'circle segment lens' ? shallowRestMaximumStepover < 2*tool_lowerRadius*(tool_diameter/2 - tool_cornerRadius)/(tool_lowerRadius - tool_cornerRadius) ? Math.roundto(tool_lowerRadius - Math.sqrt(tool_lowerRadius^2 - (shallowRestMaximumStepover^2)/4); 0.00001) : Math.roundto(tool_lowerRadius - Math.sqrt(tool_lowerRadius^2 - ((2*tool_lowerRadius*(tool_diameter/2 - tool_cornerRadius)/(tool_lowerRadius - tool_cornerRadius))^2)/4) + tool_cornerRadius * Math.sqrt(1 - ((tool_diameter/2 - tool_cornerRadius) / (tool_lowerRadius - tool_cornerRadius))^2) - Math.sqrt(tool_cornerRadius^2 - ((shallowRestMaximumStepover - 2*tool_lowerRadius*(tool_diameter/2 - tool_cornerRadius)/(tool_lowerRadius - tool_cornerRadius) + 2*tool_cornerRadius * (tool_diameter/2 - tool_cornerRadius) / (tool_lowerRadius - tool_cornerRadius))^2)/4); 0.00001) : distToCusp(tool_cornerRadius; shallowRestMaximumStepover; Math.PI/4))",
    )),
    'steepCuspHeightConstStepover': frozenset(_normalize_expression(expression) for expression in (
        "(tool_type == 'circle segment barrel' || tool_type == 'circle segment oval' || tool_type == 'circle segment taper' ? Math.roundto(tool_profileRadius - Math.sqrt(tool_profileRadius^2 - (steepRestConstantStepover^2)/4); 0.00001) : distToCusp(tool_cornerRadius; steepRestConstantStepover; Math.PI/4))",
    )),
    'steepCuspHeightMaxStepover': frozenset(_normalize_expression(expression) for expression in (
        "(tool_type == 'circle segment barrel' || tool_type == 'circle segment oval' || tool_type == 'circle segment taper' ? Math.roundto(tool_profileRadius - Math.sqrt(tool_profileRadius^2 - (steepRestMaximumStepover^2)/4); 0.00001) : distToCusp(tool_cornerRadius; steepRestMaximumStepover; Math.PI/4))",
    )),
})


def native_finish_context(schema):
    """Return diagnostics and source-data scope for unproven active cusp goals.

    Only exact native cusp-height controls participate. Disabled controls and
    unrelated values do not impose finish requirements. No expression is
    executed, no stock is inspected, and no numeric cusp bound is inferred.
    """
    parameters = {p["name"]: p for p in schema}
    controls = []
    unresolved = []
    for name, dependency in _DEPENDENCIES.items():
        parameter = parameters.get(name)
        if not parameter or parameter.get("enabled") is False or parameter.get("deprecated") is True:
            continue
        expression = parameter.get("expression")
        normalized = _normalize_expression(expression)
        value = parameter.get("value")
        valid_length = (type(parameter.get("unit_type")) is int and parameter["unit_type"] == 1 and not isinstance(value, bool)
                        and isinstance(value, (int, float)) and math.isfinite(value))
        referenced = parameters.get(dependency, {})
        derived = (parameter.get("enabled") is True and valid_length
                   and normalized in _NATIVE_READBACK_EXPRESSIONS.get(name, ())
                   and referenced.get("enabled") is True)
        item = {"parameter": name, "status": "derived_readback" if derived else "native_goal_unproven",
                "ordinary_parameter": dependency, "expression": expression,
                "basis": "exact_native_default_expression_whitespace_normalized" if derived else "independent_or_unresolved_native_cusp_goal"}
        if valid_length:
            item["source_mm"] = value * 10
        controls.append(item)
        if not derived:
            unresolved.append(name)
    if not controls:
        return {}
    result = {"native_finish_contract": {"cusp_controls": controls,
                "status": "native_goal_unproven" if unresolved else "derived_readbacks",
                "numeric_pass_bounds_inferred": False}}
    if unresolved:
        result["profile_model_unavailable_reason"] = (
            "Active native cusp goal " + ", ".join(unresolved)
            + " does not match a verified native default readback or its ordinary control is unresolved. "
              "The profile model cannot prove Fusion's orientation-specific finish requirement; retain source data.")
    return result

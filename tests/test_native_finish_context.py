"""Native cusp goals remain distinct from derived ordinary-pass readbacks."""
from copy import deepcopy

import pytest

from fusion_addins.MymillCuttingData.finish_context import native_finish_context


def parameter(name, expression="0.01 mm", **changes):
    return {"name":name,"value":.001,"expression":expression,"unit_type":1,
            "enabled":True,"editable":True,"visible":True,**changes}


@pytest.mark.parametrize("cusp,ordinary",[
    ("cuspHeightStepover","stepover"),("cuspHeightStepdown","maximumStepdown"),
])
def test_ordinary_dependent_cusp_readback_is_no_new_pass_bound(cusp,ordinary):
    schema=[parameter(ordinary),parameter(cusp,f"distToCusp(tool_cornerRadius; {ordinary}; Math.PI/4)")]
    result=native_finish_context(schema)
    assert "profile_model_unavailable_reason" not in result
    contract=result["native_finish_contract"]
    assert contract["status"]=="derived_readbacks"
    assert contract["numeric_pass_bounds_inferred"] is False
    assert contract["cusp_controls"][0]["status"]=="derived_readback"
    assert contract["cusp_controls"][0]["basis"]=="exact_native_default_expression_whitespace_normalized"
    assert set(result)=={"native_finish_contract"}


def test_verified_native_ternary_remains_readback_without_expression_evaluation():
    expression="(tool_type == 'circle segment barrel' || tool_type == 'circle segment oval' || tool_type == 'circle segment taper' ? Math.roundto(tool_profileRadius - Math.sqrt(tool_profileRadius^2 - (maximumStepdown^2)/4); 0.00001) : distToCusp(tool_cornerRadius; maximumStepdown; Math.PI/4))"
    result=native_finish_context([parameter("maximumStepdown"),parameter("cuspHeightStepdown",expression)])
    assert result["native_finish_contract"]["status"]=="derived_readbacks"
    altered=expression.replace("circle segment barrel","circle  segment barrel")
    assert native_finish_context([parameter("maximumStepdown"),parameter("cuspHeightStepdown",altered)])["profile_model_unavailable_reason"]


def test_native_expression_formatting_whitespace_does_not_change_admission():
    expression=" distToCusp ( tool_cornerRadius ;\n stepover ; Math.PI / 4 ) "
    result=native_finish_context([parameter("stepover"),parameter("cuspHeightStepover",expression)])
    assert result["native_finish_contract"]["status"]=="derived_readbacks"


@pytest.mark.parametrize("expression",[
    "0.01 mm + 0 * stepover",
    "min(0.01 mm,distToCusp(tool_diameter,stepover))",
    "min(0.01 mm; distToCusp(tool_cornerRadius; stepover; Math.PI/4))",
    "2 * distToCusp(tool_cornerRadius; stepover; Math.PI/4)",
    "distToCusp(tool_cornerRadius; stepover; Math.PI/4) + 0.01 mm",
])
def test_ordinary_token_with_independent_goal_or_unsupported_scaled_formula_is_not_a_readback(expression):
    result=native_finish_context([parameter("stepover"),parameter("cuspHeightStepover",expression)])
    assert result["native_finish_contract"]["status"]=="native_goal_unproven"
    assert result["profile_model_unavailable_reason"]


@pytest.mark.parametrize("expression",["0.01 mm","tolerance * .25","my_finish_goal","'stepover'","custom.stepover","stepover_goal * .5",None,""])
def test_independent_or_unresolved_active_cusp_goal_is_preserved_by_source_scope(expression):
    result=native_finish_context([parameter("stepover"),parameter("cuspHeightStepover",expression)])
    assert result["native_finish_contract"]["status"]=="native_goal_unproven"
    assert "retain source data" in result["profile_model_unavailable_reason"]
    assert "cuspHeightStepover" in result["profile_model_unavailable_reason"]


@pytest.mark.parametrize("editable",[False,True])
def test_disabled_cusp_control_is_not_a_requirement(editable):
    assert native_finish_context([parameter("cuspHeightStepover",enabled=False,editable=editable)])=={}


def test_active_controller_owned_constant_cusp_mode_needs_native_geometry_proof():
    result=native_finish_context([parameter("constantCuspCuspHeight",editable=False)])
    assert result["profile_model_unavailable_reason"]


def test_ordinary_milling_without_exact_cusp_fields_has_no_extra_contract():
    assert native_finish_context([parameter("maximumStepdown"),parameter("stepover"),
                                  parameter("allowStepoverCusps"),parameter("tool_cuspHeightStepover")])=={}


@pytest.mark.parametrize("changes",[{"unit_type":2},{"value":float("nan")},{"enabled":None}])
def test_unresolved_active_cusp_metadata_is_not_assumed_to_be_derived(changes):
    result=native_finish_context([parameter("stepover"),parameter("cuspHeightStepover","distToCusp(tool_cornerRadius; stepover; Math.PI/4)",**changes)])
    assert result["profile_model_unavailable_reason"]


def test_unavailable_ordinary_dependency_is_conservative_and_input_schema_is_unchanged():
    schema=[parameter("stepover",enabled=False),parameter("cuspHeightStepover","distToCusp(tool_cornerRadius; stepover; Math.PI/4)")]
    original=deepcopy(schema)
    assert native_finish_context(schema)["profile_model_unavailable_reason"]
    assert schema==original

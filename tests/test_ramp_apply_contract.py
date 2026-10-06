"""Missing or preserved entry data must not overwrite an unrelated ramp RPM."""
from types import SimpleNamespace
import pytest
from fusion_addins.MymillCuttingData.operation_contract import apply_cutting_result


class Parameter:
    def __init__(self, bank, name, expression="1"):
        self.bank, self.name, self.expression = bank, name, expression

    @property
    def value(self):
        e = self.expression
        if e in self.bank:
            value = self.bank[e].value.value
        elif e == "tool_feedCutting * 0.6":
            value = self.bank["tool_feedCutting"].value.value * .6
        else:
            value = float(e.split()[0])
            if self.name in {"maximumStepdown", "optimalLoad"}:
                value /= 10
        return SimpleNamespace(value=value)


def operation(with_ramp):
    names = ["tool_spindleSpeed", "tool_feedCutting", "tool_feedPlunge",
             "tool_feedEntry", "tool_feedExit", "tool_feedTransition",
             "maximumStepdown", "optimalLoad"]
    if with_ramp:
        names += ["tool_feedRamp", "tool_rampSpindleSpeed"]
    bank = {}
    bank.update({name: Parameter(bank, name) for name in names})
    if with_ramp:
        bank["tool_feedRamp"].expression = "175 mm/min"
        bank["tool_rampSpindleSpeed"].expression = "1500 rpm"
    op = SimpleNamespace(strategy="adaptive", parameters=SimpleNamespace(itemByName=bank.get))
    context = {"capabilities": {"model_profile": "adaptive_roughing",
               "depth_parameter": "maximumStepdown", "width_parameter": "optimalLoad"},
               "operation_context": {}}
    return op, context, bank


def result(status, ramp=None):
    preset = {"spindle_speed_rpm": 4250, "cutting_feedrate_mm_min": 1000,
              "plunge_feedrate_mm_min": 175, "doc_mm": 3, "woc_mm": 1}
    if ramp is not None:
        preset["ramp_feedrate_mm_min"] = ramp
    return {"ok": True, "preset": preset, "ramp_feed": {"status": status}}


def test_unavailable_entry_does_not_require_missing_ramp_controls():
    op, context, bank = operation(False)
    apply_cutting_result(op, context, result("unavailable"), None)
    assert bank["tool_feedCutting"].value.value == 1000
    assert bank["tool_feedPlunge"].value.value == 175


def test_unavailable_entry_leaves_existing_feed_and_independent_rpm_untouched():
    op, context, bank = operation(True)
    apply_cutting_result(op, context, result("unavailable"), None)
    assert bank["tool_feedRamp"].expression == "175 mm/min"
    assert bank["tool_rampSpindleSpeed"].expression == "1500 rpm"


def test_preserved_source_feed_does_not_rebind_entry_rpm():
    op, context, bank = operation(True)
    bank["tool_feedRamp"].expression = "tool_feedPlunge"
    apply_cutting_result(op, context, result("preserved", 123), None)
    assert bank["tool_feedRamp"].value.value == 123
    assert bank["tool_rampSpindleSpeed"].expression == "1500 rpm"


def test_estimated_ramp_updates_entry_feed_independently_with_matching_rpm():
    op, context, bank = operation(True)
    apply_cutting_result(op, context, result("estimated", 280), None)
    assert bank["tool_feedRamp"].value.value == 280
    assert bank["tool_feedPlunge"].value.value == 175
    assert bank["tool_rampSpindleSpeed"].value.value == 4250
    assert bank["tool_feedCutting"].value.value == 1000


def test_an_estimated_feed_requires_real_ramp_controls_before_any_write():
    op, context, bank = operation(False)
    with pytest.raises(ValueError, match="missing controls"):
        apply_cutting_result(op, context, result("estimated", 280), None)
    assert all(p.expression == "1" for p in bank.values())


def test_optional_null_entry_diagnostics_do_not_block_apply():
    op, context, bank = operation(False)
    payload = result("unavailable")
    payload["ramp_feed"] = None
    apply_cutting_result(op, context, payload, None)
    assert bank["tool_feedCutting"].value.value == 1000
    assert bank["tool_feedPlunge"].value.value == 175

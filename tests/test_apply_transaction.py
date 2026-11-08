"""Exercise Fusion write failures without importing the Fusion runtime."""
from types import SimpleNamespace
import pytest
from fusion_addins.MymillCuttingData.operation_contract import apply_parameters, apply_cutting_result

class Parameter:
    def __init__(self, expression="1", *, fail_write=False, fail_restore=False, readback=None):
        self._expression=expression; self.original=expression; self.writes=[]
        self.fail_write=fail_write; self.fail_restore=fail_restore; self.readback=readback
    @property
    def expression(self):return self._expression
    @expression.setter
    def expression(self, value):
        self.writes.append(value)
        self._expression=value
        if self.fail_write and value!=self.original:raise RuntimeError("setter failed after mutation")
        if self.fail_restore and value==self.original:raise RuntimeError("restore rejected")
    @property
    def value(self):return SimpleNamespace(value=self.readback if self.readback is not None else float(self.expression))

class Parameters:
    def __init__(self, **parameters):self.parameters=parameters
    def itemByName(self, name):return self.parameters.get(name)


def test_success_updates_only_target_operation_and_repeated_apply_does_not_accumulate():
    a=Parameter(); other=Parameter("9"); target=Parameters(feed=a)
    for value in (2,3):apply_parameters(target,{"feed":str(value)},{"feed":value})
    assert a.expression=="3" and other.expression=="9" and not other.writes


def test_success_reports_only_actual_written_names_for_editor_cancel_ownership():
    bank=Parameters(feed=Parameter(),derived=Parameter("7"))
    assert apply_parameters(bank,{"feed":"2"},{"feed":2,"derived":7})==("feed",)


def test_legacy_apply_propagates_successful_written_names():
    bank=Parameters(feed=Parameter())
    op=SimpleNamespace(strategy="face",parameters=bank)
    values={"readback":{"feed":2}}
    assert apply_cutting_result(op,{"capabilities":{}},{"mode":"baseline","preset":values},
                               lambda capabilities,preset:{"feed":"2"})==("feed",)

@pytest.mark.parametrize("checks",[{"feed":2},{"missing":2}])
def test_missing_control_preflight_leaves_existing_fields_untouched(checks):
    a=Parameter()
    with pytest.raises(ValueError,match="missing controls"):
        apply_parameters(Parameters(feed=a),{"feed":"2","missing":"2"},checks)
    assert not a.writes

@pytest.mark.parametrize("actual",[float("nan"),float("inf"),99])
def test_bad_readback_restores_every_attempted_field(actual):
    a=Parameter(); b=Parameter(readback=actual)
    with pytest.raises(ValueError,match="operation restored"):
        apply_parameters(Parameters(feed=a,depth=b),{"feed":"2","depth":"3"},{"feed":2,"depth":3})
    assert a.expression==b.expression=="1"


def test_failed_setter_that_mutates_is_also_restored():
    a=Parameter(); b=Parameter(fail_write=True)
    with pytest.raises(ValueError,match="operation restored"):
        apply_parameters(Parameters(feed=a,depth=b),{"feed":"2","depth":"3"},{"feed":2,"depth":3})
    assert a.expression==b.expression=="1"


def test_failed_restore_does_not_skip_remaining_fields_and_is_reported():
    a=Parameter(fail_restore=True); b=Parameter(fail_write=True)
    with pytest.raises(ValueError,match="rollback incomplete: feed"):
        apply_parameters(Parameters(feed=a,depth=b),{"feed":"2","depth":"3"},{"feed":2,"depth":3})
    assert b.writes==["3","1"]


def test_nonfinite_result_rejected_before_writes():
    a=Parameter()
    with pytest.raises(ValueError,match="Calculated value is not finite"):
        apply_parameters(Parameters(feed=a),{"feed":"nan"},{"feed":float("nan")})
    assert not a.writes

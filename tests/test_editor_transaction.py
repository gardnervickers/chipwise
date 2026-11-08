"""Cancel restores owned bindings after verified numeric native rollback."""
import importlib.util
import json
from pathlib import Path
import sys
from types import ModuleType, SimpleNamespace as NS

import pytest

from fusion_addins.MymillCuttingData.editor_transaction import EditorTransaction
from fusion_addins.MymillCuttingData.operation_contract import apply_parameters


class FloatValue:
    type=3
    def __init__(self,value):self.value=value


class Parameter:
    def __init__(self,bank,name,expression):
        self.bank,self.name,self._expression=bank,name,expression
        self.title=name;self.isEnabled=self.isEditable=self.isVisible=True;self.isDeprecated=False
        self.fail_expression=None;self.bad_binding_value=None;self.flatten_expression=None
    @property
    def expression(self):return self._expression
    @expression.setter
    def expression(self,value):
        self.bank.writes.append((self.name,value));self._expression=value
        if value==self.fail_expression:raise RuntimeError("setter failed after mutation")
        if value==self.flatten_expression:self._expression=str(self.value.value)
    @property
    def value(self):
        if self._expression=="tool_feedCutting * 0.6":
            value=self.bank["tool_feedCutting"].value.value*.6
            if self.bad_binding_value is not None:value=self.bad_binding_value
        elif self._expression=="custom_feed":value=self.bank.custom_feed
        else:value=float(self._expression.split()[0])
        return FloatValue(value)


class Bank(dict):
    def __init__(self):
        super().__init__();self.writes=[];self.custom_feed=600
        for name,expression in {
            "tool_feedCutting":"1000.0 mm/min", "tool_feedEntry":"tool_feedCutting * 0.6",
            "tool_feedExit":"tool_feedCutting * 0.6", "tool_feedRamp":"150.0 mm/min",
            "unowned":"custom_feed",
        }.items():self[name]=Parameter(self,name,expression)
    def itemByName(self,name):return self.get(name)
    def __iter__(self):return iter(self.values())
    def schema(self):
        return [{"name":p.name,"expression":p.expression,"value":p.value.value} for p in self.values()]
    def native_cancel(self):
        # Native Cancel restores original evaluated values and serializes links
        # as literals. Deliberately normalize numeric/unit formatting too.
        for name,expression in {"tool_feedCutting":"1000.","tool_feedEntry":"600.",
                                "tool_feedExit":"600.","tool_feedRamp":"150."}.items():
            self[name]._expression=expression
        self.writes.clear()


def transaction(bank):return EditorTransaction("doc-object","doc-key",45,"tool-guid",bank.schema())


def test_cancel_repairs_owned_dependency_behavior_and_preserves_numeric_serialization():
    bank=Bank();tx=transaction(bank)
    tx.record_written(["tool_feedCutting","tool_feedEntry","tool_feedExit","tool_feedRamp"])
    bank.native_cancel()
    assert tx.restore_cancelled(bank)==("tool_feedEntry","tool_feedExit")
    assert bank["tool_feedCutting"].expression=="1000." and bank["tool_feedRamp"].expression=="150."
    assert bank["unowned"].expression=="custom_feed" and all(name!="unowned" for name,_ in bank.writes)
    bank["tool_feedCutting"].expression="1100"
    assert bank["tool_feedEntry"].value.value==bank["tool_feedExit"].value.value==660


def test_cancel_without_successful_owned_apply_does_zero_writes_even_if_native_flattens_links():
    bank=Bank();tx=transaction(bank);bank.native_cancel()
    assert tx.restore_cancelled(bank)==() and not bank.writes


def test_unchanged_original_binding_is_not_written_again():
    bank=Bank();tx=transaction(bank);tx.record_written(["tool_feedEntry"])
    assert tx.restore_cancelled(bank)==() and not bank.writes


def test_multiple_applies_keep_the_original_baseline_and_union_of_owned_controls():
    bank=Bank();tx=transaction(bank)
    tx.record_written(["tool_feedCutting","tool_feedEntry"])
    bank["tool_feedCutting"].expression="2000";bank["tool_feedEntry"].expression="1200"
    tx.record_written(["tool_feedCutting","tool_feedExit"])
    bank["tool_feedCutting"].expression="3000";bank["tool_feedExit"].expression="1800"
    bank.native_cancel();tx.restore_cancelled(bank)
    assert bank["tool_feedEntry"].expression==bank["tool_feedExit"].expression=="tool_feedCutting * 0.6"


@pytest.mark.parametrize("name,value",[("tool_feedCutting","1010"),("tool_feedEntry","601"),("tool_feedExit","nan")])
def test_native_numeric_rollback_must_match_before_any_binding_writes(name,value):
    bank=Bank();tx=transaction(bank);tx.record_written(["tool_feedCutting","tool_feedEntry","tool_feedExit"])
    bank.native_cancel();bank[name]._expression=value
    with pytest.raises(ValueError,match="no Cancel bindings were changed"):tx.restore_cancelled(bank)
    assert not bank.writes


def test_native_float_noise_is_tolerated_and_original_binding_is_restored():
    bank=Bank();tx=transaction(bank);tx.record_written(["tool_feedCutting","tool_feedEntry"])
    bank.native_cancel();bank["tool_feedCutting"]._expression="1000.000000000001"
    tx.restore_cancelled(bank)
    assert bank["tool_feedEntry"].expression=="tool_feedCutting * 0.6"


@pytest.mark.parametrize("failure",["setter","readback"])
def test_repair_failure_rolls_back_to_cancelled_numeric_state_and_reports_failure(failure):
    bank=Bank();tx=transaction(bank);tx.record_written(["tool_feedEntry","tool_feedExit"])
    bank.native_cancel()
    if failure=="setter":bank["tool_feedExit"].fail_expression="tool_feedCutting * 0.6"
    else:bank["tool_feedExit"].bad_binding_value=999
    with pytest.raises(ValueError,match="Cancel binding restoration failed.*cancelled numeric state retained"):
        tx.restore_cancelled(bank)
    assert bank["tool_feedEntry"].expression==bank["tool_feedExit"].expression=="600."
    assert bank["tool_feedEntry"].value.value==bank["tool_feedExit"].value.value==600


def test_incomplete_rollback_is_explicit_and_other_controls_still_rollback():
    bank=Bank();tx=transaction(bank);tx.record_written(["tool_feedEntry","tool_feedExit"])
    bank.native_cancel();bank["tool_feedEntry"].fail_expression="600."
    bank["tool_feedExit"].bad_binding_value=999
    with pytest.raises(ValueError,match="rollback incomplete: tool_feedEntry"):tx.restore_cancelled(bank)
    assert bank["tool_feedExit"].expression=="600."


def test_silent_formula_flattening_with_matching_value_is_failure_and_retains_numeric_state():
    bank=Bank();tx=transaction(bank);tx.record_written(["tool_feedEntry","tool_feedExit"])
    bank.native_cancel();bank["tool_feedExit"].flatten_expression="tool_feedCutting * 0.6"
    before={name:bank[name].value.value for name in tx.written}
    with pytest.raises(ValueError,match="did not retain the restored expression.*cancelled numeric state retained"):
        tx.restore_cancelled(bank)
    assert {name:bank[name].value.value for name in tx.written}==before
    assert bank["tool_feedEntry"].expression==bank["tool_feedExit"].expression=="600."


def test_external_parameter_binding_is_preserved_without_expression_evaluation():
    bank=Bank();bank["tool_feedEntry"]._expression="custom_feed";tx=transaction(bank)
    tx.record_written(["tool_feedEntry"]);bank.native_cancel();tx.restore_cancelled(bank)
    bank.custom_feed=650
    assert bank["tool_feedEntry"].value.value==650


def test_missing_baseline_control_and_missing_native_control_fail_explicitly():
    bank=Bank();tx=transaction(bank)
    with pytest.raises(ValueError,match="not captured for: missing"):tx.record_written(["missing"])
    with pytest.raises(ValueError,match="unavailable for missing"):tx.restore_cancelled(bank)
    tx=transaction(bank);tx.record_written(["tool_feedEntry"]);del bank["tool_feedEntry"]
    with pytest.raises(ValueError,match="unavailable for tool_feedEntry"):tx.restore_cancelled(bank)


@pytest.fixture
def native_editor(monkeypatch):
    adsk,core,cam,fusion=[ModuleType(name) for name in ("adsk","adsk.core","adsk.cam","adsk.fusion")]
    for name in ("ActiveSelectionEventHandler","ApplicationCommandEventHandler","DocumentEventHandler",
                 "CustomEventHandler","HTMLEventHandler","CommandCreatedEventHandler"):
        setattr(core,name,type(name,(),{}))
    bank=Bank();other=Bank();messages=[];events=[]
    class Operation:
        def __init__(self,op_id,parameters):
            self.operationId=op_id;self.parameters=parameters;self.isValid=True
            self.tool_record={"guid":"tool-guid","geometry":{"tip-diameter":0}}
            self.tool=NS(toJson=lambda:json.dumps(self.tool_record))
    op=Operation(45,bank);neighbor=Operation(46,other)
    model=NS(setups=[NS(allOperations=[op,neighbor])])
    doc=NS(dataFile=NS(id="doc-key"),creationId="doc-create",products=NS(itemByProductType=lambda _:model))
    ui=NS(activeSelections=[NS(entity=op)],messageBox=messages.append)
    app=NS(userInterface=ui,activeDocument=doc)
    core.Application=NS(get=lambda:app)
    core.CommandTerminationReason=NS(CancelledTerminationReason=2)
    cam.CAM=NS(cast=lambda value:value);cam.Operation=Operation;cam.FloatParameterValue=FloatValue
    adsk.core,adsk.cam,adsk.fusion=core,cam,fusion
    for module in (adsk,core,cam,fusion):monkeypatch.setitem(sys.modules,module.__name__,module)
    source=Path(__file__).parents[1]/"fusion_addins/MymillCuttingData/MymillCuttingData.py"
    spec=importlib.util.spec_from_file_location("test_cancel_native_bridge",source)
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    module.update=lambda:events.append("update")
    module.send=lambda action,data:messages.append((action,data))
    module.palette=NS(isValid=True,isVisible=True)
    module.context=lambda target=None:{"editing":True,"fingerprint":"current"}
    module.workspace_snapshot=lambda:{"editing":module.editor_open}
    monkeypatch.setattr(module.operation_contract,"apply_cutting_result",
        lambda operation,ctx,result,writer:apply_parameters(operation.parameters,result["updates"],result["checks"]))
    module.test_bank,module.test_other,module.test_op=bank,other,op
    module.test_messages,module.test_events=messages,events
    yield module
    module.calculator.stop()


def begin(module):module.Starting().notify(NS(commandId="IronEditOperation"))
def end(module,reason=2):module.Terminated().notify(NS(commandId="IronEditOperation",terminationReason=reason))
def payload(feed=2000):
    return {"updates":{"tool_feedCutting":str(feed),"tool_feedEntry":str(feed*.6),"tool_feedExit":str(feed*.6)},
            "checks":{"tool_feedCutting":feed,"tool_feedEntry":feed*.6,"tool_feedExit":feed*.6}}
def apply_single(module,feed=2000):
    module.preview={"fingerprint":"current","payload":payload(feed)}
    args=NS(action="apply",data="{}")
    module.Read().notify(args)
    return json.loads(args.returnData)


def test_exact_native_single_apply_cancel_repairs_owned_bindings_and_keeps_normalized_tool(native_editor):
    m=native_editor;begin(m)
    assert apply_single(m)["applied"]
    m.test_op.tool_record["geometry"]["tip-diameter"]=48.4252
    m.test_bank.native_cancel();end(m)
    assert m.test_bank["tool_feedEntry"].expression=="tool_feedCutting * 0.6"
    assert m.test_op.tool_record["geometry"]["tip-diameter"]==48.4252
    assert not m.test_other.writes
    assert m.editor_transaction is None and m.target is None and not m.editor_open
    m.test_bank["tool_feedCutting"].expression="1100"
    assert m.test_bank["tool_feedEntry"].value.value==660


def test_exact_batch_apply_inside_editor_uses_same_first_baseline(native_editor):
    m=native_editor;begin(m);baseline=m.editor_transaction
    assert apply_single(m)["applied"]
    m.dashboard_results={"45":{"fingerprint":"current","revision":"r2","payload":payload(3000)}}
    args=NS(action="apply_batch",data=json.dumps({"document_id":"doc-key","operations":[{"id":"45","revision":"r2"}]}))
    m.Read().notify(args)
    assert json.loads(args.returnData)["results"][0]["applied"]
    assert m.editor_transaction is baseline
    m.test_bank.native_cancel();end(m)
    assert m.test_bank["tool_feedExit"].expression=="tool_feedCutting * 0.6"


def test_exact_no_apply_cancel_does_not_take_ownership_of_native_only_normalization(native_editor):
    m=native_editor;begin(m);m.test_bank.native_cancel();end(m)
    assert not m.test_bank.writes and m.test_bank["tool_feedEntry"].expression=="600."


@pytest.mark.parametrize("reason",[0,1,3,4,5,None])
def test_noncancel_termination_never_restores_bindings(native_editor,reason):
    m=native_editor;begin(m);assert apply_single(m)["applied"]
    m.test_bank.writes.clear();end(m,reason)
    assert not m.test_bank.writes and m.test_bank["tool_feedCutting"].value.value==2000
    assert m.editor_transaction is None


@pytest.mark.parametrize("change",["document","operation","tool"])
def test_changed_editor_identity_never_writes_to_another_target(native_editor,change):
    m=native_editor;begin(m);assert apply_single(m)["applied"]
    m.test_bank.native_cancel()
    if change=="document":m.app.activeDocument=NS(dataFile=NS(id="other"),creationId="other",products=m.app.activeDocument.products)
    elif change=="operation":m.test_op.operationId=99
    else:m.test_op.tool_record["guid"]="different-tool"
    end(m)
    assert not m.test_bank.writes and not m.test_other.writes
    assert any("could not restore" in str(message) for message in m.test_messages)
    assert m.editor_transaction is None


def test_cancel_repair_error_is_visible_after_workspace_refresh(native_editor):
    m=native_editor;begin(m);assert apply_single(m)["applied"]
    m.test_bank.native_cancel();m.test_bank["tool_feedEntry"].bad_binding_value=999
    end(m)
    assert m.test_bank["tool_feedEntry"].value.value==600
    assert any("Cancel binding restoration failed" in str(message) for message in m.test_messages)


@pytest.mark.parametrize("state",["visible","hidden","invalid","absent"])
def test_editor_failure_uses_visible_panel_or_message_box_fallback(native_editor,state):
    m=native_editor
    m.palette=None if state=="absent" else NS(isValid=state!="invalid",isVisible=state!="hidden")
    m.editor_failure("Cancel bindings were not restored")
    if state=="visible":
        assert m.test_messages==[("error",{"error":"Cancel bindings were not restored","context_error":True})]
    else:
        assert m.test_messages==["Cancel bindings were not restored"]


def test_failed_apply_does_not_claim_successful_write_ownership(native_editor):
    m=native_editor;begin(m);m.test_bank["tool_feedEntry"].fail_expression="1200.0"
    assert "error" in apply_single(m)
    assert not m.editor_transaction.written
    m.test_bank.native_cancel();end(m)
    assert not m.test_bank.writes


def test_apply_without_captured_baseline_is_rejected_before_writes(native_editor):
    m=native_editor;m.current_operation();m.editor_open=True
    assert "Cancel baseline" in apply_single(m)["error"] and not m.test_bank.writes


def test_failed_capture_is_visible_and_blocks_apply_before_writes(native_editor):
    m=native_editor
    m.scalar_parameter_schema=lambda _:(_ for _ in ()).throw(RuntimeError("native read unavailable"))
    begin(m)
    assert any("Could not capture" in str(message) for message in m.test_messages)
    assert "Cancel baseline" in apply_single(m)["error"] and not m.test_bank.writes


def test_changed_tool_blocks_apply_before_writes(native_editor):
    m=native_editor;begin(m);m.test_op.tool_record["guid"]="changed-tool"
    assert "Cancel baseline" in apply_single(m)["error"] and not m.test_bank.writes


def test_document_change_and_invalid_operation_clear_the_baseline(native_editor):
    m=native_editor;begin(m);m.app.activeDocument=NS(dataFile=NS(id="other"),creationId="other")
    m.DocumentChanged().notify(NS())
    assert m.editor_transaction is None
    m.editor_open=False;m.document=None;m.app.activeDocument=NS(dataFile=NS(id="doc-key"),creationId="new")
    begin(m);assert m.editor_transaction is not None
    m.test_op.isValid=False;m.current_operation()
    assert m.editor_transaction is None and m.target is None


def test_stop_discards_baseline_without_restoring_bindings(native_editor):
    m=native_editor;begin(m)
    m.app.unregisterCustomEvent=lambda _:None
    m.ui.allToolbarPanels=NS(itemById=lambda _:None);m.ui.commandDefinitions=NS(itemById=lambda _:None)
    m.palette=None;m.stop()
    assert m.editor_transaction is None and not m.test_bank.writes

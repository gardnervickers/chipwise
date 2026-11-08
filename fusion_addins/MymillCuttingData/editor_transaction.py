"""Repair bindings of successfully owned CAM writes after native Cancel.

Fusion owns numeric rollback. This transaction first verifies that rollback,
then repairs only original expressions of controls a successful Apply wrote.
It never restores tools, geometry, selections, or arbitrary operation state.
"""
import math
import re


_LITERAL = re.compile(
    r"\s*(?:true|false|[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?"
    r"(?:\s*(?:mm/min|cm/min|m/min|in/min|mm/rev|cm/rev|in/rev|rpm|mm|cm|m|in|deg))?)\s*",
    re.IGNORECASE,
)


def _same_value(actual, expected):
    if isinstance(expected, bool) or isinstance(expected, str):
        return type(actual) is type(expected) and actual == expected
    return (not isinstance(actual, bool) and isinstance(actual, (int, float))
            and isinstance(expected, (int, float)) and math.isfinite(actual)
            and math.isfinite(expected)
            and abs(actual-expected) <= max(1e-7, abs(expected)*1e-7))


class EditorTransaction:
    def __init__(self, document, document_key, operation_id, tool_guid, schema):
        if document is None or not document_key or not tool_guid:
            raise ValueError("Native editor identity is unavailable; reopen the operation before applying")
        self.document = document
        self.document_key = document_key
        self.operation_id = str(operation_id)
        self.tool_guid = tool_guid
        self.original = {p["name"]: {"expression": p["expression"], "value": p["value"]}
                         for p in schema}
        self.written = set()

    def matches(self, document, document_key, operation_id, tool_guid):
        return (document == self.document and document_key == self.document_key
                and str(operation_id) == self.operation_id and tool_guid == self.tool_guid)

    def record_written(self, names):
        # Writers return ownership only after their complete write/readback plan
        # succeeds. Failed plans continue to use the writer's own rollback.
        names = tuple(names)
        self.written.update(names)
        missing = sorted(self.written-self.original.keys())
        if missing:
            raise ValueError("Values applied, but Cancel bindings were not captured for: " + ", ".join(missing))

    def restore_cancelled(self, parameters):
        if not self.written:
            return ()
        controls = {name: parameters.itemByName(name) for name in sorted(self.written)}
        for name, control in controls.items():
            if control is None or name not in self.original:
                raise ValueError("Cancel binding restoration is unavailable for " + name)
            if not _same_value(control.value.value, self.original[name]["value"]):
                raise ValueError("Fusion did not restore the original numeric value for " + name
                                 + "; no Cancel bindings were changed")
        # Literal unit/float serialization has no future dependency behavior.
        # Keep it native; expressions, including external user parameters, are
        # restored exactly without trying to evaluate or infer their meaning.
        updates = {name: self.original[name]["expression"] for name, control in controls.items()
                   if control.expression != self.original[name]["expression"]
                   and not _LITERAL.fullmatch(self.original[name]["expression"])}
        previous = {name: controls[name].expression for name in updates}
        attempted = []
        try:
            for name, expression in updates.items():
                attempted.append(name)
                controls[name].expression = expression
            for name, expression in updates.items():
                if controls[name].expression != expression:
                    raise ValueError("Fusion did not retain the restored expression for " + name)
            for name, control in controls.items():
                if not _same_value(control.value.value, self.original[name]["value"]):
                    raise ValueError("restoring " + name + " changed its numeric value")
        except Exception as error:
            failures = []
            for name in reversed(attempted):
                try:
                    controls[name].expression = previous[name]
                except Exception as restore_error:
                    failures.append(name + ": " + str(restore_error))
            for name, control in controls.items():
                try:
                    if not _same_value(control.value.value, self.original[name]["value"]):
                        failures.append(name + ": cancelled numeric readback was not retained")
                except Exception as read_error:
                    failures.append(name + ": " + str(read_error))
            suffix = "; rollback incomplete: " + "; ".join(failures) if failures else "; cancelled numeric state retained"
            raise ValueError("Cancel binding restoration failed: " + str(error) + suffix) from error
        return tuple(updates)
